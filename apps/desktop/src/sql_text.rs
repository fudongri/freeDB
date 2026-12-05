//! SQL 文本工具：语句拆分、只读判定、默认行数限制、EXPLAIN 改写。
//!
//! 从 app.rs 抽出的纯函数，不依赖 UI 状态，便于单独测试与复用。

use core_domain::DatabaseKind;

/// 对没有 LIMIT 的 SELECT 自动追加的行数（工具栏可关闭）。
pub(crate) const DEFAULT_QUERY_ROW_LIMIT: usize = 1000;

pub(crate) fn is_explain_query(sql: &str) -> bool {
    let trimmed = sql.trim().to_ascii_lowercase();
    trimmed.starts_with("explain") || trimmed.contains(".explain()")
}

pub(crate) fn transform_explain_for_postgres(sql: &str) -> String {
    let trimmed = sql.trim();
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("explain") && !lower.contains("format") {
        let after_explain = &trimmed[7..]; // skip "EXPLAIN"
        format!("EXPLAIN (FORMAT JSON){}", after_explain)
    } else {
        sql.to_string()
    }
}

/// 给没有 LIMIT 的只读查询追加默认 LIMIT。
/// 返回 None 表示不追加：非 SELECT/WITH 只读查询、已有顶层 LIMIT、带行锁（FOR UPDATE/SHARE）、
/// Mongo 非 find 链（aggregate 等不做改写）。
pub(crate) fn apply_default_row_limit(statement: &str, kind: DatabaseKind) -> Option<String> {
    let trimmed = statement.trim();
    if trimmed.is_empty() {
        return None;
    }
    let body = trimmed.trim_end_matches(';').trim_end();
    if body.is_empty() {
        return None;
    }
    let lower = body.to_ascii_lowercase();

    if kind == DatabaseKind::MongoDb {
        // 只处理 find 链式调用；已有 .limit( 时尊重用户设置
        if lower.contains(".find(") && !lower.contains(".limit(") && !lower.contains(".toarray(") {
            return Some(format!("{body}.limit({DEFAULT_QUERY_ROW_LIMIT})"));
        }
        return None;
    }

    // 只读查询：SELECT，或顶层不含 INSERT/UPDATE/DELETE/MERGE 的 WITH 查询
    let is_select_like = lower.starts_with("select")
        || (lower.starts_with("with")
            && !contains_top_level_keyword(body, "insert")
            && !contains_top_level_keyword(body, "update")
            && !contains_top_level_keyword(body, "delete")
            && !contains_top_level_keyword(body, "merge"));
    if !is_select_like {
        return None;
    }
    // 顶层已有 LIMIT，或带行锁（任意位置，规避尾随注释）时不追加
    if contains_top_level_keyword(body, "limit") {
        return None;
    }
    if [
        "for update",
        "for share",
        "for no key update",
        "for key share",
    ]
    .iter()
    .any(|lock| contains_top_level_keyword(body, lock))
        || ends_with_row_lock(&lower)
    {
        return None;
    }
    Some(format!("{body}\nLIMIT {DEFAULT_QUERY_ROW_LIMIT}"))
}

fn ends_with_row_lock(lower: &str) -> bool {
    let tail = lower.trim_end_matches(';').trim_end();
    if tail.ends_with("for update")
        || tail.ends_with("for share")
        || tail.ends_with("for no key update")
        || tail.ends_with("for key share")
    {
        return true;
    }
    // FOR UPDATE NOWAIT / SKIP LOCKED
    (tail.ends_with("nowait") || tail.ends_with("skip locked"))
        && (tail.contains("for update") || tail.contains("for share"))
}

