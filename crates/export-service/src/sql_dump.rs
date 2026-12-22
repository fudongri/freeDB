use core_domain::{DatabaseKind, MongoValue, QueryCellValue, QueryResult, TableDefinition};
use std::collections::HashMap;

/// 生成单张表/集合的转储片段。
///
/// - `schema`：仅 PostgreSQL 使用，为空时按当前 search_path 处理。
/// - `table_def`：列元数据与（MySQL 可能自带的）CREATE TABLE 文本。
/// - `data`：全量查询结果；`None` 表示只导出结构。
pub fn dump_table_sql(
    table_name: &str,
    schema: Option<&str>,
    table_def: &TableDefinition,
    data: Option<&QueryResult>,
    db_kind: DatabaseKind,
    include_data: bool,
) -> String {
    let mut out = String::new();
    let qualified = qualified_ident(table_name, schema, db_kind);
    let display_name = display_name(table_name, schema);

    out.push_str(&format!("-- Collection: {display_name}\n"));

    if db_kind == DatabaseKind::MongoDb {
        // MongoDB: 注释 + insertMany 数据
        if include_data {
            if let Some(result) = data {
                out.push_str(&format_mongo_inserts(table_name, result));
            }
        }
        out.push('\n');
        return out;
    }

    out.push_str("DROP TABLE IF EXISTS ");
    out.push_str(&qualified);
    out.push_str(";\n");

    // ── CREATE TABLE ──
    match db_kind {
        DatabaseKind::MySql => {
            if let Some(ref create_sql) = table_def.create_sql {
                out.push_str(create_sql);
                if !create_sql.ends_with(';') {
                    out.push(';');
                }
                out.push('\n');
            } else {
                out.push_str(&build_create_table_from_columns(&qualified, table_def, db_kind));
            }
        }
        DatabaseKind::Postgres => {
            out.push_str(&build_create_table_from_columns(&qualified, table_def, db_kind));
        }
        DatabaseKind::MongoDb => {}
        DatabaseKind::Sqlite => {
            out.push_str(&build_create_table_from_columns(&qualified, table_def, db_kind));
        }
    }

    // ── INSERT data ──
    if include_data {
        if let Some(result) = data {
            let column_types: HashMap<&str, &str> = table_def
                .columns
                .iter()
                .map(|column| (column.name.as_str(), column.data_type.as_str()))
                .collect();
            out.push('\n');
            out.push_str(&format_inserts(&qualified, result, db_kind, &column_types));
        }
    }

    out.push('\n');
    out
}

/// 整库转储的文件头。与 [`dump_table_sql`]、[`dump_database_footer`] 配套使用，
/// 调用方可以逐表写入文件，避免把所有表的数据同时驻留内存。
pub fn dump_database_header(table_count: usize, db_kind: DatabaseKind) -> String {
    let mut out = String::new();
    if db_kind == DatabaseKind::MongoDb {
        out.push_str("// =============================================\n");
        out.push_str("// FreeDB MongoDB Dump\n");
        out.push_str(&format!("// Collections: {table_count}\n"));
        out.push_str("// =============================================\n\n");
        return out;
    }

    out.push_str("-- =============================================\n");
    out.push_str("-- FreeDB SQL Dump\n");
    out.push_str(&format!("-- Tables: {table_count}\n"));
    out.push_str("-- =============================================\n\n");

    match db_kind {
        DatabaseKind::MySql => out.push_str("SET FOREIGN_KEY_CHECKS = 0;\n\n"),
        // 不再输出 SET session_replication_role：该参数需要超级用户权限，
        // 普通账号恢复时会直接失败。外键顺序问题请让用户按依赖顺序导入。
        DatabaseKind::Postgres => {
            out.push_str("-- 如遇外键约束错误，请按依赖顺序导入或先禁用约束\n\n")
        }
        DatabaseKind::MongoDb => {}
        DatabaseKind::Sqlite => out.push_str("PRAGMA foreign_keys = OFF;\n\n"),
    }
    out
}

pub fn dump_database_footer(db_kind: DatabaseKind) -> String {
    match db_kind {
        DatabaseKind::MySql => "SET FOREIGN_KEY_CHECKS = 1;\n".to_string(),
        DatabaseKind::Postgres | DatabaseKind::MongoDb => String::new(),
        DatabaseKind::Sqlite => "PRAGMA foreign_keys = ON;\n".to_string(),
    }
}

