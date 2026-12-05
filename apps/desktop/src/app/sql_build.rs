//! SQL/Mongo 语句构建：表预览、筛选、INSERT/UPDATE、字面量与标识符转义。

use super::*;
use i18n::tr;

pub(super) fn build_mongo_preview_cmd(
    collection: &str,
    filter: &TableFilterState,
    sort: &TableSortState,
    limit: Option<u32>,
    offset: Option<usize>,
    definition: Option<&TableDefinition>,
    cursor_id: Option<&str>,
) -> String {
    let filter_doc = build_mongo_filter_doc(filter, definition);
    let effective_filter = match cursor_id {
        Some(oid) if filter_doc == "{}" => format!("{{_id: {{$gt: ObjectId(\"{}\")}}}}", oid),
        Some(oid) => format!("{{$and: [{}, {{_id: {{$gt: ObjectId(\"{}\")}}}}]}}", filter_doc, oid),
        None => filter_doc,
    };
    let mut cmd = format!("db.{collection}.find({effective_filter})");
    let sort_parts: Vec<String> = sort
        .clauses
        .iter()
        .filter(|c| c.enabled)
        .filter_map(|c| {
            c.column.as_ref().filter(|col| !col.trim().is_empty()).map(|col| {
                let dir = if c.descending { -1 } else { 1 };
                format!("\"{}\": {}", col.trim(), dir)
            })
        })
        .collect();
    if !sort_parts.is_empty() {
        cmd.push_str(&format!(".sort({{{}}})", sort_parts.join(", ")));
    }
    if let Some(limit) = limit {
        cmd.push_str(&format!(".limit({limit})"));
    }
    // 游标分页模式下不使用 skip
    if cursor_id.is_none() {
        if let Some(offset) = offset {
            cmd.push_str(&format!(".skip({offset})"));
        }
    }
    cmd
}

pub(super) fn build_mongo_filter_doc(filter: &TableFilterState, definition: Option<&TableDefinition>) -> String {
    use std::fmt::Write;

    let active: Vec<_> = filter
        .clauses
        .iter()
        .filter(|c| {
            if !c.enabled {
                return false;
            }
            if c.operator == TableFilterOperator::Custom {
                return !c.value.trim().is_empty();
            }
            c.column.as_deref().is_some_and(|col| !col.trim().is_empty())
        })
        .collect();

    if active.is_empty() {
        return "{}".to_string();
    }

    let mut parts: Vec<String> = Vec::new();
    for clause in &active {
        if let Some(expr) = mongo_clause_expr(clause, definition) {
            parts.push(expr);
        }
    }

    if parts.is_empty() {
        return "{}".to_string();
    }

    let has_or = active.iter().any(|c| c.joiner == TableFilterJoiner::Or);
    if has_or {
        let mut doc = String::from("{\"$or\": [");
        for (i, p) in parts.iter().enumerate() {
            if i > 0 {
                doc.push_str(", ");
            }
            let _ = write!(doc, "{p}");
        }
        doc.push_str("]}");
        doc
    } else if parts.len() == 1 {
        parts.pop().unwrap()
    } else {
        let mut doc = String::from("{\"$and\": [");
        for (i, p) in parts.iter().enumerate() {
            if i > 0 {
                doc.push_str(", ");
            }
            let _ = write!(doc, "{p}");
        }
        doc.push_str("]}");
        doc
    }
}

pub(super) fn mongo_clause_expr(clause: &TableFilterClause, definition: Option<&TableDefinition>) -> Option<String> {
    if clause.operator == TableFilterOperator::Custom {
        let raw = clause.value.trim();
        return if raw.is_empty() { None } else { Some(raw.to_string()) };
    }

    let col = clause.column.as_deref()?.trim();
    if col.is_empty() {
        return None;
    }
    let primary = clause.value.trim();
    let secondary = clause.second_value.trim();
    let col_type = definition
        .and_then(|def| def.columns.iter().find(|c| c.name == col).map(|c| c.data_type.as_str()));
    let v = |s: &str| mongo_value_literal(s, col_type);
    let esc = |s: &str| s.replace('\\', "\\\\").replace('"', "\\\"");

    match clause.operator {
        TableFilterOperator::Eq if !primary.is_empty() => {
            Some(format!("{{\"{col}\": {}}}", v(primary)))
        }
        TableFilterOperator::NotEq if !primary.is_empty() => {
            Some(format!("{{\"{col}\": {{\"$ne\": {}}}}}", v(primary)))
        }
        TableFilterOperator::Lt if !primary.is_empty() => {
            Some(format!("{{\"{col}\": {{\"$lt\": {}}}}}", v(primary)))
        }
        TableFilterOperator::LtEq if !primary.is_empty() => {
            Some(format!("{{\"{col}\": {{\"$lte\": {}}}}}", v(primary)))
        }
        TableFilterOperator::Gt if !primary.is_empty() => {
            Some(format!("{{\"{col}\": {{\"$gt\": {}}}}}", v(primary)))
        }
        TableFilterOperator::GtEq if !primary.is_empty() => {
            Some(format!("{{\"{col}\": {{\"$gte\": {}}}}}", v(primary)))
        }
        TableFilterOperator::Contains if !primary.is_empty() => {
            Some(format!("{{\"{col}\": {{\"$regex\": \"{v}\", \"$options\": \"i\"}}}}", v = esc(primary)))
        }
        TableFilterOperator::NotContains if !primary.is_empty() => {
            Some(format!("{{\"{col}\": {{\"$not\": {{\"$regex\": \"{v}\", \"$options\": \"i\"}}}}}}", v = esc(primary)))
        }
        TableFilterOperator::BeginsWith if !primary.is_empty() => {
            Some(format!("{{\"{col}\": {{\"$regex\": \"^{v}\", \"$options\": \"i\"}}}}", v = esc(primary)))
        }
        TableFilterOperator::NotBeginsWith if !primary.is_empty() => {
            Some(format!("{{\"{col}\": {{\"$not\": {{\"$regex\": \"^{v}\", \"$options\": \"i\"}}}}}}", v = esc(primary)))
        }
        TableFilterOperator::EndsWith if !primary.is_empty() => {
            Some(format!("{{\"{col}\": {{\"$regex\": \"{v}$\", \"$options\": \"i\"}}}}", v = esc(primary)))
        }
        TableFilterOperator::NotEndsWith if !primary.is_empty() => {
            Some(format!("{{\"{col}\": {{\"$not\": {{\"$regex\": \"{v}$\", \"$options\": \"i\"}}}}}}", v = esc(primary)))
        }
        TableFilterOperator::IsNull => Some(format!("{{\"{col}\": null}}")),
        TableFilterOperator::IsNotNull => Some(format!("{{\"{col}\": {{\"$ne\": null}}}}")),
        TableFilterOperator::IsEmpty => Some(format!("{{\"{col}\": \"\"}}")),
        TableFilterOperator::IsNotEmpty => Some(format!("{{\"{col}\": {{\"$ne\": \"\"}}}}")),
        TableFilterOperator::Between if !primary.is_empty() && !secondary.is_empty() => {
            Some(format!(
                "{{\"{col}\": {{\"$gte\": {}, \"$lte\": {}}}}}",
                v(primary),
                v(secondary),
            ))
        }
        TableFilterOperator::NotBetween if !primary.is_empty() && !secondary.is_empty() => {
            Some(format!(
                "{{\"{col}\": {{\"$not\": {{\"$gte\": {}, \"$lte\": {}}}}}}}",
                v(primary),
                v(secondary),
            ))
        }
        TableFilterOperator::InList if !primary.is_empty() => {
            let items: Vec<_> = primary
                .split(|c: char| c == ',' || c == '\n')
                .map(|s| v(s.trim()))
                .collect();
            Some(format!("{{\"{col}\": {{\"$in\": [{}]}}}}", items.join(", ")))
        }
        TableFilterOperator::NotInList if !primary.is_empty() => {
            let items: Vec<_> = primary
                .split(|c: char| c == ',' || c == '\n')
                .map(|s| v(s.trim()))
                .collect();
            Some(format!("{{\"{col}\": {{\"$nin\": [{}]}}}}", items.join(", ")))
        }
        _ => None,
    }
}