/// 在跳过字符串/反引号/注释后查找关键字（大小写不敏感）。
/// `top_level_only` 为 true 时只在括号外查找。
fn contains_keyword(sql: &str, keyword: &str, top_level_only: bool) -> bool {
    let bytes = sql.as_bytes();
    let keyword = keyword.as_bytes();
    let mut i = 0usize;
    let mut depth = 0usize;
    let mut in_single = false;
    let mut in_double = false;
    let mut in_backtick = false;
    let mut in_line_comment = false;
    let mut in_block_comment = false;
    while i < bytes.len() {
        let b = bytes[i];
        let next = bytes.get(i + 1).copied().unwrap_or(0);
        if in_line_comment {
            if b == b'\n' {
                in_line_comment = false;
            }
            i += 1;
            continue;
        }
        if in_block_comment {
            if b == b'*' && next == b'/' {
                in_block_comment = false;
                i += 2;
            } else {
                i += 1;
            }
            continue;
        }
        if in_single {
            if b == b'\\' && next != 0 {
                i += 2;
                continue;
            }
            if b == b'\'' {
                if next == b'\'' {
                    i += 2;
                    continue;
                }
                in_single = false;
            }
            i += 1;
            continue;
        }
        if in_double {
            if b == b'\\' && next != 0 {
                i += 2;
                continue;
            }
            if b == b'"' {
                in_double = false;
            }
            i += 1;
            continue;
        }
        if in_backtick {
            if b == b'`' {
                in_backtick = false;
            }
            i += 1;
            continue;
        }
        match b {
            b'\'' => {
                in_single = true;
                i += 1;
                continue;
            }
            b'"' => {
                in_double = true;
                i += 1;
                continue;
            }
            b'`' => {
                in_backtick = true;
                i += 1;
                continue;
            }
            b'-' if next == b'-' => {
                in_line_comment = true;
                i += 2;
                continue;
            }
            b'#' => {
                in_line_comment = true;
                i += 1;
                continue;
            }
            b'/' if next == b'*' => {
                in_block_comment = true;
                i += 2;
                continue;
            }
            b'(' => {
                depth += 1;
                i += 1;
                continue;
            }
            b')' => {
                depth = depth.saturating_sub(1);
                i += 1;
                continue;
            }
            _ => {}
        }
        if (!top_level_only || depth == 0)
            && i + keyword.len() <= bytes.len()
            && bytes[i..i + keyword.len()].eq_ignore_ascii_case(keyword)
        {
            let before_ok = i == 0 || {
                let prev = bytes[i - 1];
                !(prev.is_ascii_alphanumeric() || prev == b'_')
            };
            let after = i + keyword.len();
            let after_ok = after >= bytes.len() || {
                let next = bytes[after];
                !(next.is_ascii_alphanumeric() || next == b'_')
            };
            if before_ok && after_ok {
                return true;
            }
        }
        i += 1;
    }
    false
}

/// 只在括号外（顶层）查找关键字。
fn contains_top_level_keyword(sql: &str, keyword: &str) -> bool {
    contains_keyword(sql, keyword, true)
}

/// 在任意深度查找关键字（含 CTE 括号内）。
fn contains_keyword_at_any_depth(sql: &str, keyword: &str) -> bool {
    contains_keyword(sql, keyword, false)
}

/// 「仅查询」模式判定：只放行只读查询语句。
pub(crate) fn is_query_statement(statement: &str, kind: DatabaseKind) -> bool {
    let body = statement.trim();
    if body.is_empty() {
        return true;
    }
    if kind == DatabaseKind::MongoDb {
        let lower = body.to_ascii_lowercase();
        return match mongo_query_operation(body).as_deref() {
            // aggregate 带 $out/$merge 时是写操作
            Some("aggregate") => !lower.contains("$out") && !lower.contains("$merge"),
            Some(op) => matches!(
                op,
                "find"
                    | "findone"
                    | "count"
                    | "countdocuments"
                    | "estimateddocumentcount"
                    | "distinct"
                    | "listindexes"
                    | "listcollections"
                    | "explain"
            ),
            None => false,
        };
    }

    let lower = body.to_ascii_lowercase();
    let first = lower
        .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .find(|token| !token.is_empty())
        .unwrap_or("");
    match first {
        // 带写操作的 WITH 查询（data-modifying CTE）不算查询。
        // 写关键字在括号内（CTE 体里），必须在任意深度查找。
        "with" => !["insert", "update", "delete", "merge"]
            .iter()
            .any(|keyword| contains_keyword_at_any_depth(body, keyword)),
        // EXPLAIN 只有带 ANALYZE 时才真正执行被解释的语句。
        "explain" => explain_is_read_only(body, kind),
        // set 只改会话变量（如 SET TIME ZONE），不改数据，放行
        // prepare/execute/deallocate 是动态 SQL 的会话级语句管理，同样放行
        "select" | "show" | "describe" | "desc" | "pragma" | "values" | "table"
        | "set" | "prepare" | "execute" | "deallocate" => true,
        _ => false,
    }
}

