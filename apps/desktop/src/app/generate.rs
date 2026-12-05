//! 测试数据生成：按列类型生成值、Mongo 文档采样与约束推导。

use super::*;
use i18n::tr;

impl DesktopApp {
    /// 根据列类型生成单行测试数据值
    /// 返回 (参与插入的列名列表, 对应的值列表)
    pub(super) fn generate_test_row(
        columns: &[ColumnDefinition],
        _database_kind: DatabaseKind,
        row_index: usize,
        skip_cols: &std::collections::HashSet<String>,
        null_columns: &std::collections::HashSet<String>,
        constraints: &std::collections::HashMap<String, ColumnConstraint>,
        id_offsets: &std::collections::HashMap<String, i64>,
    ) -> (Vec<String>, Vec<String>) {
        let mut col_names = Vec::new();
        let mut values = Vec::new();

        for col in columns {
            // 跳过使用默认值的列（含自增列）
            if skip_cols.contains(&col.name) {
                continue;
            }
            // 用户允许 NULL 且列 nullable，10% 概率设为 NULL
            if null_columns.contains(&col.name) && col.nullable && (row_index * 41 + col.name.len() * 7) % 100 < 10 {
                col_names.push(col.name.clone());
                values.push("NULL".to_string());
                continue;
            }

            col_names.push(col.name.clone());
            let dt = col.data_type.to_lowercase();
            let value = if let Some(constraint) = constraints.get(&col.name) {
                Self::generate_constrained_value(constraint, &dt, row_index, &col.name, false)
            } else {
                Self::generate_value_by_type(&dt, row_index, &col.name)
            };
            // 自增列加上偏移量避免与已有数据冲突
            let value = if let Some(&offset) = id_offsets.get(&col.name) {
                if let Ok(n) = value.parse::<i64>() {
                    (n + offset + 1).to_string()
                } else {
                    value
                }
            } else {
                value
            };
            values.push(value);
        }

        (col_names, values)
    }

pub(super) fn generate_value_by_type(data_type: &str, row_index: usize, col_name: &str) -> String {
        use std::collections::hash_map::DefaultHasher;
        use std::hash::{Hash, Hasher};

        let mut hasher = DefaultHasher::new();
        row_index.hash(&mut hasher);
        col_name.hash(&mut hasher);
        let seed = hasher.finish();

        // 整数类型 - 按范围细分
        if data_type.contains("tinyint") {
            return (seed % 128).to_string();
        }
        if data_type.contains("smallint") {
            return (seed % 32768).to_string();
        }
        if data_type.contains("mediumint") {
            return (seed % 8388608).to_string();
        }
        if data_type.contains("int") || data_type.contains("serial") {
            let val = (seed % 100_000) as i64;
            return val.to_string();
        }
        // 浮点类型
        if data_type.contains("float") || data_type.contains("double")
            || data_type.contains("decimal") || data_type.contains("numeric")
            || data_type.contains("real") {
            let val = (seed % 100_000) as f64 / 100.0;
            return format!("{:.2}", val);
        }
        // 日期类型
        if data_type == "date" {
            let days = (seed % 365) as u32;
            return format!("'2026-{:02}-{:02}'", (days % 12) + 1, (days % 28) + 1);
        }
        // 日期时间类型
        if data_type.contains("datetime") || data_type.contains("timestamp") {
            let days = (seed % 365) as u32;
            let secs = (seed % 86400) as u32;
            return format!("'2026-{:02}-{:02} {:02}:{:02}:{:02}'",
                (days % 12) + 1, (days % 28) + 1,
                secs / 3600, (secs % 3600) / 60, secs % 60);
        }
        // 布尔类型
        if data_type.contains("bool") || data_type == "bit" {
            return if seed % 2 == 0 { "TRUE".to_string() } else { "FALSE".to_string() };
        }
        // JSON 类型
        if data_type.contains("json") {
            return "'{\"test\": true}'".to_string();
        }
        // UUID 类型
        if data_type.contains("uuid") {
            return format!("'test-{:08x}-{:04x}-{:04x}-{:04x}-{:012x}'",
                (seed >> 32) as u32, (seed >> 16) as u16, seed as u16,
                ((seed * 7) >> 16) as u16, seed.wrapping_mul(13));
        }
        // MongoDB ObjectId
        if data_type.contains("objectid") {
            return format!("{:024x}", seed);
        }
        // 默认：字符串，带 test_ 前缀，检查长度限制
        let safe_col_name = col_name.replace('\'', "");
        let value = format!("test_{}_{}", safe_col_name, seed % 100000);
        // 解析 varchar(n) / char(n) 的长度限制
        if let Some(max_len) = Self::parse_char_length(data_type) {
            let truncated = if value.len() > max_len { &value[..max_len] } else { &value };
            return format!("'{}'", truncated);
        }
        format!("'{}'", value)
    }

