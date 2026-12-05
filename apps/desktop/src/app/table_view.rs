//! 表/结果展示辅助：列宽估算、单元格文本、排序与汇总列。

use super::*;
use super::structure::*;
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
        let lower = stripped.to_ascii_lowercase();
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
        let prep_norm = prep_stripped.split_whitespace().collect::<Vec<_>>().join(" ");
        let prep_lower = prep_norm.to_ascii_lowercase();
        if prep_lower.starts_with("prepare ") {
            let after_prepare = &prep_lower[8..];
            let parts: Vec<&str> = after_prepare.split_whitespace().collect();
            if parts.len() >= 3 && parts[0] == stmt_name_lower && parts[1] == "from" {
                let var_name = parts[2];
                if var_name.starts_with('@') {
                    return Some(var_name.to_string());
                }
            }
        }
    }
    None
}

/// 从表达式（字符串字面量或 CONCAT）中提取表名，返回 (TableRef, 解析出的SQL)
pub(super) fn extract_table_from_expression(
    expr: &str,
    connection_id: &str,
    database: Option<&str>,
    kind: DatabaseKind,
) -> Option<(TableRef, String)> {
    let expr_trimmed = expr.trim();

    // 情况1: 直接字符串字面量 'SELECT * from schema.table where ...'
    if expr_trimmed.starts_with('\'') {
        let inner = extract_string_literal(expr_trimmed)?;
        if let Some(table_ref) = analyze_simple_select(&inner, connection_id, database, kind) {
            return Some((table_ref, inner));
        }
    }

    // 情况2: CONCAT('SELECT * from prefix', @var, '.table_part', @var, ...)
    let concat_lower = expr_trimmed.to_ascii_lowercase();
    if concat_lower.starts_with("concat(") || concat_lower.starts_with("concat (") {
        let inner_start = expr_trimmed.find('(')? + 1;
        let inner_end = find_matching_paren(expr_trimmed, inner_start - 1)?;
        let inner = &expr_trimmed[inner_start..inner_end];
        // 提取所有字符串字面量
        let literals = extract_all_string_literals(inner);
        if literals.is_empty() {
            return None;
        }
        // 拼接字面量作为解析后的 SQL
        let reconstructed = literals.join("");
        if let Some(table_ref) = analyze_simple_select(&reconstructed, connection_id, database, kind) {
            return Some((table_ref, reconstructed));
        }
        // 如果拼接后无法解析，尝试从字面量中提取表名模式
        if let Some(table_ref) = extract_table_from_concat_literals(&literals, connection_id, database, kind) {
            return Some((table_ref, reconstructed));
        }
    }
    None
}

/// 从 CONCAT 的字面量片段中推断表名
pub(super) fn extract_table_from_concat_literals(
    literals: &[String],
    connection_id: &str,
    database: Option<&str>,
    kind: DatabaseKind,
) -> Option<TableRef> {
    // 拼接所有字面量
    let combined = literals.join("");
    let lower = combined.to_ascii_lowercase();

    // 找 "from " 后面的内容
    let from_pos = lower.find("from ")?;
    let after_from = &combined[from_pos + 5..];
    let _after_from_lower = &lower[from_pos + 5..];

    // 提取表名部分（可能被变量截断，如 "testing_zeus_plutus_" + @db + ".pmt_order_original_" + @tbl）
    // 尝试匹配 schema.table 模式
    let from_re = Regex::new(r#"(?i)([`"\w]+(?:\.[`"\w]+)?)"#).ok()?;
    if let Some(caps) = from_re.captures(after_from) {
        let token = caps.get(1)?.as_str();
        // 可能包含尾部下划线（被变量截断），去掉
        let cleaned = token.trim_end_matches('_');
        let (schema, table_name) = if let Some(dot_pos) = cleaned.rfind('.') {
            let s = &cleaned[..dot_pos];
            let t = &cleaned[dot_pos + 1..];
            (Some(unquote_identifier(s, kind)), unquote_identifier(t, kind))
        } else {
            (None, unquote_identifier(cleaned, kind))
        };
        if !table_name.is_empty() {
            return Some(TableRef {
                connection_id: connection_id.to_string(),
                database: database.map(|s| s.to_string()),
                schema,
                table: table_name,
                is_view: false,
            });
        }
    }
    None
}

/// 提取单引号字符串字面量内容
pub(super) fn extract_string_literal(s: &str) -> Option<String> {
    if !s.starts_with('\'') {
        return None;
    }
    let mut result = String::new();
    let mut chars = s[1..].chars();
    loop {
        match chars.next() {
            None => break,
            Some('\'') => {
                // 检查是否是转义的 ''
                if chars.clone().next() == Some('\'') {
                    result.push('\'');
                    chars.next();
                } else {
                    break;
                }
            }
            Some(c) => result.push(c),
        }
    }
    Some(result)
}

/// 提取表达式中所有单引号字符串字面量
pub(super) fn extract_all_string_literals(s: &str) -> Vec<String> {
    let mut literals = Vec::new();
    let mut chars = s.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\'' {
            let mut lit = String::new();
            loop {
                match chars.next() {
                    None => break,
                    Some('\'') => {
                        if chars.peek() == Some(&'\'') {
                            lit.push('\'');
                            chars.next();
                        } else {
                            break;
                        }
                    }
                    Some(c) => lit.push(c),
                }
            }
            literals.push(lit);
        }
    }
    literals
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

    Some(TableRef {
        connection_id: connection_id.to_string(),
        database: schema.as_ref().map(|s| s.to_string()).or_else(|| database.map(|s| s.to_string())),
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