/// `EXPLAIN [ANALYZE] [VERBOSE] stmt`：只有 ANALYZE 会真正执行语句，
/// 此时被解释的语句本身也必须是只读查询。
fn explain_is_read_only(statement: &str, kind: DatabaseKind) -> bool {
    let lower = statement.to_ascii_lowercase();
    let Some(mut rest) = lower.get("explain".len()..) else {
        return false;
    };
    rest = rest.trim_start();
    let mut analyze = false;
    // 跳过 EXPLAIN (ANALYZE, BUFFERS, ...) 选项组
    if let Some(options) = rest.strip_prefix('(')
        && let Some(close) = options.find(')')
    {
        analyze = options[..close].contains("analyze");
        rest = options[close + 1..].trim_start();
    }
    // 跳过裸关键字 analyze / analyse / verbose
    loop {
        let next = rest.split(char::is_whitespace).next().unwrap_or("");
        match next {
            "analyze" | "analyse" => {
                analyze = true;
                rest = rest[next.len()..].trim_start();
            }
            "verbose" => {
                rest = rest[next.len()..].trim_start();
            }
            _ => break,
        }
    }
    if !analyze {
        return true;
    }
    is_query_statement(rest, kind)
}

/// 提取 Mongo shell 语句的第一个方法名（如 db.users.find({}) → find）。
fn mongo_query_operation(statement: &str) -> Option<String> {
    let bytes = statement.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'.' {
            let start = i + 1;
            let mut end = start;
            while end < bytes.len() && (bytes[end].is_ascii_alphanumeric() || bytes[end] == b'_') {
                end += 1;
            }
            if end > start && bytes.get(end) == Some(&b'(') {
                let name = statement[start..end].to_ascii_lowercase();
                if name != "getcollection" {
                    return Some(name);
                }
            }
            i = end.max(i + 1);
        } else {
            i += 1;
        }
    }
    None
}

pub(crate) fn split_sql_statements(sql: &str) -> Vec<String> {
    // 旧签名保持 MySQL 语义（供单测与不关心方言的调用方使用）
    split_sql_statements_for(sql, DatabaseKind::MySql)
}