/// 在内存中拼接整库转储（测试与小库场景使用；大库请用 header/table/footer 逐表写）。
pub fn dump_database_sql(
    tables: Vec<(String, Option<String>, TableDefinition, Option<QueryResult>)>,
    db_kind: DatabaseKind,
    include_data: bool,
) -> String {
    let mut out = dump_database_header(tables.len(), db_kind);
    for (name, schema, def, data) in &tables {
        out.push_str(&dump_table_sql(
            name,
            schema.as_deref(),
            def,
            data.as_ref(),
            db_kind,
            include_data,
        ));
        out.push('\n');
    }
    out.push_str(&dump_database_footer(db_kind));
    out
}

/// 表名的完整标识符：`"schema"."table"`，各段单独转义。
fn qualified_ident(table: &str, schema: Option<&str>, db_kind: DatabaseKind) -> String {
    match schema.map(str::trim).filter(|schema| !schema.is_empty()) {
        Some(schema) if db_kind != DatabaseKind::MongoDb => {
            format!(
                "{}.{}",
                quote_ident(schema, db_kind),
                quote_ident(table, db_kind)
            )
        }
        _ => quote_ident(table, db_kind),
    }
}

/// 人类可读的名字（用于注释行，不做引号转义）。
fn display_name(table: &str, schema: Option<&str>) -> String {
    match schema.map(str::trim).filter(|schema| !schema.is_empty()) {
        Some(schema) => format!("{schema}.{table}"),
        None => table.to_string(),
    }
}

// ── Internal helpers ──

pub(crate) fn quote_ident(name: &str, db_kind: DatabaseKind) -> String {
    match db_kind {
        DatabaseKind::MySql => format!("`{}`", name.replace('`', "``")),
        DatabaseKind::Postgres => format!("\"{}\"", name.replace('"', "\"\"")),
        DatabaseKind::MongoDb => name.to_string(),
        DatabaseKind::Sqlite => format!("\"{}\"", name.replace('"', "\"\"")),
    }
}

/// 按方言转义字符串字面量内部内容（不含首尾引号）。
///
/// MySQL 默认把反斜杠当转义符，必须一并转义；PostgreSQL / SQLite 在
/// `standard_conforming_strings=on` 下反斜杠是普通字符，双写反斜杠会改变数据。
fn escape_string(value: &str, db_kind: DatabaseKind) -> String {
    match db_kind {
        DatabaseKind::MySql => {
            let mut out = String::with_capacity(value.len());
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
            out
        }
        DatabaseKind::Postgres | DatabaseKind::Sqlite | DatabaseKind::MongoDb => {
            value.replace('\'', "''")
        }
    }
}

/// 字符串字面量（含首尾引号）。
pub(crate) fn quote_literal(value: &str, db_kind: DatabaseKind) -> String {
    format!("'{}'", escape_string(value, db_kind))
}

/// 是否可以把文本原样输出为 SQL 字面量（不加引号）。
///
/// 只看列的真实类型，绝不根据字符串内容猜测：`varchar` 列里的 `'007'`、
/// `'123-456'`、`'true'` 加引号才不会被回灌成数字/表达式/布尔值。
fn is_unquoted_literal(text: &str, data_type: Option<&str>) -> bool {
    let Some(data_type) = data_type else {
        return false;
    };
    let ty = data_type.to_ascii_lowercase();
    if ty.contains("bool") {
        return matches!(
            text.to_ascii_lowercase().as_str(),
            "true" | "false" | "t" | "f" | "1" | "0"
        );
    }
    let is_numeric = ty.contains("int")
        || ty.contains("serial")
        || ty.contains("decimal")
        || ty.contains("numeric")
        || ty.contains("float")
        || ty.contains("double")
        || ty.contains("real")
        || ty.contains("number")
        || ty.contains("money");
    if !is_numeric {
        return false;
    }
    // f64::parse 接受 inf/NaN，这些不是合法的 SQL 数字字面量
    text.parse::<f64>().map(|value| value.is_finite()).unwrap_or(false)
}