/// 将用户输入的筛选值转换为 MongoDB JSON 字面量
/// 日期 → ISODate("...")，Decimal128 → NumberDecimal("...")，数值 → 无引号数字，其他 → 带引号字符串
pub(super) fn mongo_value_literal(value: &str, column_type: Option<&str>) -> String {
    let escape = |s: &str| s.replace('\\', "\\\\").replace('"', "\\\"");
    // 字符串字段不做类型推断，原样返回带引号字符串
    if column_type == Some("String") {
        return format!("\"{}\"", escape(value));
    }
    if looks_like_datetime(value) {
        return format!("ISODate(\"{}\")", escape(value));
    }
    // ObjectId：column_type 为 ObjectId，或 24 位十六进制字符串（_id 常见）
    if column_type == Some("ObjectId") || value.len() == 24 && value.bytes().all(|b| b.is_ascii_hexdigit()) {
        return format!("ObjectId(\"{}\")", escape(value));
    }
    // Decimal128 字段需要 NumberDecimal() 包裹才能正确匹配
    if column_type == Some("Decimal128") {
        return format!("NumberDecimal(\"{}\")", escape(value));
    }
    if let Ok(n) = value.parse::<i64>() {
        return n.to_string();
    }
    if let Ok(n) = value.parse::<f64>() {
        return n.to_string();
    }
    format!("\"{}\"", escape(value))
}

pub(super) fn build_table_preview_sql(
    database_kind: DatabaseKind,
    table: &TableRef,
    filter: &TableFilterState,
    sort: &TableSortState,
    limit: Option<u32>,
    offset: Option<usize>,
    definition: Option<&TableDefinition>,
    cursor_id: Option<&str>,
) -> String {
    if database_kind == DatabaseKind::MongoDb {
        return build_mongo_preview_cmd(&table.table, filter, sort, limit, offset, definition, cursor_id);
    }
    let mut sql = format!("SELECT *\nFROM {}", qualified_table_name(database_kind, table));

    if let Some(filter_clause) = build_table_filter_clause(database_kind, filter) {
        sql.push_str("\nWHERE ");
        sql.push_str(&filter_clause);
    }

    let order_parts: Vec<String> = sort
        .clauses
        .iter()
        .filter(|c| c.enabled)
        .filter_map(|c| {
            c.column.as_ref().map(|col| {
                format!(
                    "{} {}",
                    quote_identifier(database_kind, col),
                    if c.descending { "DESC" } else { "ASC" }
                )
            })
        })
        .collect();
    if !order_parts.is_empty() {
        sql.push_str("\nORDER BY ");
        sql.push_str(&order_parts.join(", "));
    }

    if let Some(limit) = limit {
        sql.push_str(&format!("\nLIMIT {limit}"));
    }
    if let Some(offset) = offset {
        sql.push_str(&format!("\nOFFSET {offset}"));
    }
    sql
}

pub(super) fn build_table_preview_display_sql(
    database_kind: DatabaseKind,
    table: &TableRef,
    filter: &TableFilterState,
    sort: &TableSortState,
    limit: Option<u32>,
    offset: Option<usize>,
    definition: Option<&TableDefinition>,
    cursor_id: Option<&str>,
) -> String {
    if database_kind == DatabaseKind::MongoDb {
        return build_mongo_preview_cmd(&table.table, filter, sort, limit, offset, definition, cursor_id);
    }
    let mut parts = vec![format!(
        "SELECT * FROM {}",
        qualified_table_name_display(database_kind, table)
    )];

    if let Some(filter_clause) = build_table_filter_display_clause(database_kind, filter) {
        parts.push(format!("WHERE {filter_clause}"));
    }

    let order_parts: Vec<String> = sort
        .clauses
        .iter()
        .filter(|c| c.enabled)
        .filter_map(|c| {
            c.column.as_ref().map(|col| {
                format!(
                    "{} {}",
                    col,
                    if c.descending { "DESC" } else { "ASC" }
                )
            })
        })
        .collect();
    if !order_parts.is_empty() {
        parts.push(format!("ORDER BY {}", order_parts.join(", ")));
    }

    if let Some(limit) = limit {
        parts.push(format!("LIMIT {limit}"));
    }
    if let Some(offset) = offset {
        parts.push(format!("OFFSET {offset}"));
    }

    parts.join(" ")
}

pub(super) fn build_table_filter_clause(
    database_kind: DatabaseKind,
    filter: &TableFilterState,
) -> Option<String> {
    let clauses = filter
        .clauses
        .iter()
        .filter(|c| c.enabled)
        .filter_map(|clause| {
            build_single_table_filter_clause(database_kind, clause).map(|sql| (clause.joiner, sql))
        })
        .collect::<Vec<_>>();
    if clauses.is_empty() {
        return None;
    }

    let mut result = vec![format!("({})", clauses[0].1)];
    for (joiner, sql) in clauses.into_iter().skip(1) {
        result.push(format!("{} ({sql})", joiner.label()));
    }
    Some(result.join(" "))
}

pub(super) fn build_table_filter_display_clause(
    database_kind: DatabaseKind,
    filter: &TableFilterState,
) -> Option<String> {
    let clauses = filter
        .clauses
        .iter()
        .filter(|c| c.enabled)
        .filter_map(|clause| {
            build_single_table_filter_display_clause(database_kind, clause).map(|sql| (clause.joiner, sql))
        })
        .collect::<Vec<_>>();
    if clauses.is_empty() {
        return None;
    }

    let mut result = vec![clauses[0].1.clone()];
    for (joiner, sql) in clauses.into_iter().skip(1) {
        result.push(format!("{} {sql}", joiner.label()));
    }
    Some(result.join(" "))
}

pub(super) fn table_filter_clause_summary(filter: &TableFilterClause) -> Option<String> {
    if filter.operator == TableFilterOperator::Custom {
        let value = filter.value.trim();
        return (!value.is_empty()).then(|| tr!("自定义: {}", value));
    }

    let column = filter.column.as_deref()?.trim();
    if column.is_empty() {
        return None;
    }

    if filter.operator.uses_secondary_value() {
        let left = filter.value.trim();
        let right = filter.second_value.trim();
        if left.is_empty() || right.is_empty() {
            return None;
        }
        return Some(format!("{column} {} {} ~ {}", filter.operator.label(), left, right));
    }

    if filter.operator.uses_primary_value() {
        let value = filter.value.trim();
        if value.is_empty() {
            return None;
        }
        return Some(format!("{column} {} {value}", filter.operator.label()));
    }

    Some(format!("{column} {}", filter.operator.label()))
}