/// 按数据库方言切分语句：
/// - MySQL：`#` 是注释，`--` 后必须跟空白才是注释；
/// - PostgreSQL/SQLite：`--` 一律是注释（`--x` 也合法），`#` 是运算符；
/// - PostgreSQL 额外支持 `$$ ... $$` 美元引号。
pub(crate) fn split_sql_statements_for(sql: &str, database_kind: DatabaseKind) -> Vec<String> {
    let mut statements = Vec::new();
    let mut current = String::new();
    let mut in_single_quote = false;
    let mut in_double_quote = false;
    let mut in_backtick = false;
    let mut in_line_comment = false;
    let mut in_block_comment = false;
    let mut delimiter: String = ";".to_string();
    let chars: Vec<char> = sql.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let ch = chars[i];
        let next = if i + 1 < chars.len() {
            chars[i + 1]
        } else {
            '\0'
        };

        // 处理注释和引号
        if !in_single_quote
            && !in_double_quote
            && !in_backtick
            && !in_line_comment
            && !in_block_comment
        {
            if ch == '-'
                && next == '-'
                && (!matches!(database_kind, DatabaseKind::MySql)
                    || i + 2 >= chars.len()
                    || chars[i + 2] == ' '
                    || chars[i + 2] == '\t'
                    || chars[i + 2] == '\n')
            {
                // 注释是语句文本的一部分：保留原文，保证"执行的 SQL == 编辑器里的 SQL"，
                // 也避免把 MySQL 优化器 hint（/*+ ... */）静默删掉。
                current.push('-');
                current.push('-');
                in_line_comment = true;
                i += 2;
                continue;
            }
            // 当 current 正在解析 DELIMITER 命令时，不将 // 视为行注释
            // （DELIMITER // 中的 // 是分隔符值，不是注释）
            // 同时，当 // 本身就是当前分隔符时，也不视为注释
            if ch == '/' && next == '/' && delimiter != "//" && !is_delimiter_prefix(&current) {
                current.push('/');
                current.push('/');
                in_line_comment = true;
                i += 2;
                continue;
            }
            if ch == '#' && matches!(database_kind, DatabaseKind::MySql) {
                current.push('#');
                in_line_comment = true;
                i += 1;
                continue;
            }
            if ch == '/' && next == '*' {
                current.push('/');
                current.push('*');
                in_block_comment = true;
                i += 2;
                continue;
            }
        }

        if in_line_comment {
            current.push(ch);
            if ch == '\n' {
                in_line_comment = false;
                // 注释结束的换行同样可能是 DELIMITER 命令的边界
                apply_delimiter_cmd(&mut current, &mut delimiter);
            }
            i += 1;
            continue;
        }

        if in_block_comment {
            current.push(ch);
            if ch == '*' && next == '/' {
                current.push(next);
                in_block_comment = false;
                i += 2;
            } else {
                i += 1;
            }
            continue;
        }

        if in_single_quote {
            if ch == '\\' {
                current.push(ch);
                current.push(next);
                i += 2;
            } else if ch == '\'' {
                in_single_quote = false;
                current.push(ch);
                i += 1;
            } else {
                current.push(ch);
                i += 1;
            }
            continue;
        }

        if in_double_quote {
            if ch == '\\' {
                current.push(ch);
                current.push(next);
                i += 2;
            } else if ch == '"' {
                in_double_quote = false;
                current.push(ch);
                i += 1;
            } else {
                current.push(ch);
                i += 1;
            }
            continue;
        }

        if in_backtick {
            if ch == '`' {
                in_backtick = false;
                current.push(ch);
                i += 1;
            } else {
                current.push(ch);
                i += 1;
            }
            continue;
        }

        // PostgreSQL 美元引号：$$ ... $$ / $tag$ ... $tag$
        // 函数体里常有分号，必须整体跳过，否则会被切断。
        if ch == '$'
            && matches!(database_kind, DatabaseKind::Postgres)
            && let Some((_tag_len, body_end)) = dollar_quoted_span(&chars, i)
        {
            for item in &chars[i..body_end] {
                current.push(*item);
            }
            i = body_end;
            continue;
        }

        // 普通模式
        if ch == '\'' {
            in_single_quote = true;
            current.push(ch);
            i += 1;
        } else if ch == '"' {
            in_double_quote = true;
            current.push(ch);
            i += 1;
        } else if ch == '`' {
            in_backtick = true;
            current.push(ch);
            i += 1;
        } else if ch == '\n' {
            // 换行时检测 DELIMITER 命令（DELIMITER 命令以换行结束，不是以分号结束）
            if !apply_delimiter_cmd(&mut current, &mut delimiter) {
                current.push(ch);
            }
            i += 1;
        } else if ch == delimiter.chars().next().unwrap()
            && (delimiter.len() == 1
                || (i + delimiter.len() <= chars.len()
                    && chars[i..i + delimiter.len()].iter().collect::<String>() == delimiter))
        {
            let stmt = current.trim().to_string();
            // 当 current 正在构建 DELIMITER 命令时（如 "\nDELIMITER "），
            // 当前分隔符字符（如 ;）是命令值的一部分，不应触发语句拆分
            if is_delimiter_prefix(&current) {
                current.push(ch);
                i += 1;
                continue;
            }
            // DELIMITER 命令也可能在分隔符触发时被检测到
            // （如 DELIMITER // SELECT 1; 中，; 是原始分隔符，但 current 以 DELIMITER 开头）
            if let Some((new_d, rest)) = parse_delimiter_cmd_with_rest(&stmt) {
                delimiter = new_d;
                current.clear();
                if !rest.is_empty() {
                    statements.push(rest);
                }
                i += delimiter.len();
                continue;
            }
            // 处理 DELIMITER 出现在行尾的情况（如 END DELIMITER ;）
            // extract_delimiter_cmd 通常在 \n 时调用，但当 DELIMITER 与前文同行或无前导换行时需要在此检测
            let delim_in_current = if let Some(last_nl) = current.rfind('\n') {
                extract_delimiter_cmd(&current[last_nl + 1..])
                    .map(|(cmd_end, new_d)| (Some(last_nl), cmd_end, new_d))
            } else {
                extract_delimiter_cmd(&current).map(|(cmd_end, new_d)| (None, cmd_end, new_d))
            };
            if let Some((last_nl_opt, cmd_end, new_d)) = delim_in_current {
                let before = match last_nl_opt {
                    Some(nl) => current[..nl].trim().to_string(),
                    None => String::new(),
                };
                let after_start = match last_nl_opt {
                    Some(nl) => nl + 1 + cmd_end,
                    None => cmd_end,
                };
                let rest = current[after_start..].trim().to_string();
                delimiter = new_d;
                current.clear();
                if !before.is_empty() {
                    statements.push(before);
                }
                if !rest.is_empty() {
                    statements.push(rest);
                }
                i += delimiter.len();
                continue;
            }
            if !stmt.is_empty() {
                statements.push(stmt);
            }
            current.clear();
            i += delimiter.len();
        } else {
            current.push(ch);
            i += 1;
        }
    }
    // 处理末尾剩余内容（可能以 DELIMITER 命令结尾但无换行）
    if let Some((cmd_end, new_d)) = extract_delimiter_cmd(&current) {
        let rest = current[cmd_end..].trim().to_string();
        if !rest.is_empty() {
            statements.push(rest);
        }
        let _ = new_d; // DELIMITER 生效但已到末尾
    } else {
        let stmt = current.trim().to_string();
        if !stmt.is_empty() {
            statements.push(stmt);
        }
    }
    statements
}