fn format_cell(value: &QueryCellValue, db_kind: DatabaseKind, data_type: Option<&str>) -> String {
    match value {
        QueryCellValue::Null => "NULL".to_string(),
        QueryCellValue::Text(text) => {
            if is_unquoted_literal(text, data_type) {
                text.clone()
            } else {
                quote_literal(text, db_kind)
            }
        }
        QueryCellValue::Bytes(bytes) => binary_literal(bytes, db_kind),
    }
}

/// 二进制值的字面量：MySQL/SQLite 用 `X'...'`，PostgreSQL 用 bytea 的 `'\\x...'`。
pub(crate) fn binary_literal(bytes: &[u8], db_kind: DatabaseKind) -> String {
    let hex = hex::encode(bytes);
    match db_kind {
        DatabaseKind::MySql | DatabaseKind::Sqlite => format!("X'{hex}'"),
        DatabaseKind::Postgres => format!("'\\x{hex}'::bytea"),
        DatabaseKind::MongoDb => format!("HexData(\"{hex}\")"),
    }
}

/// 严格判断文本是否是合法的 JSON 数字（拒绝 `007`、`1x`、`inf`）。
fn is_plain_number(text: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(text)
        .map(|value| value.is_number())
        .unwrap_or(false)
}

fn build_create_table_from_columns(
    qualified_name: &str,
    table_def: &TableDefinition,
    db_kind: DatabaseKind,
) -> String {
    let mut out = String::from("CREATE TABLE ");
    out.push_str(qualified_name);
    out.push_str(" (\n");

    let pk_columns: Vec<&str> = table_def
        .columns
        .iter()
        .filter(|c| {
            // SQLite 自增主键走列级声明，避免重复表级 PRIMARY KEY
            c.primary_key && !(db_kind == DatabaseKind::Sqlite && c.auto_increment)
        })
        .map(|c| c.name.as_str())
        .collect();

    for (i, col) in table_def.columns.iter().enumerate() {
        out.push_str("    ");
        out.push_str(&quote_ident(&col.name, db_kind));
        out.push(' ');

        // Map generic data_type to dialect-specific type
        let dtype = map_data_type(&col.data_type, db_kind, col.auto_increment);
        out.push_str(&dtype);

        if col.auto_increment {
            match db_kind {
                DatabaseKind::MySql => out.push_str(" AUTO_INCREMENT"),
                DatabaseKind::Postgres => {} // SERIAL already implies this
                DatabaseKind::MongoDb => {}
                DatabaseKind::Sqlite => {
                    // SQLite: AUTOINCREMENT 必须列级声明且仅限 INTEGER PRIMARY KEY
                    if col.primary_key {
                        out.push_str(" PRIMARY KEY AUTOINCREMENT");
                    }
                }
            }
        }

        if !col.nullable {
            out.push_str(" NOT NULL");
        }

        if let Some(ref default) = col.default_value {
            if !col.auto_increment {
                out.push_str(&format!(" DEFAULT {}", format_default_value(default, db_kind)));
            }
        }

        if let Some(ref comment) = col.comment {
            match db_kind {
                DatabaseKind::MySql => out.push_str(&format!(" COMMENT {}", quote_literal(comment, db_kind))),
                DatabaseKind::Postgres => {}
                DatabaseKind::MongoDb => {}
                DatabaseKind::Sqlite => {}
            }
        }

        if i < table_def.columns.len() - 1 || !pk_columns.is_empty() {
            out.push(',');
        }
        out.push('\n');
    }

    // Primary key constraint
    if !pk_columns.is_empty() {
        out.push_str("    PRIMARY KEY (");
        out.push_str(
            &pk_columns
                .iter()
                .map(|c| quote_ident(c, db_kind))
                .collect::<Vec<_>>()
                .join(", "),
        );
        out.push_str(")\n");
    }

    out.push_str(");\n");

    // Postgres: add COMMENT ON statements
    if matches!(db_kind, DatabaseKind::Postgres) {
        for col in &table_def.columns {
            if let Some(ref comment) = col.comment {
                out.push_str(&format!(
                    "COMMENT ON COLUMN {}.{} IS '{}';\n",
                    qualified_name,
                    quote_ident(&col.name, db_kind),
                    escape_string(comment, db_kind),
                ));
            }
        }
    }

    out
}