pub(super) fn build_single_table_filter_clause(
    database_kind: DatabaseKind,
    filter: &TableFilterClause,
) -> Option<String> {
    if filter.operator == TableFilterOperator::Custom {
        let raw = filter.value.trim();
        return (!raw.is_empty()).then(|| raw.to_string());
    }

    let column = quote_identifier(database_kind, filter.column.as_deref()?.trim());
    let text_column = cast_column_to_text(database_kind, &column);
    let primary = filter.value.trim();
    let secondary = filter.second_value.trim();

    match filter.operator {
        TableFilterOperator::Eq => (!primary.is_empty())
            .then(|| format!("{column} = {}", sql_string_literal(primary, database_kind))),
        TableFilterOperator::NotEq => (!primary.is_empty())
            .then(|| format!("{column} <> {}", sql_string_literal(primary, database_kind))),
        TableFilterOperator::Lt => (!primary.is_empty())
            .then(|| format!("{column} < {}", sql_string_literal(primary, database_kind))),
        TableFilterOperator::LtEq => (!primary.is_empty())
            .then(|| format!("{column} <= {}", sql_string_literal(primary, database_kind))),
        TableFilterOperator::Gt => (!primary.is_empty())
            .then(|| format!("{column} > {}", sql_string_literal(primary, database_kind))),
        TableFilterOperator::GtEq => (!primary.is_empty())
            .then(|| format!("{column} >= {}", sql_string_literal(primary, database_kind))),
        TableFilterOperator::Contains => build_like_clause(database_kind, &text_column, primary, "%", "%", false),
        TableFilterOperator::NotContains => {
            build_like_clause(database_kind, &text_column, primary, "%", "%", true)
        }
        TableFilterOperator::BeginsWith => build_like_clause(database_kind, &text_column, primary, "", "%", false),
        TableFilterOperator::NotBeginsWith => {
            build_like_clause(database_kind, &text_column, primary, "", "%", true)
        }
        TableFilterOperator::EndsWith => build_like_clause(database_kind, &text_column, primary, "%", "", false),
        TableFilterOperator::NotEndsWith => {
            build_like_clause(database_kind, &text_column, primary, "%", "", true)
        }
        TableFilterOperator::IsNull => Some(format!("{column} IS NULL")),
        TableFilterOperator::IsNotNull => Some(format!("{column} IS NOT NULL")),
        TableFilterOperator::IsEmpty => Some(format!("COALESCE({text_column}, '') = ''")),
        TableFilterOperator::IsNotEmpty => Some(format!("COALESCE({text_column}, '') <> ''")),
        TableFilterOperator::Between => {
            (!primary.is_empty() && !secondary.is_empty()).then(|| {
                format!(
                    "{column} BETWEEN {} AND {}",
                    sql_string_literal(primary, database_kind),
                    sql_string_literal(secondary, database_kind)
                )
            })
        }
        TableFilterOperator::NotBetween => {
            (!primary.is_empty() && !secondary.is_empty()).then(|| {
                format!(
                    "{column} NOT BETWEEN {} AND {}",
                    sql_string_literal(primary, database_kind),
                    sql_string_literal(secondary, database_kind)
                )
            })
        }
        TableFilterOperator::InList => build_list_clause(database_kind, &column, primary, false),
        TableFilterOperator::NotInList => build_list_clause(database_kind, &column, primary, true),
        TableFilterOperator::Custom => None,
    }
}

pub(super) fn build_single_table_filter_display_clause(
    database_kind: DatabaseKind,
    filter: &TableFilterClause,
) -> Option<String> {
    if filter.operator == TableFilterOperator::Custom {
        let raw = filter.value.trim();
        return (!raw.is_empty()).then(|| raw.to_string());
    }

    let column = filter.column.as_deref()?.trim();
    if column.is_empty() {
        return None;
    }

    let primary = filter.value.trim();
    let secondary = filter.second_value.trim();

    match filter.operator {
        TableFilterOperator::Eq => (!primary.is_empty())
            .then(|| format!("{column} = {}", sql_string_literal(primary, database_kind))),
        TableFilterOperator::NotEq => (!primary.is_empty())
            .then(|| format!("{column} <> {}", sql_string_literal(primary, database_kind))),
        TableFilterOperator::Lt => (!primary.is_empty())
            .then(|| format!("{column} < {}", sql_string_literal(primary, database_kind))),
        TableFilterOperator::LtEq => (!primary.is_empty())
            .then(|| format!("{column} <= {}", sql_string_literal(primary, database_kind))),
        TableFilterOperator::Gt => (!primary.is_empty())
            .then(|| format!("{column} > {}", sql_string_literal(primary, database_kind))),
        TableFilterOperator::GtEq => (!primary.is_empty())
            .then(|| format!("{column} >= {}", sql_string_literal(primary, database_kind))),
        TableFilterOperator::Contains => {
            build_simple_like_display_clause(database_kind, column, primary, "%", "%", false)
        }
        TableFilterOperator::NotContains => {
            build_simple_like_display_clause(database_kind, column, primary, "%", "%", true)
        }
        TableFilterOperator::BeginsWith => {
            build_simple_like_display_clause(database_kind, column, primary, "", "%", false)
        }
        TableFilterOperator::NotBeginsWith => {
            build_simple_like_display_clause(database_kind, column, primary, "", "%", true)
        }
        TableFilterOperator::EndsWith => {
            build_simple_like_display_clause(database_kind, column, primary, "%", "", false)
        }
        TableFilterOperator::NotEndsWith => {
            build_simple_like_display_clause(database_kind, column, primary, "%", "", true)
        }
        TableFilterOperator::IsNull => Some(format!("{column} IS NULL")),
        TableFilterOperator::IsNotNull => Some(format!("{column} IS NOT NULL")),
        TableFilterOperator::IsEmpty => Some(format!("{column} = ''")),
        TableFilterOperator::IsNotEmpty => Some(format!("{column} <> ''")),
        TableFilterOperator::Between => (!primary.is_empty() && !secondary.is_empty()).then(|| {
            format!(
                "{column} BETWEEN {} AND {}",
                sql_string_literal(primary, database_kind),
                sql_string_literal(secondary, database_kind)
            )
        }),
        TableFilterOperator::NotBetween => {
            (!primary.is_empty() && !secondary.is_empty()).then(|| {
                format!(
                    "{column} NOT BETWEEN {} AND {}",
                    sql_string_literal(primary, database_kind),
                    sql_string_literal(secondary, database_kind)
                )
            })
        }
        TableFilterOperator::InList => build_list_clause(database_kind, column, primary, false),
        TableFilterOperator::NotInList => build_list_clause(database_kind, column, primary, true),
        TableFilterOperator::Custom => None,
    }
}