    /// 从 varchar(255) / char(10) 等类型字符串中解析长度限制
    pub(super) fn parse_char_length(data_type: &str) -> Option<usize> {
        let s = data_type.trim();
        if !(s.starts_with("varchar") || s.starts_with("char") || s.starts_with("varbinary") || s.starts_with("binary")) {
            return None;
        }
        let start = s.find('(')?;
        let end = s[start + 1..].find(')')? + start + 1;
        s[start + 1..end].parse::<usize>().ok()
    }

pub(super) fn make_seed(row_index: usize, col_name: &str) -> u64 {
        use std::collections::hash_map::DefaultHasher;
        use std::hash::{Hash, Hasher};
        let mut hasher = DefaultHasher::new();
        row_index.hash(&mut hasher);
        col_name.hash(&mut hasher);
        hasher.finish()
    }

pub(super) fn generate_range_value(min: &str, max: &str, data_type: &str, seed: u64, is_mongo: bool) -> String {
        let dt = data_type.to_lowercase();
        // 整数范围
        if dt.contains("int") || dt.contains("serial") {
            if let (Ok(lo), Ok(hi)) = (min.parse::<i64>(), max.parse::<i64>()) {
                if hi > lo {
                    let val = lo + (seed as i64).rem_euclid(hi - lo + 1);
                    return val.to_string();
                }
            }
        }
        // 浮点范围
        if dt.contains("float") || dt.contains("double")
            || dt.contains("decimal") || dt.contains("numeric")
            || dt.contains("real") {
            if let (Ok(lo), Ok(hi)) = (min.parse::<f64>(), max.parse::<f64>()) {
                if hi > lo {
                    let frac = (seed % 10000) as f64 / 10000.0;
                    let val = lo + frac * (hi - lo);
                    return format!("{:.2}", val);
                }
            }
        }
        // 非数值类型：回退到默认
        if is_mongo {
            format!("\"test_{}\"", seed % 100000)
        } else {
            format!("'test_{}'", seed % 100000)
        }
    }

    /// 从正则表达式生成匹配的字符串
    pub(super) fn generate_from_regex(pattern: &str, seed: u64) -> Option<String> {
        let hir = regex_syntax::Parser::new().parse(pattern).ok()?;
        let mut ctx = RegexGenCtx { seed, pos: 0 };
        gen_from_hir(&hir, &mut ctx)
    }

pub(super) fn constraint_summary(c: &ColumnConstraint) -> String {
        match c {
            ColumnConstraint::Range { min, max } => {
                tr!("范围: {} ~ {}", min, max).to_string()
            }
            ColumnConstraint::Enum(values) => {
                if values.len() <= 3 {
                    tr!("枚举: {}", values.join(", ")).to_string()
                } else {
                    tr!("枚举: {}...", values[..3].join(", ")).to_string()
                }
            }
            ColumnConstraint::Regex(pattern) => {
                tr!("正则: {}", pattern).to_string()
            }
        }
    }