fn map_data_type(data_type: &str, db_kind: DatabaseKind, is_auto: bool) -> String {
    let lower = data_type.to_ascii_lowercase();
    match db_kind {
        DatabaseKind::MySql => data_type.to_string(),
        DatabaseKind::Postgres => {
            if is_auto {
                match lower.as_str() {
                    "integer" | "int4" | "int" => "SERIAL".to_string(),
                    "bigint" | "int8" => "BIGSERIAL".to_string(),
                    "smallint" | "int2" => "SMALLSERIAL".to_string(),
                    _ => format!("{} GENERATED BY DEFAULT AS IDENTITY", data_type),
                }
            } else {
                data_type.to_string()
            }
        }
        DatabaseKind::MongoDb => data_type.to_string(),
        DatabaseKind::Sqlite => {
            // SQLite 自增必须为 INTEGER（AUTOINCREMENT 仅配 INTEGER PRIMARY KEY 合法）
            if is_auto {
                "INTEGER".to_string()
            } else {
                match lower.as_str() {
                    "varchar" | "char" | "text" | "clob" | "string" => "TEXT".to_string(),
                    "integer" | "int" | "bigint" | "smallint" | "tinyint" | "mediumint"
                    | "int2" | "int8" => "INTEGER".to_string(),
                    "real" | "double" | "float" | "numeric" | "decimal" | "double precision" => "REAL".to_string(),
                    "blob" | "binary" | "varbinary" | "bytea" => "BLOB".to_string(),
                    _ => "TEXT".to_string(),
                }
            }
        }
    }
}

fn format_default_value(default: &str, db_kind: DatabaseKind) -> String {
    let lower = default.to_ascii_lowercase();
    // Postgres nextval → skip (handled by SERIAL)
    if lower.starts_with("nextval(") {
        return "DEFAULT".to_string(); // Should not happen if auto_increment is filtered
    }
    // Postgres now() / CURRENT_TIMESTAMP etc. → pass through
    if lower.contains("now()")
        || lower.contains("current_timestamp")
        || lower.contains("current_date")
        || lower.starts_with("'")
    {
        return default.to_string();
    }
    // MySQL CURRENT_TIMESTAMP etc.
    if lower == "current_timestamp" || lower == "current_date" || lower == "current_time" {
        return default.to_ascii_uppercase();
    }
    // If it looks numeric, pass through
    if is_plain_number(default) {
        return default.to_string();
    }
    // Otherwise quote it
    quote_literal(default, db_kind)
}

fn format_inserts(
    qualified_name: &str,
    result: &QueryResult,
    db_kind: DatabaseKind,
    column_types: &HashMap<&str, &str>,
) -> String {
    if result.rows.is_empty() {
        return String::new();
    }

    let columns = &result.columns;
    let quoted_cols: Vec<String> = columns.iter().map(|c| quote_ident(c, db_kind)).collect();
    let col_list = quoted_cols.join(", ");

    let mut out = String::new();
    let max_batch = 100; // rows per INSERT statement
    let mut row_count = 0;

    for chunk in result.rows.chunks(max_batch) {
        out.push_str(&format!("INSERT INTO {} ({}) VALUES\n", qualified_name, col_list));
        for (i, row) in chunk.iter().enumerate() {
            out.push('(');
            for (j, col) in columns.iter().enumerate() {
                let value = row.get(col).unwrap_or(&QueryCellValue::Null);
                let data_type = column_types.get(col.as_str()).copied();
                out.push_str(&format_cell(value, db_kind, data_type));
                if j < columns.len() - 1 {
                    out.push_str(", ");
                }
            }
            out.push(')');
            if i < chunk.len() - 1 {
                out.push(',');
            }
            out.push('\n');
            row_count += 1;
        }
        out.push_str(";\n\n");
    }

    out.push_str(&format!("-- Rows inserted: {row_count}\n"));
    out
}

/// 交给 serde_json 生成合法的 JS/JSON 字符串字面量（含换行、引号、控制字符转义）。
fn json_string(text: &str) -> String {
    serde_json::to_string(text).unwrap_or_else(|_| "\"\"".to_string())
}

