//! 表/结果展示辅助：列宽估算、单元格文本、排序与汇总列。

use super::*;
use i18n::tr;

/// 检测 SQL 是否为简单单表 SELECT 查询（无 JOIN/子查询/聚合等）。
/// 若是，返回可编辑的 `TableRef`；否则返回 `None`。
pub(super) fn parse_simple_select_table(
    sql: &str,
    connection_id: &str,
    database: Option<&str>,
    kind: DatabaseKind,
) -> Option<TableRef> {
    // 去除 SQL 注释
    let stripped = Regex::new(r#"--[^\n]*|/\*[\s\S]*?\*/"#)
        .ok()?
        .replace_all(sql, " ")
        .to_string();
    let normalized = stripped.split_whitespace().collect::<Vec<_>>().join(" ");
    let lower = normalized.to_ascii_lowercase().trim().to_string();

    // 直接 SELECT
    if lower.starts_with("select ") || lower.starts_with("select\n") {
        return analyze_simple_select(&normalized, connection_id, database, kind);
    }
    None
}

/// 带有完整语句上下文的解析（支持 EXECUTE → PREPARE → SET → SELECT 回溯）
/// 返回 (TableRef, 实际SELECT语句)
pub(super) fn parse_simple_select_table_with_context(
    current_sql: &str,
    _all_statements: &[String],
    connection_id: &str,
    database: Option<&str>,
    kind: DatabaseKind,
) -> Option<(TableRef, String)> {
    let stripped = Regex::new(r#"--[^\n]*|/\*[\s\S]*?\*/"#)
        .ok()?
        .replace_all(current_sql, " ")
        .to_string();
    let normalized = stripped.split_whitespace().collect::<Vec<_>>().join(" ");
    let lower = normalized.to_ascii_lowercase();

    // 直接 SELECT
    if lower.starts_with("select ") {
        let table_ref = analyze_simple_select(&normalized, connection_id, database, kind)?;
        return Some((table_ref, normalized));
    }

    // EXECUTE 场景已移至 try_init_query_edit_context 处理（需要执行 SELECT @var）
    None
}

/// 从 SET @var = ... 中检查变量是否存在（不解析具体内容）
pub(super) fn has_variable_definition(
    var_name: &str,
    all_statements: &[String],
) -> bool {
    let var_lower = var_name.to_ascii_lowercase();
    all_statements.iter().any(|s| {
        let stripped = Regex::new(r#"--[^\n]*|/\*[\s\S]*?\*/"#)
            .ok().map(|r| r.replace_all(s, " ").to_string())
            .unwrap_or_else(|| s.to_string());
        let lower = strip_leading_sql_comments(&stripped)
            .trim()
            .to_ascii_lowercase();
        lower.starts_with("set ") && lower.contains(&var_lower)
    })
}

/// 从 PREPARE stmtN FROM @var 中提取变量名
pub(super) fn extract_prepare_var_name(
    stmt_name_lower: &str,
    all_statements: &[String],
) -> Option<String> {
    for prep_sql in all_statements {
        let prep_stripped = Regex::new(r#"--[^\n]*|/\*[\s\S]*?\*/"#)
            .ok()?
            .replace_all(prep_sql, " ")
            .to_string();
        let prep_norm = strip_leading_sql_comments(&prep_stripped)
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        let prep_lower = prep_norm.to_ascii_lowercase();
        if prep_lower.starts_with("prepare ") {
            let after_prepare = &prep_lower[8..];
            let parts: Vec<&str> = after_prepare.split_whitespace().collect();
            if parts.len() >= 3 && parts[0] == stmt_name_lower && parts[1] == "from" {
                let var_name = parts[2].trim_end_matches([';', ',']);
                if var_name.starts_with('@') {
                    return Some(var_name.to_string());
                }
            }
        }
    }
    None
}

/// 当表名/模式名被变量截断（以 _ 结尾）时，在 schema cache 中前缀匹配实际表名
pub(super) fn resolve_partial_table_ref(
    partial: &TableRef,
    schema_cache: &SchemaCache,
    trigger: &QueryEditContextTrigger,
) -> Option<TableRef> {
    let partial_table = &partial.table;
    let partial_schema = partial.schema.as_deref().unwrap_or("");

    // 在 schema cache 中搜索匹配的 schema（限定当前连接）
    let matching_schemas: Vec<String> = if partial_schema.ends_with('_') {
        schema_cache
            .schema_names_for(&partial.connection_id)
            .iter()
            .filter(|s| s.starts_with(partial_schema))
            .map(|s| s.to_string())
            .collect()
    } else {
        vec![partial_schema.to_string()]
    };

    // 也搜索 database_tables（schema 名可能存为 database）
    let matching_databases: Vec<String> = if partial_schema.ends_with('_') {
        schema_cache
            .database_names_for(&partial.connection_id)
            .iter()
            .filter(|d| d.starts_with(partial_schema))
            .map(|d| d.to_string())
            .collect()
    } else {
        vec![]
    };

    // 在每个匹配的 schema/database 中搜索匹配的表名
    let mut candidates: Vec<(Option<String>, String)> = Vec::new(); // (schema, table)

    for schema in &matching_schemas {
        for t in schema_cache.tables_for_schema(&partial.connection_id, schema) {
            if t.starts_with(partial_table) {
                candidates.push((Some(schema.clone()), t));
            }
        }
    }
    for db in &matching_databases {
        for t in schema_cache.tables_for_database(&partial.connection_id, db) {
            if t.starts_with(partial_table) {
                candidates.push((Some(db.clone()), t));
            }
        }
    }

    // 如果没有 schema/database 匹配，尝试在连接内全部表名中搜索
    if candidates.is_empty() && partial_schema.is_empty() {
        for (t, _is_view) in schema_cache.table_names_for(Some(&partial.connection_id), None) {
            if t.starts_with(partial_table) {
                candidates.push((None, t.to_string()));
            }
        }
    }

    // 只有一个候选时直接返回
    if candidates.len() == 1 {
        let (schema, table) = candidates.into_iter().next().unwrap();
        return Some(TableRef {
            connection_id: partial.connection_id.clone(),
            database: trigger.database.clone(),
            schema,
            table,
            is_view: false,
        });
    }

    // 多个候选时，尝试用当前数据库限定
    if candidates.len() > 1 {
        if let Some(ref target_db) = trigger.database {
            let filtered: Vec<_> = candidates
                .iter()
                .filter(|(s, _)| s.as_ref() == Some(target_db))
                .cloned()
                .collect();
            if filtered.len() == 1 {
                let (schema, table) = filtered.into_iter().next().unwrap();
                return Some(TableRef {
                    connection_id: partial.connection_id.clone(),
                    database: trigger.database.clone(),
                    schema,
                    table,
                    is_view: false,
                });
            }
        }
        // 仍然多个候选，取第一个
        let (schema, table) = candidates.into_iter().next().unwrap();
        return Some(TableRef {
            connection_id: partial.connection_id.clone(),
            database: trigger.database.clone(),
            schema,
            table,
            is_view: false,
        });
    }

    None
}

/// 在客户端解析脚本里 `SET @var = ...` 的字符串值。
/// 支持字符串字面量、@变量、CONCAT、SUBSTRING/SUBSTR/MID、LEFT、RIGHT，
/// 用于 `PREPARE ... FROM @var` + `EXECUTE ...` 场景下还原真实 SQL，
/// 避免依赖连接池里同一会话的用户变量。
pub(super) fn resolve_variable_value(var_name: &str, statements: &[String]) -> Option<String> {
    let target = var_name.trim().trim_start_matches('@').to_ascii_lowercase();
    if target.is_empty() {
        return None;
    }
    let mut values: std::collections::HashMap<String, String> = std::collections::HashMap::new();
    for statement in statements {
        let stripped = Regex::new(r"--[^\n]*|/\*[\s\S]*?\*/")
            .ok()?
            .replace_all(statement, " ")
            .to_string();
        let text = strip_leading_sql_comments(&stripped).trim();
        if !text.to_ascii_lowercase().starts_with("set ") {
            continue;
        }
        let rest = text[4..].trim_start();
        let Some((left, right)) = split_set_assignment(rest) else {
            continue;
        };
        let left = left.trim().trim_end_matches(':').trim();
        if !left.starts_with('@') {
            continue;
        }
        let name = left[1..].trim().to_ascii_lowercase();
        if name.is_empty() {
            continue;
        }
        match eval_set_expression(right.trim(), &values) {
            Some(value) => {
                values.insert(name.clone(), value);
            }
            None => {
                values.remove(&name);
            }
        }
        if name == target {
            return values.get(&target).cloned();
        }
    }
    None
}

/// 去掉语句开头的空白与注释（`--` / `#` / `/* */`）。
fn strip_leading_sql_comments(mut text: &str) -> &str {
    loop {
        text = text.trim_start();
        if text.starts_with("--") || text.starts_with('#') {
            match text.find('\n') {
                Some(index) => text = &text[index + 1..],
                None => return "",
            }
        } else if text.starts_with("/*") {
            match text.find("*/") {
                Some(index) => text = &text[index + 2..],
                None => return "",
            }
        } else {
            return text;
        }
    }
}

/// 提取 `EXECUTE stmt` 里的语句名（小写）。
fn execute_statement_name(statement: &str) -> Option<String> {
    let trimmed = statement.trim();
    if !trimmed.to_ascii_lowercase().starts_with("execute ") {
        return None;
    }
    let name = trimmed.get(8..)?.split_whitespace().next()?;
    let name = name
        .trim_matches(|ch: char| matches!(ch, ';' | ','))
        .trim()
        .to_ascii_lowercase();
    (!name.is_empty()).then_some(name)
}

/// 解析 `PREPARE name FROM source`，返回 (小写语句名, source 原文)。
fn parse_prepare_statement(statement: &str) -> Option<(String, String)> {
    let trimmed = statement.trim();
    if !trimmed.to_ascii_lowercase().starts_with("prepare ") {
        return None;
    }
    let rest = trimmed.get(8..)?.trim_start();
    let name_end = rest.find(char::is_whitespace)?;
    let name = rest[..name_end]
        .trim_matches(|ch: char| matches!(ch, ';' | ','))
        .trim()
        .to_ascii_lowercase();
    if name.is_empty() {
        return None;
    }
    let after_name = rest[name_end..].trim_start();
    if !after_name.get(..4)?.eq_ignore_ascii_case("from") {
        return None;
    }
    let source = after_name[4..].trim_start().trim_end_matches(';').trim();
    if source.is_empty() {
        return None;
    }
    Some((name, source.to_string()))
}

/// 把 `EXECUTE stmt` 还原成对应 `PREPARE` 的真实 SQL。
/// 按脚本顺序模拟 `SET` / `PREPARE`，同一语句名被多次准备且结果不同时视为歧义，返回 None。
pub(super) fn prepared_statement_sql(statement: &str, all_statements: &[String]) -> Option<String> {
    let target = execute_statement_name(statement)?;
    let mut values: std::collections::HashMap<String, String> = std::collections::HashMap::new();
    let mut prepared: std::collections::HashMap<String, String> = std::collections::HashMap::new();
    let mut resolved: Option<String> = None;
    let mut ambiguous = false;
    for raw in all_statements {
        let trimmed = strip_leading_sql_comments(raw)
            .trim()
            .trim_end_matches(';')
            .trim();
        let lower = trimmed.to_ascii_lowercase();
        if lower.starts_with("set ") {
            if let Some((left, right)) = split_set_assignment(trimmed[4..].trim_start()) {
                let left = left.trim().trim_end_matches(':').trim();
                if let Some(name) = left.strip_prefix('@') {
                    let name = name.trim().to_ascii_lowercase();
                    if name.is_empty() {
                        continue;
                    }
                    match eval_set_expression(right.trim(), &values) {
                        Some(value) => {
                            values.insert(name, value);
                        }
                        None => {
                            values.remove(&name);
                        }
                    }
                }
            }
            continue;
        }
        if let Some((name, source)) = parse_prepare_statement(trimmed) {
            match eval_set_expression(&source, &values) {
                Some(sql) => {
                    prepared.insert(name, sql);
                }
                None => {
                    prepared.remove(&name);
                }
            }
            continue;
        }
        if execute_statement_name(trimmed).as_deref() == Some(target.as_str()) {
            match prepared.get(&target) {
                Some(sql) => {
                    if resolved.as_ref().is_some_and(|previous| previous != sql) {
                        ambiguous = true;
                    }
                    resolved = Some(sql.clone());
                }
                None => {
                    ambiguous = true;
                }
            }
        }
    }
    if ambiguous {
        None
    } else {
        resolved
    }
}

/// 「仅查询」模式：按顺序模拟 `SET @var` / `PREPARE` / `EXECUTE`，
/// 返回第一条不允许执行的语句；全部只读时返回 None。
pub(super) fn find_query_only_violation(
    statements: &[String],
    kind: DatabaseKind,
) -> Option<String> {
    let mut values: std::collections::HashMap<String, String> = std::collections::HashMap::new();
    let mut prepared: std::collections::HashMap<String, String> = std::collections::HashMap::new();
    for raw in statements {
        let trimmed = strip_leading_sql_comments(raw)
            .trim()
            .trim_end_matches(';')
            .trim();
        let lower = trimmed.to_ascii_lowercase();
        if lower.starts_with("set ") {
            // 服务器级 SET 仍然拦截（`SET @@global.*` 也以 `set @` 开头，先判断）
            if lower.starts_with("set global")
                || lower.starts_with("set persist")
                || lower.starts_with("set @@global")
            {
                return Some(raw.clone());
            }
            if let Some((left, right)) = split_set_assignment(trimmed[4..].trim_start()) {
                let left = left.trim().trim_end_matches(':').trim();
                if let Some(name) = left.strip_prefix('@') {
                    let name = name.trim().to_ascii_lowercase();
                    if !name.is_empty() {
                        match eval_set_expression(right.trim(), &values) {
                            Some(value) => {
                                values.insert(name, value);
                            }
                            None => {
                                values.remove(&name);
                            }
                        }
                    }
                }
            }
            if !lower.starts_with("set @") && !is_query_statement(trimmed, kind) {
                return Some(raw.clone());
            }
            continue;
        }
        if let Some((name, source)) = parse_prepare_statement(trimmed) {
            match eval_set_expression(&source, &values) {
                Some(sql) => {
                    prepared.insert(name, sql);
                }
                None => {
                    prepared.remove(&name);
                }
            }
            continue;
        }
        if lower.starts_with("deallocate prepare") {
            continue;
        }
        if let Some(name) = execute_statement_name(trimmed) {
            match prepared.get(&name) {
                Some(sql) if is_query_statement(sql, kind) => continue,
                _ => return Some(raw.clone()),
            }
        }
        if !is_query_statement(trimmed, kind) {
            return Some(raw.clone());
        }
    }
    None
}

/// 找到 `SET` 赋值里的 `=`（忽略字符串内的等号）。/// 找到 `SET` 赋值里的 `=`（忽略字符串内的等号）。
fn split_set_assignment(input: &str) -> Option<(&str, &str)> {
    let mut in_string = false;
    let mut escaped = false;
    for (index, ch) in input.char_indices() {
        if in_string {
            if escaped {
                escaped = false;
                continue;
            }
            match ch {
                '\\' => escaped = true,
                '\'' => in_string = false,
                _ => {}
            }
        } else if ch == '\'' {
            in_string = true;
        } else if ch == '=' {
            return Some((&input[..index], &input[index + 1..]));
        }
    }
    None
}

/// 表达式求值：字符串字面量 / @变量 / CONCAT / SUBSTRING / LEFT / RIGHT。
fn eval_set_expression(
    expression: &str,
    values: &std::collections::HashMap<String, String>,
) -> Option<String> {
    let expression = expression.trim().trim_end_matches(';').trim();
    if expression.is_empty() {
        return None;
    }
    if expression.starts_with('\'') {
        let (value, rest) = parse_set_string_literal(expression)?;
        return expression_ends(rest).then_some(value);
    }
    if expression.starts_with('@') {
        let name: String = expression[1..]
            .chars()
            .take_while(|ch| ch.is_alphanumeric() || matches!(ch, '_' | '$'))
            .collect();
        if name.is_empty() {
            return None;
        }
        return values.get(&name.to_ascii_lowercase()).cloned();
    }
    let (function, inner) = split_function_call(expression)?;
    let arguments = split_call_arguments(inner);
    match function.as_str() {
        "concat" => {
            let mut result = String::new();
            for argument in &arguments {
                result.push_str(&eval_set_expression(argument, values)?);
            }
            Some(result)
        }
        "substring" | "substr" | "mid" => eval_set_substring(&arguments, values),
        "left" => {
            if arguments.len() != 2 {
                return None;
            }
            let value = eval_set_expression(arguments[0], values)?;
            let count = parse_set_integer(arguments[1])?.max(0) as usize;
            Some(value.chars().take(count).collect())
        }
        "right" => {
            if arguments.len() != 2 {
                return None;
            }
            let value = eval_set_expression(arguments[0], values)?;
            let count = parse_set_integer(arguments[1])?.max(0) as usize;
            let chars: Vec<char> = value.chars().collect();
            Some(chars[chars.len().saturating_sub(count)..].iter().collect())
        }
        _ => None,
    }
}

/// SUBSTRING(str, pos[, len])，pos 支持负数（从末尾数）。
fn eval_set_substring(
    arguments: &[&str],
    values: &std::collections::HashMap<String, String>,
) -> Option<String> {
    if arguments.len() < 2 || arguments.len() > 3 {
        return None;
    }
    let value = eval_set_expression(arguments[0], values)?;
    let position = parse_set_integer(arguments[1])?;
    let chars: Vec<char> = value.chars().collect();
    if position == 0 {
        return Some(String::new());
    }
    let start = if position > 0 {
        (position - 1) as usize
    } else {
        let offset = position.unsigned_abs() as usize;
        // MySQL：负数位置超出字符串长度时返回空串
        if offset > chars.len() {
            return Some(String::new());
        }
        chars.len() - offset
    };
    if start >= chars.len() {
        return Some(String::new());
    }
    let take = if arguments.len() == 3 {
        parse_set_integer(arguments[2])?.max(0) as usize
    } else {
        chars.len() - start
    };
    let end = (start + take).min(chars.len());
    Some(chars[start..end].iter().collect())
}

fn parse_set_integer(input: &str) -> Option<i64> {
    input.trim().trim_start_matches('+').parse().ok()
}

/// 解析 SQL 单引号字符串字面量，返回内容与剩余部分。
fn parse_set_string_literal(input: &str) -> Option<(String, &str)> {
    if !input.starts_with('\'') {
        return None;
    }
    let mut value = String::new();
    let mut iter = input.char_indices().skip(1).peekable();
    while let Some((index, ch)) = iter.next() {
        match ch {
            '\\' => {
                if let Some((_, next)) = iter.next() {
                    value.push(next);
                }
            }
            '\'' => {
                if let Some((_, '\'')) = iter.peek() {
                    iter.next();
                    value.push('\'');
                } else {
                    return Some((value, &input[index + ch.len_utf8()..]));
                }
            }
            _ => value.push(ch),
        }
    }
    None
}

/// 表达式结束后只允许分号或注释（例如 `SET ...; # note`）。
fn expression_ends(rest: &str) -> bool {
    let rest = rest.trim_start();
    rest.is_empty()
        || rest.starts_with(';')
        || rest.starts_with('#')
        || rest.starts_with("--")
        || rest.starts_with("/*")
}

/// 解析 `func(args)`，要求函数名是合法标识符，返回小写函数名与括号内文本。
fn split_function_call(expression: &str) -> Option<(String, &str)> {
    let open = expression.find('(')?;
    let name = expression[..open].trim();
    if name.is_empty() || !name.chars().all(|ch| ch.is_alphanumeric() || ch == '_') {
        return None;
    }
    let mut depth = 0usize;
    for (offset, ch) in expression[open..].char_indices() {
        match ch {
            '(' => depth += 1,
            ')' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    let after = &expression[open + offset + 1..];
                    if !expression_ends(after) {
                        return None;
                    }
                    return Some((
                        name.to_ascii_lowercase(),
                        &expression[open + 1..open + offset],
                    ));
                }
            }
            _ => {}
        }
    }
    None
}

/// 按顶层逗号拆分函数参数（忽略字符串与嵌套括号里的逗号）。
fn split_call_arguments(input: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut start = 0usize;
    let mut depth = 0usize;
    let mut in_string = false;
    let mut escaped = false;
    for (index, ch) in input.char_indices() {
        if in_string {
            if escaped {
                escaped = false;
                continue;
            }
            match ch {
                '\\' => escaped = true,
                '\'' => in_string = false,
                _ => {}
            }
            continue;
        }
        match ch {
            '\'' => in_string = true,
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => {
                parts.push(input[start..index].trim());
                start = index + 1;
            }
            _ => {}
        }
    }
    let tail = input[start..].trim();
    if !tail.is_empty() {
        parts.push(tail);
    }
    parts
}

/// 分析简单 SELECT 语句，提取单表引用
pub(super) fn analyze_simple_select(
    sql: &str,
    connection_id: &str,
    database: Option<&str>,
    kind: DatabaseKind,
) -> Option<TableRef> {
    let lower = sql.to_ascii_lowercase();
    if !lower.starts_with("select ") {
        return None;
    }

    // 检测顶层关键字
    let forbidden = [
        " join ", " inner ", " left ", " right ", " outer ", " cross ", " full ", " natural ",
        " union ", " intersect ", " except ",
        " group by ", " having ",
        " into ", " update ", " delete ", " insert ",
    ];
    let chars: Vec<char> = sql.chars().collect();
    let mut depth = 0i32;
    let mut top_level = String::new();
    for ch in &chars {
        match ch {
            '(' => depth += 1,
            ')' => depth -= 1,
            _ if depth <= 0 => top_level.push(*ch),
            _ => {}
        }
    }
    let top_lower = top_level.to_ascii_lowercase();

    if top_lower.contains("select ") && top_lower.starts_with("select ") {
        let after_select = &top_lower[7..];
        if after_select.contains(" select ") {
            return None;
        }
    }
    for kw in &forbidden {
        if top_lower.contains(*kw) {
            return None;
        }
    }

    let agg_funcs = ["count(", "sum(", "avg(", "min(", "max("];
    for func in &agg_funcs {
        if top_lower.contains(func) {
            return None;
        }
    }

    let from_re = Regex::new(r#"(?i)\bFROM\s+(`[^`]+`|"[^"]+"|[a-zA-Z_]\w*(?:\.[a-zA-Z_]\w*)?)"#).ok()?;
    let caps = from_re.captures(sql)?;
    let table_token = caps.get(1)?.as_str();

    let (schema, table_name) = if let Some(dot_pos) = table_token.rfind('.') {
        let s = &table_token[..dot_pos];
        let t = &table_token[dot_pos + 1..];
        (
            Some(unquote_identifier(s, kind)),
            unquote_identifier(t, kind),
        )
    } else {
        (None, unquote_identifier(table_token, kind))
    };

    if table_name.is_empty() {
        return None;
    }

    // MySQL 的 schema 就是 database；PostgreSQL/SQLite 的 schema 不能当库名，
    // 否则保存修改时会连接到错误的数据库。
    let database = match kind {
        DatabaseKind::MySql => schema
            .clone()
            .or_else(|| database.map(|value| value.to_string())),
        DatabaseKind::Postgres | DatabaseKind::Sqlite | DatabaseKind::MongoDb => {
            database.map(|value| value.to_string())
        }
    };
    Some(TableRef {
        connection_id: connection_id.to_string(),
        database,
        schema,
        table: table_name,
        is_view: false,
    })
}

/// 去除标识符的引号（反引号、双引号）
pub(super) fn unquote_identifier(s: &str, _kind: DatabaseKind) -> String {
    let s = s.trim();
    if (s.starts_with('`') && s.ends_with('`'))
        || (s.starts_with('"') && s.ends_with('"'))
    {
        s[1..s.len() - 1].to_string()
    } else {
        s.to_string()
    }
}

pub(super) fn summary_row_selected(tab: &TableSummaryTabState, row_index: usize) -> bool {
    tab.selected_indices.contains(&row_index)
}

pub(super) fn set_single_summary_selection(tab: &mut TableSummaryTabState, row_index: usize) {
    tab.selected_indices.clear();
    tab.selected_indices.insert(row_index);
}

pub(super) fn toggle_summary_selection(tab: &mut TableSummaryTabState, row_index: usize) {
    if !tab.selected_indices.remove(&row_index) {
        tab.selected_indices.insert(row_index);
    }
}

pub(super) fn extend_summary_selection(tab: &mut TableSummaryTabState, row_index: usize) {
    let anchor = tab.selected_indices.iter().copied().max().unwrap_or(row_index);
    tab.selected_indices.clear();
    // 范围选择只在当前筛选/排序后的可见行之间进行，
    // 避免把中间被筛掉/隐藏的原始索引也纳入选区
    let visible = &tab.cached_sorted_indices;
    match (
        visible.iter().position(|&i| i == anchor),
        visible.iter().position(|&i| i == row_index),
    ) {
        (Some(a), Some(c)) => {
            for &i in &visible[a.min(c)..=a.max(c)] {
                tab.selected_indices.insert(i);
            }
        }
        _ => {
            tab.selected_indices.insert(row_index);
        }
    }
}

pub(super) fn format_count(v: i64) -> String {
    let s = v.to_string();
    let mut result = String::new();
    for (i, c) in s.chars().rev().enumerate() {
        if i > 0 && i % 3 == 0 {
            result.push(',');
        }
        result.push(c);
    }
    result.chars().rev().collect()
}

pub(super) fn summary_table_columns(db_kind: DatabaseKind) -> Vec<(&'static str, f32, bool)> {
    // (header, initial_width, is_numeric)
    match db_kind {
        DatabaseKind::MySql => vec![
            (tr!("表名"), 150.0, false),
            (tr!("行数"), 90.0, true),
            (tr!("总大小"), 80.0, true),
            (tr!("数据大小"), 80.0, true),
            (tr!("索引大小"), 80.0, true),
            (tr!("引擎"), 70.0, false),
            (tr!("排序规则"), 110.0, false),
            (tr!("主键"), 100.0, false),
            (tr!("注释"), 150.0, false),
            (tr!("类型"), 80.0, false),
            (tr!("创建时间"), 140.0, false),
        ],
        DatabaseKind::Postgres => vec![
            (tr!("表名"), 150.0, false),
            (tr!("行数"), 90.0, true),
            (tr!("总大小"), 80.0, true),
            (tr!("数据大小"), 80.0, true),
            (tr!("索引大小"), 80.0, true),
            (tr!("主键"), 100.0, false),
            (tr!("注释"), 200.0, false),
            (tr!("类型"), 100.0, false),
        ],
        DatabaseKind::MongoDb => vec![
            (tr!("集合名"), 200.0, false),
            (tr!("文档数"), 120.0, true),
            (tr!("总大小"), 120.0, true),
            (tr!("数据大小"), 120.0, true),
            (tr!("索引大小"), 120.0, true),
            (tr!("主键"), 150.0, false),
            (tr!("类型"), 100.0, false),
        ],
        DatabaseKind::Sqlite => vec![
            (tr!("表名"), 150.0, false),
            (tr!("行数"), 90.0, true),
            (tr!("总大小"), 80.0, true),
            (tr!("数据大小"), 80.0, true),
            (tr!("索引大小"), 80.0, true),
            (tr!("主键"), 100.0, false),
            (tr!("类型"), 100.0, false),
        ],
    }
}

/// 视图筛选时的列定义（无行数、大小等统计列）
pub(super) fn summary_view_columns(db_kind: DatabaseKind) -> Vec<(&'static str, f32, bool)> {
    match db_kind {
        DatabaseKind::MySql => vec![
            (tr!("表名"), 150.0, false),
            (tr!("引擎"), 70.0, false),
            (tr!("排序规则"), 110.0, false),
            (tr!("注释"), 150.0, false),
            (tr!("创建时间"), 140.0, false),
        ],
        DatabaseKind::Postgres => vec![
            (tr!("表名"), 150.0, false),
            (tr!("注释"), 200.0, false),
        ],
        DatabaseKind::MongoDb => vec![
            (tr!("集合名"), 200.0, false),
            (tr!("类型"), 100.0, false),
        ],
        DatabaseKind::Sqlite => vec![
            (tr!("表名"), 150.0, false),
            (tr!("类型"), 100.0, false),
        ],
    }
}

/// 存储过程/函数筛选时的列定义
pub(super) fn summary_routine_columns(db_kind: DatabaseKind) -> Vec<(&'static str, f32, bool)> {
    match db_kind {
        DatabaseKind::MySql => vec![
            (tr!("表名"), 150.0, false),
            (tr!("类型"), 80.0, false),
            (tr!("注释"), 150.0, false),
            (tr!("创建时间"), 140.0, false),
        ],
        DatabaseKind::Postgres => vec![
            (tr!("表名"), 150.0, false),
            (tr!("类型"), 100.0, false),
        ],
        DatabaseKind::MongoDb => vec![],
        DatabaseKind::Sqlite => vec![],
    }
}

pub(super) fn estimate_summary_column_widths(
    cols: &[(&str, f32, bool)],
    summaries: &[driver_api::TableSummary],
) -> Vec<f32> {
    cols.iter()
        .enumerate()
        .map(|(col_idx, &(header, _, _))| {
            let header_w = estimate_table_header_width(header);
            let body_w = summaries
                .iter()
                .take(300)
                .map(|s| estimate_table_text_width(&summary_cell_value(s, col_idx, cols)) + 20.0)
                .fold(0.0, f32::max);
            let body_auto = body_w.clamp(88.0, 300.0);
            header_w.max(body_auto).max(88.0)
        })
        .collect()
}

pub(super) fn summary_cell_value(summary: &driver_api::TableSummary, col_index: usize, cols: &[(&str, f32, bool)]) -> String {
    // cols 里的列名已被 tr! 翻译成当前语言，比较时也要用翻译后的结果
    let col_name = cols.get(col_index).map(|c| c.0).unwrap_or_default();
    match col_name {
        _ if col_name == tr!("表名") || col_name == tr!("集合名") => summary.name.clone(),
        _ if col_name == tr!("类型") => summary.table_type.clone(),
        _ if col_name == tr!("行数") || col_name == tr!("文档数") => summary.row_count.map_or(String::new(), |v| format_count(v)),
        _ if col_name == tr!("总大小") => summary.total_size.map_or(String::new(), |v| format_bytes(v as u64)),
        _ if col_name == tr!("数据大小") => summary.data_size.map_or(String::new(), |v| format_bytes(v as u64)),
        _ if col_name == tr!("索引大小") => summary.index_size.map_or(String::new(), |v| format_bytes(v as u64)),
        _ if col_name == tr!("引擎") => summary.engine.clone().unwrap_or_default(),
        _ if col_name == tr!("排序规则") => summary.collation.clone().unwrap_or_default(),
        _ if col_name == tr!("主键") => summary.primary_keys.join(", "),
        _ if col_name == tr!("注释") => summary.comment.clone().unwrap_or_default(),
        _ if col_name == tr!("创建时间") => summary.create_time.as_ref().map_or(String::new(), |v| {
            if v.len() >= 19 { v[..19].to_string() } else { v.clone() }
        }),
        _ => String::new(),
    }
}

pub(super) fn summary_to_node(s: &driver_api::TableSummary, tab: &TableSummaryTabState) -> ExplorerNode {
    ExplorerNode {
        id: format!("{}::{}", tab.connection_id, s.name),
        connection_id: tab.connection_id.clone(),
        name: s.name.clone(),
        node_type: if s.table_type == "PROCEDURE" {
            ExplorerNodeType::Procedure
        } else if s.table_type == "FUNCTION" {
            ExplorerNodeType::Function
        } else if s.table_type == "VIEW" || s.table_type == "MATERIALIZED VIEW" {
            ExplorerNodeType::View
        } else {
            ExplorerNodeType::Table
        },
        parent_id: Some(String::new()),
        database: Some(tab.database.clone()),
        schema: tab.schema.clone(),
        expandable: false,
        loaded: true,
    }
}

/// 只有存在主键时才能安全地按行定位 UPDATE / DELETE。
/// 没有主键时，"整行所有列匹配"的兜底会把重复行一起改掉或删掉。
pub(super) fn definition_has_primary_key(definition: Option<&TableDefinition>) -> bool {
    definition.is_some_and(|definition| {
        definition.columns.iter().any(|column| column.primary_key)
    })
}

pub(super) fn sort_query_result_rows(result: &mut QueryResult, sort_state: &TableSortState) {
    let active: Vec<_> = sort_state
        .clauses
        .iter()
        .filter(|c| c.enabled && c.column.is_some())
        .collect();
    if active.is_empty() {
        return;
    }
    result.rows.sort_by(|left, right| {
        for clause in &active {
            let col = clause.column.as_deref().unwrap();
            let ordering = compare_table_cell_value(left.get(col), right.get(col));
            let ordering = if clause.descending {
                ordering.reverse()
            } else {
                ordering
            };
            if ordering != Ordering::Equal {
                return ordering;
            }
        }
        Ordering::Equal
    });
}

pub(super) fn compare_table_cell_value(
    left: Option<&QueryCellValue>,
    right: Option<&QueryCellValue>,
) -> Ordering {
    match (left, right) {
        (None | Some(QueryCellValue::Null), None | Some(QueryCellValue::Null)) => {
            return Ordering::Equal;
        }
        (None | Some(QueryCellValue::Null), _) => return Ordering::Greater,
        (_, None | Some(QueryCellValue::Null)) => return Ordering::Less,
        (Some(QueryCellValue::Text(left)), Some(QueryCellValue::Text(right))) => {
            return compare_text_cell_value(left, right);
        }
        // 二进制列按显示形式（0x…）比较，保证排序稳定
        (Some(left), Some(right)) => left.display_text().cmp(&right.display_text()),
    }
}

pub(super) fn compare_text_cell_value(left: &str, right: &str) -> Ordering {
    let left = left.trim();
    let right = right.trim();

    match (left.is_empty(), right.is_empty()) {
        (true, true) => return Ordering::Equal,
        (true, false) => return Ordering::Greater,
        (false, true) => return Ordering::Less,
        _ => {}
    }

    if let (Ok(left_num), Ok(right_num)) = (left.parse::<f64>(), right.parse::<f64>()) {
        return left_num
            .partial_cmp(&right_num)
            .unwrap_or(Ordering::Equal);
    }

    let left_lower = left.to_lowercase();
    let right_lower = right.to_lowercase();
    left_lower.cmp(&right_lower).then_with(|| left.cmp(right))
}

pub(super) fn estimate_query_column_widths(
    columns: &[String],
    rows: &[BTreeMap<String, QueryCellValue>],
) -> Vec<f32> {
    columns
        .iter()
        .map(|column| {
            let header_width = estimate_table_header_width(column);
            let body_width = rows
                .iter()
                .take(300)
                .filter_map(|row| row.get(column))
                .map(|value| estimate_table_text_width(&query_cell_display_text(value, false, None).text) + 20.0)
                .fold(0.0, f32::max);

            let body_auto_width = body_width.clamp(88.0, 260.0);
            header_width.max(body_auto_width).max(88.0)
        })
        .collect()
}

pub(super) fn estimate_result_column_widths(result: &QueryResult) -> Vec<f32> {
    estimate_query_column_widths(&result.columns, &result.rows)
}

pub(super) fn estimate_table_header_width(text: &str) -> f32 {
    estimate_table_text_width(text) + 44.0
}

pub(super) fn estimate_table_text_width(text: &str) -> f32 {
    text.chars()
        .take(40)
        .map(|ch| match ch {
            '0'..='9' => 7.0,
            'a'..='z' | 'A'..='Z' | '_' | '-' | '.' | ':' | '/' => 7.6,
            '\u{4E00}'..='\u{9FFF}' => 13.0,
            _ if ch.is_ascii_punctuation() => 6.8,
            _ if ch.is_whitespace() => 4.5,
            _ => 9.0,
        })
        .sum()
}

pub(super) fn estimate_row_number_width(total_rows: usize) -> f32 {
    let digits = if total_rows == 0 { 1 } else { (total_rows as f64).log10().floor() as usize + 1 };
    (digits as f32) * 7.0 + 20.0
}

pub(super) fn table_display_text(text: &str, weak: bool, column_type: Option<&str>) -> TableCellDisplay {
    let trimmed = text.trim();
    let first_line_raw = trimmed.split('\n').next().unwrap_or(trimmed);
    let first_line = if first_line_raw.chars().count() > MAX_DISPLAY_TEXT_LEN {
        Cow::Owned(first_line_raw.chars().take(MAX_DISPLAY_TEXT_LEN).collect())
    } else {
        Cow::Borrowed(first_line_raw)
    };
    if weak {
        return TableCellDisplay {
            text: first_line.to_string(),
            tone: TableCellTone::Weak,
            align: TableCellAlign::Center,
            monospace: true,
        };
    }

    // 列类型已知时，按类型决定对齐，不再逐行猜测
    if let Some(ct) = column_type {
        let (align, monospace) = if is_numeric_type(ct) {
            (TableCellAlign::Right, true)
        } else {
            (TableCellAlign::Left, false)
        };
        return TableCellDisplay {
            text: first_line.to_string(),
            tone: TableCellTone::Normal,
            align,
            monospace,
        };
    }

    if looks_like_number(first_line.as_ref()) {
        return TableCellDisplay {
            text: first_line.to_string(),
            tone: TableCellTone::Normal,
            align: TableCellAlign::Right,
            monospace: true,
        };
    }

    if looks_like_json(first_line.as_ref()) {
        return TableCellDisplay {
            text: first_line.to_string(),
            tone: TableCellTone::Accent,
            align: TableCellAlign::Left,
            monospace: true,
        };
    }

    if looks_like_datetime(first_line.as_ref()) {
        return TableCellDisplay {
            text: first_line.to_string(),
            tone: TableCellTone::Normal,
            align: TableCellAlign::Left,
            monospace: true,
        };
    }

    TableCellDisplay {
        text: first_line.to_string(),
        tone: TableCellTone::Normal,
        align: TableCellAlign::Left,
        monospace: false,
    }
}

pub(super) fn query_cell_display_text(value: &QueryCellValue, weak: bool, column_type: Option<&str>) -> TableCellDisplay {
    match value {
        QueryCellValue::Null => {
            let (align, monospace) = if let Some(ct) = column_type {
                if is_numeric_type(ct) {
                    (TableCellAlign::Right, true)
                } else {
                    (TableCellAlign::Left, false)
                }
            } else {
                (TableCellAlign::Center, false)
            };
            TableCellDisplay {
                text: "(NULL)".into(),
                tone: TableCellTone::Weak,
                align,
                monospace,
            }
        }
        QueryCellValue::Text(text) if text.is_empty() => TableCellDisplay {
            text: String::new(),
            tone: TableCellTone::Normal,
            align: if column_type.is_some_and(|ct| is_numeric_type(ct)) { TableCellAlign::Right } else { TableCellAlign::Left },
            monospace: false,
        },
        QueryCellValue::Text(text) => table_display_text(text, weak, column_type),
        QueryCellValue::Bytes(bytes) => TableCellDisplay {
            text: format!("0x{}", hex::encode(bytes)),
            tone: TableCellTone::Weak,
            align: TableCellAlign::Left,
            monospace: true,
        },
    }
}

pub(super) fn looks_like_number(text: &str) -> bool {
    !text.is_empty()
        && text
            .chars()
            .all(|ch| ch.is_ascii_digit() || matches!(ch, '.' | '-' | '+' | ','))
}

pub(super) fn looks_like_json(text: &str) -> bool {
    (text.starts_with('{') && text.ends_with('}')) || (text.starts_with('[') && text.ends_with(']'))
}

pub(super) fn looks_like_datetime(text: &str) -> bool {
    // ISO 8601: 必须以 4 位年份开头，避免误匹配数值范围（如 "100-200"）
    if text.len() < 10 || !text.as_bytes()[0].is_ascii_digit() || !text.as_bytes()[1].is_ascii_digit()
        || !text.as_bytes()[2].is_ascii_digit() || !text.as_bytes()[3].is_ascii_digit()
    {
        return false;
    }
    (text.contains('-') && text.contains(':'))
        || text.ends_with('Z')
        || (text.contains('T') && text.chars().any(|ch| ch.is_ascii_digit()))
        // 日期部分：YYYY-MM-DD 且长度恰好为 10
        || (text.len() == 10 && text.as_bytes().get(4) == Some(&b'-') && text.as_bytes().get(7) == Some(&b'-'))
}