/// 检测并应用 DELIMITER 命令；命中时把命令之后的内容保留在 current 中。
pub(crate) fn dollar_quoted_span_pub(chars: &[char], i: usize) -> Option<(usize, usize)> {
    dollar_quoted_span(chars, i)
}

/// 若 `i` 处是美元引号 `$tag$`，返回整段（含定界符）的结束位置。
/// 找不到配对的结束定界符时返回 None，按普通字符处理。
fn dollar_quoted_span(chars: &[char], i: usize) -> Option<(usize, usize)> {
    if chars.get(i) != Some(&'$') {
        return None;
    }
    let mut j = i + 1;
    while j < chars.len() && (chars[j].is_alphanumeric() || chars[j] == '_') {
        j += 1;
    }
    if chars.get(j) != Some(&'$') {
        return None;
    }
    let tag: String = chars[i..=j].iter().collect(); // 形如 $$ 或 $tag$
    let mut k = j + 1;
    let tag_chars: Vec<char> = tag.chars().collect();
    while k + tag_chars.len() <= chars.len() {
        if chars[k..k + tag_chars.len()] == tag_chars[..] {
            return Some((tag.len(), k + tag_chars.len()));
        }
        k += 1;
    }
    None
}

fn apply_delimiter_cmd(current: &mut String, delimiter: &mut String) -> bool {
    let Some((cmd_end, new_delimiter)) = extract_delimiter_cmd(current) else {
        return false;
    };
    *delimiter = new_delimiter;
    let rest = current[cmd_end..].trim().to_string();
    current.clear();
    if !rest.is_empty() {
        current.push_str(&rest);
    }
    true
}

/// 跳过前导空白与注释，返回剩余切片（用于识别 DELIMITER 命令）。
fn skip_leading_trivia(text: &str) -> &str {
    let mut rest = text;
    loop {
        rest = rest.trim_start();
        if rest.starts_with("--") || rest.starts_with('#') {
            match rest.find('\n') {
                Some(pos) => rest = &rest[pos + 1..],
                None => return "",
            }
        } else if rest.starts_with("//") {
            match rest.find('\n') {
                Some(pos) => rest = &rest[pos + 1..],
                None => return "",
            }
        } else if rest.starts_with("/*") {
            match rest.find("*/") {
                Some(pos) => rest = &rest[pos + 2..],
                None => return "",
            }
        } else {
            return rest;
        }
    }
}