fn format_mongo_cell(value: &QueryCellValue, mongo_type: Option<MongoValue>) -> String {
    match value {
        QueryCellValue::Null => "null".to_string(),
        QueryCellValue::Bytes(bytes) => binary_literal(bytes, DatabaseKind::MongoDb),
        QueryCellValue::Text(text) => {
            if text.is_empty() {
                "\"\"".to_string()
            } else {
                match mongo_type {
                    Some(MongoValue::ObjectId) => format!("ObjectId({})", json_string(text)),
                    Some(MongoValue::DateTime) => format!("ISODate({})", json_string(text)),
                    Some(MongoValue::Timestamp) => text.clone(),
                    Some(MongoValue::Decimal128) => {
                        format!("NumberDecimal({})", json_string(text))
                    }
                    Some(MongoValue::Binary) => format!("HexData({})", json_string(text)),
                    Some(MongoValue::RegularExpression) => text.clone(),
                    None => {
                        // 只有合法 JSON 数字才原样输出；`007`、`123-456` 会被当作字符串
                        if is_plain_number(text) || text == "true" || text == "false" {
                            text.clone()
                        } else {
                            json_string(text)
                        }
                    }
                }
            }
        }
    }
}

fn format_mongo_inserts(table_name: &str, result: &QueryResult) -> String {
    if result.rows.is_empty() {
        return String::new();
    }

    let columns = &result.columns;
    let mongo_types = &result.mongo_types;
    let mut out = String::new();

    out.push_str(&format!(
        "db.getCollection({}).insertMany([\n",
        json_string(table_name)
    ));
    for (i, row) in result.rows.iter().enumerate() {
        out.push_str("  {\n");
        for (j, col) in columns.iter().enumerate() {
            let value = row.get(col).unwrap_or(&QueryCellValue::Null);
            let mt = mongo_types.get(&(i, col.clone())).copied();
            out.push_str(&format!("    {}: {}", json_string(col), format_mongo_cell(value, mt)));
            if j < columns.len() - 1 {
                out.push(',');
            }
            out.push('\n');
        }
        out.push_str("  }");
        if i < result.rows.len() - 1 {
            out.push(',');
        }
        out.push('\n');
    }
    out.push_str("])\n\n");

    out.push_str(&format!("// Rows inserted: {}\n", result.rows.len()));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    fn column(name: &str, data_type: &str) -> core_domain::ColumnDefinition {
        core_domain::ColumnDefinition {
            name: name.to_string(),
            data_type: data_type.to_string(),
            nullable: true,
            primary_key: false,
            unique: false,
            auto_increment: false,
            on_update_current_timestamp: false,
            default_value: None,
            comment: None,
        }
    }

    fn one_text_row(value: &str) -> QueryResult {
        let mut row = BTreeMap::new();
        row.insert("v".to_string(), QueryCellValue::Text(value.to_string()));
        QueryResult {
            columns: vec!["v".to_string()],
            rows: vec![row],
            affected_rows: None,
            elapsed_ms: 0,
            message: None,
            mongo_types: HashMap::new(),
            switched_database: None,
            result_sets: Vec::new(),
        }
    }

    #[test]
    fn text_columns_are_always_quoted() {
        // varchar 列里的 007 / 123-456 / true 必须保留引号，否则回灌会被改写
        assert!(!is_unquoted_literal("007", Some("varchar(10)")));
        assert!(!is_unquoted_literal("123-456", Some("varchar(20)")));
        assert!(!is_unquoted_literal("true", Some("varchar(20)")));
        assert!(is_unquoted_literal("007", Some("int")));
        assert!(is_unquoted_literal("3.14", Some("numeric(10,2)")));
        assert!(!is_unquoted_literal("NaN", Some("double")));
        assert!(is_unquoted_literal("true", Some("boolean")));
    }

    #[test]
    fn dump_quotes_string_values_by_column_type() {
        let table = TableDefinition {
            columns: vec![column("v", "varchar(10)")],
            create_sql: None,
            table_comment: None,
            engine: None,
            charset: None,
        };
        let data = one_text_row("007");
        let dump = dump_table_sql("t", None, &table, Some(&data), DatabaseKind::MySql, true);
        assert!(dump.contains("('007')"), "varchar 应保留引号: {dump}");
    }

    #[test]
    fn escape_rules_follow_dialect() {
        // MySQL 默认反斜杠是转义符，必须双写；PG/SQLite 反斜杠是普通字符
        assert_eq!(escape_string(r"a\b'c", DatabaseKind::MySql), r"a\\b''c");
        assert_eq!(escape_string(r"a\b'c", DatabaseKind::Postgres), r"a\b''c");
        assert_eq!(escape_string("a\nb", DatabaseKind::MySql), r"a\nb");
        assert_eq!(quote_ident("we`ird", DatabaseKind::MySql), "`we``ird`");
        assert_eq!(quote_ident("we\"ird", DatabaseKind::Postgres), "\"we\"\"ird\"");
    }

    #[test]
    fn mongo_strings_are_valid_js_literals() {
        let text = "line1\nline2 \"quoted\" \\ end";
        let literal = format_mongo_cell(&QueryCellValue::Text(text.to_string()), None);
        let parsed: serde_json::Value = serde_json::from_str(&literal).unwrap();
        assert_eq!(parsed.as_str().unwrap(), text);
        // 007 不是合法 JSON 数字，必须按字符串输出
        let octal = format_mongo_cell(&QueryCellValue::Text("007".to_string()), None);
        assert_eq!(octal, "\"007\"");
        let number = format_mongo_cell(&QueryCellValue::Text("42".to_string()), None);
        assert_eq!(number, "42");
    }

    #[test]
    fn mongo_inserts_escape_collection_and_field_names() {
        let data = one_text_row("x");
        let dump = format_mongo_inserts("a\"b", &data);
        assert!(dump.contains(r#"db.getCollection("a\"b")"#), "{dump}");
        assert!(dump.contains(r#""v": "x""#), "{dump}");
    }

    #[test]
    fn binary_literal_is_dialect_specific() {
        let bytes = [0x01, 0xab, 0xff];
        assert_eq!(super::binary_literal(&bytes, DatabaseKind::MySql), "X'01abff'");
        assert_eq!(super::binary_literal(&bytes, DatabaseKind::Sqlite), "X'01abff'");
        assert_eq!(
            super::binary_literal(&bytes, DatabaseKind::Postgres),
            "'\\x01abff'::bytea"
        );
    }

    #[test]
    fn binary_cell_is_exported_as_bytes_not_lossy_text() {
        let result = QueryResult {
            columns: vec!["blob".to_string()],
            rows: vec![std::collections::BTreeMap::from([(
                "blob".to_string(),
                QueryCellValue::Bytes(vec![0x00, 0xff, 0x10]),
            )])],
            affected_rows: None,
            elapsed_ms: 1,
            message: None,
            mongo_types: HashMap::new(),
            switched_database: None,
            result_sets: Vec::new(),
        };
        let table = TableDefinition {
            columns: vec![core_domain::ColumnDefinition {
                name: "blob".to_string(),
                data_type: "blob".to_string(),
                nullable: true,
                primary_key: false,
                unique: false,
                auto_increment: false,
                on_update_current_timestamp: false,
                default_value: None,
                comment: None,
            }],
            create_sql: None,
            table_comment: None,
            engine: None,
            charset: None,
        };
        let dump = dump_table_sql("t", None, &table, Some(&result), DatabaseKind::MySql, true);
        assert!(dump.contains("X'00ff10'"), "{dump}");
    }

    #[test]
    fn postgres_schema_is_quoted_per_segment() {
        let table = TableDefinition {
            columns: vec![core_domain::ColumnDefinition {
                name: "id".to_string(),
                data_type: "integer".to_string(),
                nullable: false,
                primary_key: true,
                unique: false,
                auto_increment: false,
                on_update_current_timestamp: false,
                default_value: None,
                comment: None,
            }],
            create_sql: None,
            table_comment: None,
            engine: None,
            charset: None,
        };
        let dump = dump_table_sql("users", Some("public"), &table, None, DatabaseKind::Postgres, false);
        assert!(dump.contains(r#"DROP TABLE IF EXISTS "public"."users";"#), "{dump}");
        assert!(dump.contains(r#"CREATE TABLE "public"."users""#), "{dump}");
        assert!(dump.contains(r#"COMMENT ON COLUMN"#) || !dump.contains("COMMENT"), "{dump}");
    }

    #[test]
    fn postgres_header_does_not_require_superuser() {
        let header = dump_database_header(1, DatabaseKind::Postgres);
        assert!(!header.contains("session_replication_role"), "{header}");
    }
}