    /// 从 MongoDB 集合中采样现有文档，推断字段类型
    pub(super) async fn sample_mongo_fields(
        services: &AppServices,
        table: &TableRef,
    ) -> Vec<(String, String)> {
        let cmd = format!("db.{}.find().limit(10)", table.table);
        let execution = QueryExecution {
            connection_id: table.connection_id.clone(),
            database: table.database.clone(),
            sql: cmd,
        };
        match services.execute_sql_no_history(execution).await {
            Ok(result) => {
                let mut field_types: Vec<(String, String)> = Vec::new();
                let has_data = !result.rows.is_empty();
                for col_name in &result.columns {
                    // 优先从 mongo_types 读取特殊 BSON 类型（按首行索引）
                    let special = if has_data {
                        result.mongo_types.get(&(0, col_name.clone()))
                    } else {
                        None
                    };
                    let type_str = if let Some(mv) = special {
                        match mv {
                            MongoValue::ObjectId => "objectid",
                            MongoValue::DateTime => "datetime",
                            MongoValue::Timestamp => "timestamp",
                            MongoValue::Binary => "binary",
                            MongoValue::Decimal128 => "number",
                            MongoValue::RegularExpression => "string",
                        }
                    } else if has_data {
                        // 常见 BSON 类型（Int32/Int64/Double/String/Boolean/Array/Document）不记入 mongo_types，
                        // 需要从首行文本值推断
                        match result.rows[0].get(col_name.as_str()) {
                            Some(QueryCellValue::Text(v)) if v == "true" || v == "false" => "boolean",
                            Some(QueryCellValue::Text(v))
                                if v.starts_with('[') && v.ends_with(']') =>
                            {
                                "array"
                            }
                            Some(QueryCellValue::Text(v)) => {
                                if v.parse::<f64>().is_ok() {
                                    "number"
                                } else {
                                    "string"
                                }
                            }
                            _ => "string",
                        }
                    } else {
                        "string"
                    };
                    field_types.push((col_name.clone(), type_str.to_string()));
                }
                if field_types.is_empty() {
                    field_types.push(("_id".to_string(), "objectid".to_string()));
                }
                field_types
            }
            Err(_) => vec![("_id".to_string(), "objectid".to_string())],
        }
    }

pub(super) fn generate_mongo_value(field_type: &str, row_index: usize, field_name: &str) -> String {
        use std::collections::hash_map::DefaultHasher;
        use std::hash::{Hash, Hasher};

        let mut hasher = DefaultHasher::new();
        row_index.hash(&mut hasher);
        field_name.hash(&mut hasher);
        let seed = hasher.finish();

        match field_type {
            "number" => (seed % 100_000).to_string(),
            "boolean" => if seed % 2 == 0 { "true".to_string() } else { "false".to_string() },
            "objectid" => format!("ObjectId(\"{:024x}\")", seed),
            "array" => "[\"test_item\"]".to_string(),
            "object" => "{\"test\": true}".to_string(),
            _ => format!("\"test_{}_{}\"", field_name, seed % 100_000),
        }
    }
}

impl DesktopApp {
pub(super) fn generate_constrained_value(
        constraint: &ColumnConstraint,
        data_type: &str,
        row_index: usize,
        col_name: &str,
        is_mongo: bool,
    ) -> String {
        let seed = Self::make_seed(row_index, col_name);
        match constraint {
            ColumnConstraint::Range { min, max } => {
                Self::generate_range_value(min, max, data_type, seed, is_mongo)
            }
            ColumnConstraint::Enum(values) => {
                if values.is_empty() {
                    return Self::generate_value_by_type(data_type, row_index, col_name);
                }
                let idx = seed as usize % values.len();
                let v = &values[idx];
                if is_mongo {
                    // MongoDB: 尝试转为数值，否则用字符串
                    if let Ok(n) = v.parse::<i64>() {
                        return n.to_string();
                    }
                    if let Ok(f) = v.parse::<f64>() {
                        return f.to_string();
                    }
                    format!("\"{}\"", v.replace('\\', "\\\\").replace('"', "\\\""))
                } else {
                    // SQL: 整数/浮点不加引号，其他加引号
                    if v.parse::<i64>().is_ok() || v.parse::<f64>().is_ok() {
                        v.clone()
                    } else {
                        format!("'{}'", v.replace('\'', "''"))
                    }
                }
            }
            ColumnConstraint::Regex(pattern) => {
                if let Some(generated) = Self::generate_from_regex(pattern, seed) {
                    // 检查 varchar/char 长度限制
                    let final_str = if let Some(max_len) = Self::parse_char_length(data_type) {
                        if generated.len() > max_len { &generated[..max_len] } else { &generated }
                    } else {
                        &generated
                    };
                    if is_mongo {
                        format!("\"{}\"", final_str.replace('\\', "\\\\").replace('"', "\\\""))
                    } else {
                        format!("'{}'", final_str.replace('\'', "''"))
                    }
                } else {
                    Self::generate_value_by_type(data_type, row_index, col_name)
                }
            }
        }
    }
}