fn extract_delimiter_cmd(text: &str) -> Option<(usize, String)> {
    // 命令前可能有换行/空白（如 END// 之后的 "\nDELIMITER ;"），也可能有注释
    // （注释现在保留在语句文本里），返回的位置始终相对传入的完整文本。
    let trimmed = skip_leading_trivia(text);
    let leading = text.len() - trimmed.len();
    let bytes = trimmed.as_bytes();
    let upper = trimmed.to_uppercase();
    if !upper.starts_with("DELIMITER") || bytes.len() == 9 {
        return None;
    }
    match bytes[9] {
        b' ' | b'\t' => {}
        _ => return None,
    }
    // 跳过空白，找到分隔符起始
    let mut start = 10;
    while start < bytes.len() && (bytes[start] == b' ' || bytes[start] == b'\t') {
        start += 1;
    }
    if start >= bytes.len() {
        return None;
    }
    // 分隔符到行尾（不含 \r\n）
    let mut end = start;
    while end < bytes.len() && bytes[end] != b'\n' && bytes[end] != b'\r' {
        end += 1;
    }
    if end <= start {
        return None;
    }
    Some((leading + end, trimmed[start..end].to_string()))
}

/// 判断当前已累积文本是否为 DELIMITER 命令的前缀（用于避免将 // 误判为行注释）。
fn is_delimiter_prefix(text: &str) -> bool {
    let trimmed = text.trim_start();
    let upper = trimmed.to_uppercase();
    upper == "DELIMITER" || upper.starts_with("DELIMITER ")
}