pub(super) fn build_like_clause(
    database_kind: DatabaseKind,
    column_expr: &str,
    value: &str,
    prefix: &str,
    suffix: &str,
    negate: bool,
) -> Option<String> {
    let value = value.trim();
    if value.is_empty() {
        return None;
    }

    let escaped = escape_like_pattern(value);
    let pattern = format!("{prefix}{escaped}{suffix}");
    Some(format!(
        "LOWER({column_expr}) {} LOWER({}) ESCAPE '\\\\'",
        if negate { "NOT LIKE" } else { "LIKE" },
        sql_string_literal(&pattern, database_kind)
    ))
}

pub(super) fn build_simple_like_display_clause(
    database_kind: DatabaseKind,
    column: &str,
    value: &str,
    prefix: &str,
    suffix: &str,
    negate: bool,
) -> Option<String> {
    let value = value.trim();
    if value.is_empty() {
        return None;
    }

    Some(format!(
        "{column} {} {}",
        if negate { "NOT LIKE" } else { "LIKE" },
        sql_string_literal(&format!("{prefix}{value}{suffix}"), database_kind)
    ))
}

pub(super) fn build_list_clause(
    database_kind: DatabaseKind,
    column: &str,
    value: &str,
    negate: bool,
) -> Option<String> {
    let values = value
        .split([',', '\n'])
        .map(str::trim)
        .filter(|item| !item.is_empty())
        .map(|item| sql_string_literal(item, database_kind))
        .collect::<Vec<_>>();

    if values.is_empty() {
        return None;
    }

    Some(format!(
        "{column} {} ({})",
        if negate { "NOT IN" } else { "IN" },
        values.join(", ")
    ))
}

pub(super) fn qualified_table_name(database_kind: DatabaseKind, table: &TableRef) -> String {
    let mut segments = Vec::new();
    match database_kind {
        DatabaseKind::MySql => {
            if let Some(database) = table.database.as_deref().filter(|value| !value.is_empty()) {
                segments.push(quote_identifier(database_kind, database));
            }
        }
        DatabaseKind::Postgres => {
            if let Some(schema) = table.schema.as_deref().filter(|value| !value.is_empty()) {
                segments.push(quote_identifier(database_kind, schema));
            }
        }
        DatabaseKind::MongoDb => {
            if let Some(database) = table.database.as_deref().filter(|value| !value.is_empty()) {
                segments.push(database.to_string());
            }
        }
        DatabaseKind::Sqlite => {}
    }
    segments.push(quote_identifier(database_kind, &table.table));
    segments.join(".")
}

pub(super) fn qualified_table_name_display(database_kind: DatabaseKind, table: &TableRef) -> String {
    let mut segments = Vec::new();
    match database_kind {
        DatabaseKind::MySql => {
            if let Some(database) = table.database.as_deref().filter(|value| !value.is_empty()) {
                segments.push(database.to_string());
            }
        }
        DatabaseKind::Postgres => {
            if let Some(schema) = table.schema.as_deref().filter(|value| !value.is_empty()) {
                segments.push(schema.to_string());
            }
        }
        DatabaseKind::MongoDb => {
            if let Some(database) = table.database.as_deref().filter(|value| !value.is_empty()) {
                segments.push(database.to_string());
            }
        }
        DatabaseKind::Sqlite => {}
    }
    segments.push(table.table.clone());
    segments.join(".")
}

pub(super) fn quote_identifier(database_kind: DatabaseKind, identifier: &str) -> String {
    match database_kind {
        DatabaseKind::MySql => format!("`{}`", identifier.replace('`', "``")),
        DatabaseKind::Postgres => format!("\"{}\"", identifier.replace('"', "\"\"")),
        DatabaseKind::MongoDb => identifier.to_string(),
        DatabaseKind::Sqlite => identifier.to_string(),
    }
}

pub(super) fn cast_column_to_text(database_kind: DatabaseKind, column: &str) -> String {
    match database_kind {
        DatabaseKind::MySql => format!("CAST({column} AS CHAR)"),
        DatabaseKind::Postgres => format!("CAST({column} AS TEXT)"),
        DatabaseKind::MongoDb => column.to_string(),
        DatabaseKind::Sqlite => format!("CAST({column} AS TEXT)"),
    }
}

pub(super) fn is_numeric_type(data_type: &str) -> bool {
    let t = data_type.to_lowercase();
    let base = t.split('(').next().unwrap_or(&t);
    matches!(
        base,
        "int" | "integer" | "bigint" | "smallint" | "tinyint"
            | "mediumint" | "float" | "double" | "decimal" | "numeric"
            | "number" | "real" | "double precision" | "serial" | "bigserial"
            | "money" | "smallserial"
            | "int2" | "int4" | "int8" | "float4" | "float8"
            | "oid" | "xid"
    )
}

/// 按方言构造字符串字面量。
///
/// MySQL 默认把反斜杠当转义符（未开启 NO_BACKSLASH_ESCAPES 时），只转义 `'`
/// 会让 `C:\`、正则、JSON 里的反斜杠吃掉引号，轻则语法错误、重则改变 WHERE 条件。
pub(super) fn sql_string_literal(value: &str, database_kind: DatabaseKind) -> String {
    match database_kind {
        DatabaseKind::MySql => {
            let mut out = String::with_capacity(value.len() + 2);
            out.push('\'');
            for ch in value.chars() {
                match ch {
                    '\\' => out.push_str("\\\\"),
                    '\'' => out.push_str("''"),
                    '\0' => out.push_str("\\0"),
                    '\n' => out.push_str("\\n"),
                    '\r' => out.push_str("\\r"),
                    '\u{1a}' => out.push_str("\\Z"),
                    _ => out.push(ch),
                }
            }
            out.push('\'');
            out
        }
        _ => format!("'{}'", value.replace('\'', "''")),
    }
}

pub(super) fn sql_editor_value_literal(value: &str, is_null: bool, database_kind: DatabaseKind) -> String {
    if is_null || value.trim().eq_ignore_ascii_case("null") {
        "NULL".into()
    } else {
        sql_string_literal(value, database_kind)
    }
}

pub(super) fn build_mongo_insert_commands(
    table: &TableRef,
    columns: &[String],
    rows: &[BTreeMap<String, QueryCellValue>],
    row_indices: &[usize],
    mongo_types: Option<&HashMap<(usize, String), MongoValue>>,
) -> String {
    let coll = &table.table;
    let cell_type = |row_idx: usize, col: &str| -> Option<MongoValue> {
        mongo_types.and_then(|mt| mt.get(&(row_idx, col.to_string())).copied())
    };
    if rows.len() == 1 {
        let orig_idx = row_indices.first().copied().unwrap_or(0);
        let fields = columns
            .iter()
            .filter_map(|col| {
                let value = rows[0].get(col)?;
                Some(format!("  {}: {}", col, mongo_cell_literal(value, cell_type(orig_idx, col))))
            })
            .collect::<Vec<_>>()
            .join(",\n");
        return format!("db.{coll}.insertOne({{\n{fields}\n}})");
    }
    let docs = rows
        .iter()
        .enumerate()
        .map(|(i, row)| {
            let orig_idx = row_indices.get(i).copied().unwrap_or(0);
            let fields = columns
                .iter()
                .filter_map(|col| {
                    let value = row.get(col)?;
                    Some(format!("    {}: {}", col, mongo_cell_literal(value, cell_type(orig_idx, col))))
                })
                .collect::<Vec<_>>()
                .join(",\n");
            format!("  {{\n{fields}\n  }}")
        })
        .collect::<Vec<_>>()
        .join(",\n");
    format!("db.{coll}.insertMany([\n{docs}\n])")
}