/// 检测 DELIMITER 命令，只取第一个非空白词作为新分隔符，其余作为剩余 SQL。
fn parse_delimiter_cmd_with_rest(stmt: &str) -> Option<(String, String)> {
    let upper = stmt.to_uppercase();
    if !upper.starts_with("DELIMITER") {
        return None;
    }
    if stmt.len() == 9 {
        return None;
    }
    match stmt.as_bytes()[9] {
        b' ' | b'\t' => {}
        _ => return None,
    }
    let rest = stmt[9..].trim_start();
    if rest.is_empty() {
        return None;
    }
    // 取第一个非空白词作为新分隔符
    let delim_end = rest.find(|c: char| c.is_whitespace()).unwrap_or(rest.len());
    let new_d = rest[..delim_end].to_string();
    let remaining = rest[delim_end..].trim().to_string();
    Some((new_d, remaining))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_on_semicolon() {
        assert_eq!(
            split_sql_statements("SELECT 1; SELECT 2;"),
            vec!["SELECT 1", "SELECT 2"]
        );
        assert_eq!(
            split_sql_statements("UPDATE t SET a = 1"),
            vec!["UPDATE t SET a = 1"]
        );
    }

    #[test]
    fn keeps_semicolon_inside_strings_and_comments() {
        assert_eq!(
            split_sql_statements("INSERT INTO t VALUES ('a;b');"),
            vec!["INSERT INTO t VALUES ('a;b')"]
        );
        // 注释是语句文本的一部分：保留原文，只用于判界
        assert_eq!(
            split_sql_statements("SELECT 1 -- 注释 ; 不算\n;"),
            vec!["SELECT 1 -- 注释 ; 不算"]
        );
    }

    #[test]
    fn preserves_optimizer_hint_and_leading_comments() {
        let statements = split_sql_statements(
            "-- 前置说明\nSELECT /*+ INDEX(t idx_a) */ a FROM t;",
        );
        assert_eq!(statements.len(), 1);
        assert!(statements[0].contains("/*+ INDEX(t idx_a) */"), "{statements:?}");
        assert!(statements[0].starts_with("-- 前置说明"), "{statements:?}");
    }

    #[test]
    fn preserves_doubled_quotes_in_strings() {
        assert_eq!(
            split_sql_statements("SELECT 'It''s; fine' FROM t;"),
            vec!["SELECT 'It''s; fine' FROM t"]
        );
    }

    #[test]
    fn delimiter_after_comment_is_detected() {
        let sql = "-- 建表脚本\nDELIMITER //\nCREATE PROCEDURE p() BEGIN SELECT 1; END//\nDELIMITER ;\nSELECT 2;";
        let statements = split_sql_statements(sql);
        assert_eq!(statements.len(), 2, "{statements:?}");
        assert!(statements[0].contains("SELECT 1; END"), "{statements:?}");
        assert_eq!(statements[1], "SELECT 2");
    }

    #[test]
    fn keeps_semicolons_inside_postgres_dollar_quotes() {
        let sql = "CREATE FUNCTION f() RETURNS int AS $$ SELECT 1; $$ LANGUAGE sql; SELECT 2;";
        let statements = split_sql_statements_for(sql, DatabaseKind::Postgres);
        assert_eq!(statements.len(), 2, "{statements:?}");
        assert!(statements[0].contains("SELECT 1;"), "{statements:?}");
        assert_eq!(statements[1], "SELECT 2");

        let tagged = "DO $body$ BEGIN PERFORM 1; END $body$; SELECT 3;";
        let statements = split_sql_statements_for(tagged, DatabaseKind::Postgres);
        assert_eq!(statements.len(), 2, "{statements:?}");
        assert_eq!(statements[1], "SELECT 3");
    }

    #[test]
    fn comment_syntax_follows_dialect() {
        // PostgreSQL：--x 也是注释，# 是运算符
        let pg = split_sql_statements_for("SELECT 1--x; ignore\n; SELECT 2;", DatabaseKind::Postgres);
        assert_eq!(pg.len(), 2, "{pg:?}");
        assert!(pg[0].contains("--x; ignore"), "{pg:?}");
        let pg = split_sql_statements_for("SELECT 1 # 2;", DatabaseKind::Postgres);
        assert_eq!(pg, vec!["SELECT 1 # 2"]);

        // MySQL：-- 后必须跟空白才是注释，# 是注释
        let my = split_sql_statements_for("SELECT 1--x; ignore\n; SELECT 2;", DatabaseKind::MySql);
        assert_eq!(my.len(), 3, "{my:?}");
        let my = split_sql_statements_for("SELECT 1 # 2;", DatabaseKind::MySql);
        // 注释文本保留，因此整段作为一条语句（# 之后直到行尾都是注释）
        assert_eq!(my, vec!["SELECT 1 # 2;"]);
    }

    #[test]
    fn supports_delimiter_command() {
        let sql =
            "DELIMITER //\nCREATE PROCEDURE p() BEGIN SELECT 1; END//\nDELIMITER ;\nSELECT 2;";
        let statements = split_sql_statements(sql);
        assert_eq!(statements.len(), 2, "{statements:?}");
        assert!(statements[0].contains("CREATE PROCEDURE p()"));
        assert!(statements[0].contains("SELECT 1; END"));
        assert_eq!(statements[1], "SELECT 2");
    }

    #[test]
    fn explain_transform_wraps_json_format_once() {
        assert_eq!(
            transform_explain_for_postgres("EXPLAIN SELECT 1"),
            "EXPLAIN (FORMAT JSON) SELECT 1"
        );
        assert_eq!(
            transform_explain_for_postgres("EXPLAIN (FORMAT JSON) SELECT 1"),
            "EXPLAIN (FORMAT JSON) SELECT 1"
        );
        assert!(!is_explain_query("SELECT 1"));
        assert!(is_explain_query("EXPLAIN SELECT 1"));
    }

    #[test]
    fn query_only_blocks_analyze_and_data_modifying_cte() {
        use core_domain::DatabaseKind;
        assert!(
            !is_query_statement("EXPLAIN ANALYZE DELETE FROM t", DatabaseKind::Postgres),
            "EXPLAIN ANALYZE 会真正执行写语句"
        );
        assert!(!is_query_statement(
            "EXPLAIN (ANALYZE, BUFFERS) UPDATE t SET a = 1",
            DatabaseKind::Postgres
        ));
        assert!(is_query_statement("EXPLAIN ANALYZE SELECT 1", DatabaseKind::Postgres));
        assert!(
            is_query_statement("EXPLAIN DELETE FROM t", DatabaseKind::Postgres),
            "不带 ANALYZE 的 EXPLAIN 不会执行语句"
        );
        assert!(!is_query_statement(
            "WITH d AS (DELETE FROM t RETURNING *) SELECT * FROM d",
            DatabaseKind::Postgres
        ));
        assert!(is_query_statement(
            "WITH x AS (SELECT 1) SELECT * FROM x",
            DatabaseKind::Postgres
        ));
    }
}