pub(super) fn build_insert_sql_for_existing_row(
    database_kind: DatabaseKind,
    table: &TableRef,
    columns: &[String],
    row: &BTreeMap<String, QueryCellValue>,
) -> String {
    let quoted_columns = columns
        .iter()
        .map(|column| quote_identifier(database_kind, column))
        .collect::<Vec<_>>();
    let values = columns
        .iter()
        .map(|column| {
            row.get(column)
                .map(|value| query_cell_sql_literal(value, database_kind))
                .unwrap_or_else(|| "NULL".into())
        })
        .collect::<Vec<_>>();
    format!(
        "INSERT INTO {} ({})\nVALUES ({});",
        qualified_table_name(database_kind, table),
        quoted_columns.join(", "),
        values.join(", ")
    )
}

pub(super) fn build_insert_sql_for_existing_rows(
    database_kind: DatabaseKind,
    table: &TableRef,
    columns: &[String],
    rows: &[BTreeMap<String, QueryCellValue>],
) -> String {
    if rows.len() == 1 {
        return build_insert_sql_for_existing_row(database_kind, table, columns, &rows[0]);
    }
    let quoted_columns = columns
        .iter()
        .map(|column| quote_identifier(database_kind, column))
        .collect::<Vec<_>>();
    let value_rows = rows
        .iter()
        .map(|row| {
            let values = columns
                .iter()
                .map(|column| {
                    row.get(column)
                        .map(|value| query_cell_sql_literal(value, database_kind))
                        .unwrap_or_else(|| "NULL".into())
                })
                .collect::<Vec<_>>();
            format!("({})", values.join(", "))
        })
        .collect::<Vec<_>>();
    format!(
        "INSERT INTO {} ({})\nVALUES\n  {};",
        qualified_table_name(database_kind, table),
        quoted_columns.join(", "),
        value_rows.join(",\n  ")
    )
}

pub(super) fn build_update_sql_for_existing_rows(
    database_kind: DatabaseKind,
    table: &TableRef,
    definition: Option<&TableDefinition>,
    set_columns: &[String],
    rows: &[BTreeMap<String, QueryCellValue>],
) -> Option<String> {
    let statements = rows
        .iter()
        .map(|row| {
            let where_clause = build_table_row_match_clause(database_kind, definition, row, table)?;
            let set_clauses = set_columns
                .iter()
                .map(|column| {
                    format!(
                        "{} = {}",
                        quote_identifier(database_kind, column),
                        row.get(column)
                            .map(|value| query_cell_sql_literal(value, database_kind))
                            .unwrap_or_else(|| "NULL".into())
                    )
                })
                .collect::<Vec<_>>();
            Some(format!(
                "UPDATE {}\nSET {}\nWHERE {};",
                qualified_table_name(database_kind, table),
                set_clauses.join(",\n    "),
                where_clause
            ))
        })
        .collect::<Option<Vec<_>>>()?;
    if statements.is_empty() {
        return None;
    }
    Some(statements.join("\n\n"))
}

pub(super) fn build_mongo_update_commands(
    table: &TableRef,
    set_columns: &[String],
    rows: &[BTreeMap<String, QueryCellValue>],
    row_indices: &[usize],
    mongo_types: Option<&HashMap<(usize, String), MongoValue>>,
    definition: Option<&TableDefinition>,
) -> Option<String> {
    let coll = &table.table;
    let cell_type = |row_idx: usize, col: &str| -> Option<MongoValue> {
        mongo_types.and_then(|mt| mt.get(&(row_idx, col.to_string())).copied())
    };
    let commands = rows
        .iter()
        .enumerate()
        .map(|(i, row)| {
            let orig_idx = row_indices.get(i).copied().unwrap_or(0);
            let filter = build_mongo_row_match_doc(definition, row)?;
            let fields = set_columns
                .iter()
                .filter_map(|col| {
                    let value = row.get(col)?;
                    Some(format!("{}: {}", col, mongo_cell_literal(value, cell_type(orig_idx, col))))
                })
                .collect::<Vec<_>>()
                .join(", ");
            Some(format!(
                "db.{coll}.updateOne({{ {filter} }}, {{ $set: {{ {fields} }} }})"
            ))
        })
        .collect::<Option<Vec<_>>>()?;
    if commands.is_empty() {
        return None;
    }
    Some(commands.join("\n\n"))
}

pub(super) fn build_insert_sql_for_pending_row(
    database_kind: DatabaseKind,
    table: &TableRef,
    columns: &[String],
    values: &BTreeMap<String, QueryCellValue>,
) -> Option<String> {
    let included = columns
        .iter()
        .filter_map(|column| {
            let value = values.get(column)?;
            match value {
                QueryCellValue::Null => None,
                QueryCellValue::Text(text) if text.is_empty() => None,
                QueryCellValue::Text(text) => {
                    Some((column.clone(), QueryCellValue::Text(text.clone())))
                }
                QueryCellValue::Bytes(bytes) => {
                    Some((column.clone(), QueryCellValue::Bytes(bytes.clone())))
                }
            }
        })
        .collect::<Vec<_>>();
    if included.is_empty() {
        return None;
    }
    if database_kind == DatabaseKind::MongoDb {
        let fields = included
            .iter()
            .map(|(col, val)| format!("  {}: {}", col, mongo_cell_literal(val, None)))
            .collect::<Vec<_>>()
            .join(",\n");
        let coll = &table.table;
        return Some(format!("db.{coll}.insertOne({{\n{fields}\n}});"));
    }
    let quoted_columns = included
        .iter()
        .map(|(column, _)| quote_identifier(database_kind, column))
        .collect::<Vec<_>>();
    let sql_values = included
        .iter()
        .map(|(_, value)| query_cell_sql_literal(value, database_kind))
        .collect::<Vec<_>>();
    Some(format!(
        "INSERT INTO {} ({})\nVALUES ({});",
        qualified_table_name(database_kind, table),
        quoted_columns.join(", "),
        sql_values.join(", ")
    ))
}

pub(super) fn build_mongo_row_match_doc(
    definition: Option<&TableDefinition>,
    row: &BTreeMap<String, QueryCellValue>,
) -> Option<String> {
    let mut key_columns = definition
        .map(|d| {
            d.columns
                .iter()
                .filter(|c| c.primary_key)
                .map(|c| c.name.clone())
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    key_columns.retain(|c| row.contains_key(c));
    if key_columns.is_empty() {
        // MongoDB 通常以 _id 为主键
        if row.contains_key("_id") {
            key_columns.push("_id".to_string());
        } else {
            key_columns = row.keys().cloned().collect();
        }
    }
    if key_columns.is_empty() {
        return None;
    }
    let parts: Option<Vec<String>> = key_columns
        .iter()
        .map(|col| {
            let value = row.get(col)?;
            let literal = match value {
                QueryCellValue::Null => "null".to_string(),
                QueryCellValue::Text(text) => {
                    if col == "_id" && is_mongo_object_id(text) {
                        format!("ObjectId(\"{}\")", text.replace('"', "\\\""))
                    } else {
                        mongo_cell_literal(value, None)
                    }
                }
                QueryCellValue::Bytes(_) => mongo_cell_literal(value, None),
            };
            Some(format!("{col}: {literal}"))
        })
        .collect();
    parts.map(|p| p.join(", "))
}

pub(super) fn is_mongo_object_id(s: &str) -> bool {
    s.len() == 24 && s.chars().all(|c| c.is_ascii_hexdigit())
}

pub(super) fn build_table_row_match_clause(
    database_kind: DatabaseKind,
    definition: Option<&TableDefinition>,
    row: &BTreeMap<String, QueryCellValue>,
    _table: &TableRef,
) -> Option<String> {
    let mut key_columns = definition
        .map(|definition| {
            definition
                .columns
                .iter()
                .filter(|column| column.primary_key)
                .map(|column| column.name.clone())
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    key_columns.retain(|column| row.contains_key(column));
    // 没有主键时不能用"全列匹配"兜底：重复行会被一起改/删。
    if key_columns.is_empty() {
        return None;
    }
    let predicates = key_columns
        .into_iter()
        .map(|column| build_table_row_value_match(database_kind, &column, row.get(&column)))
        .collect::<Option<Vec<_>>>()?;

    Some(predicates.join("\n  AND "))
}

pub(super) fn build_table_row_value_match(
    database_kind: DatabaseKind,
    column: &str,
    value: Option<&QueryCellValue>,
) -> Option<String> {
    let quoted = quote_identifier(database_kind, column);
    let value = value?;
    if value.is_null() {
        return Some(format!("{quoted} IS NULL"));
    }
    if let Some(bytes) = value.binary_bytes() {
        // 二进制主键/列不能用文本比较，必须用二进制字面量
        return Some(format!("{quoted} = {}", binary_sql_literal(bytes, database_kind)));
    }
    if value.is_empty_text() {
        return Some(format!("COALESCE({}, '') = ''", cast_column_to_text(database_kind, &quoted)));
    }
    Some(format!(
        "{quoted} = {}",
        sql_string_literal(value.as_text().unwrap_or_default(), database_kind)
    ))
}

pub(super) fn query_cell_sql_literal(value: &QueryCellValue, database_kind: DatabaseKind) -> String {
    match value {
        QueryCellValue::Null => "NULL".into(),
        QueryCellValue::Text(text) => sql_string_literal(text, database_kind),
        QueryCellValue::Bytes(bytes) => binary_sql_literal(bytes, database_kind),
    }
}

/// 二进制字面量：MySQL/SQLite 用 `X'..'`，PostgreSQL 用 bytea 的 `'\\x..'`。
pub(super) fn binary_sql_literal(bytes: &[u8], database_kind: DatabaseKind) -> String {
    let hex = hex::encode(bytes);
    match database_kind {
        DatabaseKind::MySql | DatabaseKind::Sqlite => format!("X'{hex}'"),
        DatabaseKind::Postgres => format!("'\\x{hex}'::bytea"),
        DatabaseKind::MongoDb => format!("HexData(\"{hex}\")"),
    }
}

pub(super) fn mongo_cell_literal(value: &QueryCellValue, mongo_type: Option<MongoValue>) -> String {
    match value {
        QueryCellValue::Null => "null".into(),
        QueryCellValue::Bytes(bytes) => format!("HexData(\"{}\")", hex::encode(bytes)),
        QueryCellValue::Text(text) => {
            if text.is_empty() {
                "\"\"".into()
            } else {
                // 根据真实 BSON 类型格式化
                match mongo_type {
                    Some(MongoValue::ObjectId) => format!("ObjectId(\"{}\")", text),
                    Some(MongoValue::DateTime) => format!("ISODate(\"{}\")", text),
                    Some(MongoValue::Timestamp) => text.clone(), // 已经是 "Timestamp(x, y)" 格式
                    Some(MongoValue::Decimal128) => format!("NumberDecimal(\"{}\")", text),
                    Some(MongoValue::Binary) => format!("HexData(\"{}\")", text),
                    Some(MongoValue::RegularExpression) => text.clone(), // 已经是 "/pattern/flags" 格式
                    None => {
                        // 无类型信息时回退到启发式猜测
                        let trimmed = text.trim();
                        // 检测 JSON 对象/数组
                        if (trimmed.starts_with('{') && trimmed.ends_with('}'))
                            || (trimmed.starts_with('[') && trimmed.ends_with(']'))
                        {
                            if serde_json::from_str::<serde_json::Value>(trimmed).is_ok() {
                                return text.clone();
                            }
                        }
                        if let Ok(n) = text.parse::<i64>() {
                            n.to_string()
                        } else if let Ok(f) = text.parse::<f64>() {
                            f.to_string()
                        } else if text == "true" || text == "false" {
                            text.to_string()
                        } else {
                            format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""))
                        }
                    }
                }
            }
        }
    }
}

pub(super) fn escape_like_pattern(value: &str) -> String {
    value
        .replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_")
}

pub(super) async fn execute_batch_save(data: BatchSaveData, services: AppServices) -> BatchSaveResult {
    let tab_id = data.tab_id.clone();
    let mut success_count = 0;
    let mut last_error: Option<String> = None;
    let qualified_table_name = qualified_table_name(data.database_kind, &data.table);

    // 获取主键列名
    let pk_columns: Vec<String> = data.definition.as_ref()
        .map(|def| def.columns.iter().filter(|c| c.primary_key).map(|c| c.name.clone()).collect())
        .unwrap_or_default();

    if data.database_kind == DatabaseKind::MongoDb {
        // MongoDB: 逐行 updateOne
        for (row_index, cols) in &data.changes_by_row {
            let Some(row) = data.rows.get(*row_index) else { continue; };
            let Some(match_doc) = build_mongo_row_match_doc(data.definition.as_ref(), row) else { continue; };
            let field_entries: Vec<String> = cols.iter().map(|(col, chg)| {
                let mongo_type = data.mongo_types
                    .get(&(*row_index, col.clone()))
                    .or_else(|| data.mongo_types.get(&(0, col.clone())))
                    .cloned();
                let value_literal = if chg.new_is_null {
                    "null".to_string()
                } else {
                    mongo_cell_literal(&QueryCellValue::Text(chg.new_value.clone()), mongo_type)
                };
                format!("{}: {}", col, value_literal)
            }).collect();
            let sql = format!(
                "db.{}.updateOne({{ {} }}, {{ $set: {{ {} }} }})",
                data.table.table, match_doc, field_entries.join(", ")
            );
            match services.execute_sql_no_history(QueryExecution {
                connection_id: data.table.connection_id.clone(),
                database: data.table.database.clone(),
                sql,
            }).await {
                Ok(result) => {
                    if result.affected_rows == Some(0) {
                        last_error = Some(tr!("语句未影响任何行，记录可能已被修改或删除").to_string());
                    } else {
                        success_count += cols.len();
                    }
                }
                Err(e) => last_error = Some(e.to_string()),
            }
        }
    } else if pk_columns.len() == 1 {
        // 单主键：按 SET 子句分组，同组行用 WHERE pk IN (...)
        let pk_name = &pk_columns[0];
        let mut row_info: Vec<(String, String, usize)> = Vec::new();
        for (row_index, cols) in &data.changes_by_row {
            let Some(row) = data.rows.get(*row_index) else { continue; };
            let set_clauses: Vec<String> = cols.iter().map(|(col, chg)| {
                format!(
                    "{} = {}",
                    quote_identifier(data.database_kind, col),
                    sql_editor_value_literal(&chg.new_value, chg.new_is_null, data.database_kind)
                )
            }).collect();
            let set_sql = set_clauses.join(",\n    ");
            let pk_val = row.get(pk_name.as_str())
                .map(|v| sql_string_literal(v.as_text().unwrap_or_default(), data.database_kind))
                .unwrap_or_else(|| "NULL".to_string());
            row_info.push((set_sql, pk_val, cols.len()));
        }
        let mut groups: std::collections::HashMap<String, (Vec<String>, usize)> = std::collections::HashMap::new();
        for (set_sql, pk_val, cell_count) in row_info {
            let entry = groups.entry(set_sql).or_default();
            entry.0.push(pk_val);
            entry.1 += cell_count;
        }
        let pk_quoted = quote_identifier(data.database_kind, pk_name);
        for (set_sql, (pk_values, total_cells)) in &groups {
            let in_values = pk_values.join(", ");
            let sql = format!(
                "UPDATE {}\nSET {}\nWHERE {} IN ({})",
                qualified_table_name,
                set_sql,
                pk_quoted,
                in_values,
            );
            match services.execute_sql_no_history(QueryExecution {
                connection_id: data.table.connection_id.clone(),
                database: data.table.database.clone(),
                sql,
            }).await {
                Ok(result) => {
                    if result.affected_rows == Some(0) {
                        last_error = Some(tr!("语句未影响任何行，记录可能已被修改或删除").to_string());
                    } else {
                        success_count += total_cells;
                    }
                }
                Err(e) => last_error = Some(e.to_string()),
            }
        }
    } else {
        // 无主键或多主键：逐行 UPDATE
        for (row_index, cols) in &data.changes_by_row {
            let Some(row) = data.rows.get(*row_index) else {
                last_error = Some(tr!("行索引越界").to_string());
                continue;
            };
            let Some(where_clause) =
                build_table_row_match_clause(data.database_kind, data.definition.as_ref(), row, &data.table)
            else {
                last_error = Some(tr!("无法构建 WHERE 条件").to_string());
                continue;
            };
            let set_clauses: Vec<String> = cols.iter().map(|(col, chg)| {
                format!(
                    "{} = {}",
                    quote_identifier(data.database_kind, col),
                    sql_editor_value_literal(&chg.new_value, chg.new_is_null, data.database_kind)
                )
            }).collect();
            let sql = format!(
                "UPDATE {}\nSET {}\nWHERE {}",
                qualified_table_name,
                set_clauses.join(",\n    "),
                where_clause
            );
            match services.execute_sql_no_history(QueryExecution {
                connection_id: data.table.connection_id.clone(),
                database: data.table.database.clone(),
                sql,
            }).await {
                Ok(_) => success_count += cols.len(),
                Err(e) => last_error = Some(e.to_string()),
            }
        }
    }

    BatchSaveResult {
        tab_id,
        success_count,
        error: last_error,
    }
}

pub(super) fn table_filter_columns(tab: &TableTabState) -> Vec<String> {
    tab.definition
        .as_ref()
        .map(|definition| {
            definition
                .columns
                .iter()
                .map(|column| column.name.clone())
                .collect::<Vec<_>>()
        })
        .filter(|columns| !columns.is_empty())
        .or_else(|| {
            tab.preview
                .as_ref()
                .map(|preview| preview.columns.clone())
                .filter(|columns| !columns.is_empty())
        })
        .unwrap_or_default()
}

pub(super) fn ensure_table_filter_column(filter: &mut TableFilterState, columns: &[String]) {
    if filter.clauses.is_empty() {
        filter.clauses.push(TableFilterClause::default());
    }
    // 只给尚未选择列的子句填充默认列；用户已选的列名即使当前不在可用列中
    // （如 MongoDB 集合被清空重建、字段已不存在），也原样保留，
    // 避免筛选被静默改写成第一列 _id。
    for clause in &mut filter.clauses {
        if clause.column.is_none() {
            clause.column = columns.first().cloned();
        }
    }
}

pub(super) fn table_filter_summary(filter: &TableFilterState) -> Option<String> {
    let enabled_and_summaries: Vec<_> = filter
        .clauses
        .iter()
        .filter(|c| c.enabled)
        .filter_map(|c| table_filter_clause_summary(c).map(|s| (c.joiner, s)))
        .collect();
    if enabled_and_summaries.is_empty() {
        return None;
    }

    let mut result = vec![enabled_and_summaries[0].1.clone()];
    for (joiner, summary) in enabled_and_summaries.into_iter().skip(1) {
        result.push(format!("{} {summary}", joiner.label()));
    }
    Some(result.join(" "))
}

pub(super) fn get_mysql_collations(charset: &str) -> Vec<&'static str> {
    match charset {
        "armscii8" => vec!["armscii8_bin", "armscii8_general_ci"],
        "ascii" => vec!["ascii_bin", "ascii_general_ci"],
        "big5" => vec!["big5_bin", "big5_chinese_ci"],
        "binary" => vec!["binary"],
        "cp1250" => vec!["cp1250_bin", "cp1250_croatian_ci", "cp1250_czech_cs", "cp1250_general_ci", "cp1250_polish_ci"],
        "cp1251" => vec!["cp1251_bin", "cp1251_bulgarian_ci", "cp1251_general_ci", "cp1251_general_cs", "cp1251_ukrainian_ci"],
        "cp1256" => vec!["cp1256_bin", "cp1256_general_ci"],
        "cp1257" => vec!["cp1257_bin", "cp1257_general_ci", "cp1257_lithuanian_ci"],
        "cp850" => vec!["cp850_bin", "cp850_general_ci"],
        "cp852" => vec!["cp852_bin", "cp852_general_ci"],
        "cp866" => vec!["cp866_bin", "cp866_general_ci"],
        "cp932" => vec!["cp932_bin", "cp932_japanese_ci"],
        "dec8" => vec!["dec8_bin", "dec8_swedish_ci"],
        "eucjpms" => vec!["eucjpms_bin", "eucjpms_japanese_ci"],
        "euckr" => vec!["euckr_bin", "euckr_korean_ci"],
        "gb18030" => vec!["gb18030_bin", "gb18030_chinese_ci", "gb18030_unicode_520_ci"],
        "gb2312" => vec!["gb2312_bin", "gb2312_chinese_ci"],
        "gbk" => vec!["gbk_bin", "gbk_chinese_ci"],
        "geostd8" => vec!["geostd8_bin", "geostd8_general_ci"],
        "greek" => vec!["greek_bin", "greek_general_ci"],
        "hebrew" => vec!["hebrew_bin", "hebrew_general_ci"],
        "hp8" => vec!["hp8_bin", "hp8_english_ci"],
        "keybcs2" => vec!["keybcs2_bin", "keybcs2_general_ci"],
        "koi8r" => vec!["koi8r_bin", "koi8r_general_ci"],
        "koi8u" => vec!["koi8u_bin", "koi8u_general_ci"],
        "latin1" => vec!["latin1_bin", "latin1_danish_ci", "latin1_general_ci", "latin1_general_cs", "latin1_german1_ci", "latin1_german2_ci", "latin1_spanish_ci", "latin1_swedish_ci"],
        "latin2" => vec!["latin2_bin", "latin2_croatian_ci", "latin2_czech_cs", "latin2_general_ci", "latin2_hungarian_ci"],
        "latin5" => vec!["latin5_bin", "latin5_turkish_ci"],
        "latin7" => vec!["latin7_bin", "latin7_estonian_cs", "latin7_general_ci", "latin7_general_cs"],
        "macce" => vec!["macce_bin", "macce_general_ci"],
        "macroman" => vec!["macroman_bin", "macroman_general_ci"],
        "sjis" => vec!["sjis_bin", "sjis_japanese_ci"],
        "swe7" => vec!["swe7_bin", "swe7_swedish_ci"],
        "tis620" => vec!["tis620_bin", "tis620_thai_ci"],
        "ucs2" => vec!["ucs2_bin", "ucs2_croatian_ci", "ucs2_czech_ci", "ucs2_danish_ci", "ucs2_esperanto_ci", "ucs2_estonian_ci", "ucs2_general_ci", "ucs2_german2_ci", "ucs2_hungarian_ci", "ucs2_icelandic_ci", "ucs2_latvian_ci", "ucs2_lithuanian_ci", "ucs2_persian_ci", "ucs2_polish_ci", "ucs2_romanian_ci", "ucs2_roman_ci", "ucs2_sinhala_ci", "ucs2_slovak_ci", "ucs2_slovenian_ci", "ucs2_spanish2_ci", "ucs2_spanish_ci", "ucs2_swedish_ci", "ucs2_turkish_ci", "ucs2_unicode_520_ci", "ucs2_unicode_ci", "ucs2_vietnamese_ci"],
        "ujis" => vec!["ujis_bin", "ujis_japanese_ci"],
        "utf16" => vec!["utf16_bin", "utf16_croatian_ci", "utf16_czech_ci", "utf16_danish_ci", "utf16_esperanto_ci", "utf16_estonian_ci", "utf16_general_ci", "utf16_german2_ci", "utf16_hungarian_ci", "utf16_icelandic_ci", "utf16_latvian_ci", "utf16_lithuanian_ci", "utf16_persian_ci", "utf16_polish_ci", "utf16_romanian_ci", "utf16_roman_ci", "utf16_sinhala_ci", "utf16_slovak_ci", "utf16_slovenian_ci", "utf16_spanish2_ci", "utf16_spanish_ci", "utf16_swedish_ci", "utf16_turkish_ci", "utf16_unicode_520_ci", "utf16_unicode_ci", "utf16_vietnamese_ci"],
        "utf16le" => vec!["utf16le_bin", "utf16le_general_ci"],
        "utf32" => vec!["utf32_bin", "utf32_croatian_ci", "utf32_czech_ci", "utf32_danish_ci", "utf32_esperanto_ci", "utf32_estonian_ci", "utf32_general_ci", "utf32_german2_ci", "utf32_hungarian_ci", "utf32_icelandic_ci", "utf32_latvian_ci", "utf32_lithuanian_ci", "utf32_persian_ci", "utf32_polish_ci", "utf32_romanian_ci", "utf32_roman_ci", "utf32_sinhala_ci", "utf32_slovak_ci", "utf32_slovenian_ci", "utf32_spanish2_ci", "utf32_spanish_ci", "utf32_swedish_ci", "utf32_turkish_ci", "utf32_unicode_520_ci", "utf32_unicode_ci", "utf32_vietnamese_ci"],
        "utf8" => vec!["utf8_bin", "utf8_croatian_ci", "utf8_czech_ci", "utf8_danish_ci", "utf8_esperanto_ci", "utf8_estonian_ci", "utf8_general_ci", "utf8_general_mysql500_ci", "utf8_german2_ci", "utf8_hungarian_ci", "utf8_icelandic_ci", "utf8_latvian_ci", "utf8_lithuanian_ci", "utf8_persian_ci", "utf8_polish_ci", "utf8_romanian_ci", "utf8_roman_ci", "utf8_sinhala_ci", "utf8_slovak_ci", "utf8_slovenian_ci", "utf8_spanish2_ci", "utf8_spanish_ci", "utf8_swedish_ci", "utf8_turkish_ci", "utf8_unicode_520_ci", "utf8_unicode_ci", "utf8_vietnamese_ci"],
        "utf8mb4" => vec!["utf8mb4_bin", "utf8mb4_croatian_ci", "utf8mb4_czech_ci", "utf8mb4_danish_ci", "utf8mb4_esperanto_ci", "utf8mb4_estonian_ci", "utf8mb4_general_ci", "utf8mb4_german2_ci", "utf8mb4_hungarian_ci", "utf8mb4_icelandic_ci", "utf8mb4_latvian_ci", "utf8mb4_lithuanian_ci", "utf8mb4_persian_ci", "utf8mb4_polish_ci", "utf8mb4_romanian_ci", "utf8mb4_roman_ci", "utf8mb4_sinhala_ci", "utf8mb4_slovak_ci", "utf8mb4_slovenian_ci", "utf8mb4_spanish2_ci", "utf8mb4_spanish_ci", "utf8mb4_swedish_ci", "utf8mb4_turkish_ci", "utf8mb4_unicode_520_ci", "utf8mb4_unicode_ci", "utf8mb4_vietnamese_ci"],
        _ => vec![],
    }
}

pub(super) fn get_pg_collations(charset: &str) -> Vec<&'static str> {
    // PostgreSQL collation 取决于操作系统 locale，这里列出常用的
    let _ = charset;
    vec!["C", "POSIX", "en_US.UTF-8", "zh_CN.UTF-8", "ja_JP.UTF-8", "ko_KR.UTF-8", "de_DE.UTF-8", "fr_FR.UTF-8", "es_ES.UTF-8", "ru_RU.UTF-8", "pt_BR.UTF-8", "ar_SA.UTF-8"]
}

pub(super) fn is_long_text_type(data_type: &str) -> bool {
    let t = data_type
        .split('(')
        .next()
        .unwrap_or(data_type)
        .trim()
        .to_ascii_lowercase();
    matches!(
        t.as_str(),
        "text"
            | "tinytext"
            | "mediumtext"
            | "longtext"
            | "blob"
            | "tinyblob"
            | "mediumblob"
            | "longblob"
            | "json"
            | "jsonb"
            | "xml"
            | "bytea"
    )
}

/// Truncate long values for display in the change list
pub(super) fn change_display_value(val: &str) -> String {
    if val.len() > 30 {
        format!("{}…", &val[..30])
    } else if val.is_empty() {
        "(empty)".to_string()
    } else {
        val.to_string()
    }
}
