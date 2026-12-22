//! EXPLAIN 执行计划解析与树形渲染（MySQL / PostgreSQL / SQLite）。
//!
//! 从 app/mod.rs 拆出；`ExplainNode` / `ExplainViewMode` 供标签页状态使用。

use super::*;

#[derive(Clone, PartialEq)]
pub(super) enum ExplainViewMode {
    Tree,
    Table,
}

#[derive(Clone, Debug)]
pub(super) struct ExplainNode {
    operation: String,
    detail: String,
    cost: Option<String>,
    rows: Option<String>,
    width: Option<String>,
    actual_time: Option<String>,
    actual_rows: Option<String>,
    actual_loops: Option<String>,
    children: Vec<ExplainNode>,
}

pub(super) fn parse_explain_result(result: &QueryResult, kind: DatabaseKind) -> Vec<ExplainNode> {
    match kind {
        DatabaseKind::Postgres => parse_explain_postgres(result),
        DatabaseKind::MySql => parse_explain_mysql(result),
        DatabaseKind::MongoDb => Vec::new(),
        DatabaseKind::Sqlite => parse_explain_sqlite(result),
    }
}

pub(super) fn parse_explain_postgres(result: &QueryResult) -> Vec<ExplainNode> {
    // Postgres EXPLAIN (FORMAT JSON) returns a single column with JSON text
    let Some(first_row) = result.rows.first() else { return vec![] };
    let Some(first_col) = result.columns.first() else { return vec![] };
    let json_str = match first_row.get(first_col) {
        Some(QueryCellValue::Text(s)) => s.clone(),
        _ => return vec![],
    };
    // The JSON is an array with one element containing "Plan"
    let Ok(parsed) = serde_json::from_str::<serde_json::Value>(&json_str) else { return vec![] };
    let arr = match parsed.as_array() {
        Some(a) if !a.is_empty() => &a[0],
        _ => return vec![],
    };
    let plan = match arr.get("Plan") {
        Some(p) => p,
        None => return vec![],
    };
    vec![parse_pg_plan_node(plan)]
}

pub(super) fn parse_pg_plan_node(node: &serde_json::Value) -> ExplainNode {
    let operation = node.get("Node Type").and_then(|v| v.as_str()).unwrap_or(tr!("未知")).to_string();
    let mut detail_parts = Vec::new();
    if let Some(rel) = node.get("Relation Name").and_then(|v| v.as_str()) {
        detail_parts.push(tr!("在 {} 上", rel));
    }
    if let Some(idx) = node.get("Index Name").and_then(|v| v.as_str()) {
        detail_parts.push(tr!("使用 {}", idx));
    }
    if let Some(alias) = node.get("Alias").and_then(|v| v.as_str()) {
        if !detail_parts.is_empty() {
            detail_parts.push(format!("({})", alias));
        }
    }
    let detail = detail_parts.join(" ");

    let cost = match (node.get("Startup Cost"), node.get("Total Cost")) {
        (Some(s), Some(e)) => Some(format!("{}..{}", s, e)),
        _ => None,
    };
    let rows = node.get("Plan Rows").map(|v| v.to_string());
    let width = node.get("Plan Width").map(|v| v.to_string());
    let actual_time = match (node.get("Actual Startup Time"), node.get("Actual Total Time")) {
        (Some(s), Some(e)) => Some(format!("{}..{}", s, e)),
        _ => None,
    };
    let actual_rows = node.get("Actual Rows").map(|v| v.to_string());
    let actual_loops = node.get("Actual Loops").map(|v| v.to_string());

    let children = node.get("Plans")
        .and_then(|p| p.as_array())
        .map(|arr| arr.iter().map(parse_pg_plan_node).collect())
        .unwrap_or_default();

    ExplainNode { operation, detail, cost, rows, width, actual_time, actual_rows, actual_loops, children }
}

pub(super) fn parse_explain_mysql(result: &QueryResult) -> Vec<ExplainNode> {
    // 普通表格形式 EXPLAIN（id/select_type/table/type/key/rows/Extra...）
    if result
        .columns
        .iter()
        .any(|c| c.eq_ignore_ascii_case("select_type"))
        || result.columns.iter().any(|c| c.eq_ignore_ascii_case("table"))
    {
        let cell = |row: &BTreeMap<String, QueryCellValue>, name: &str| -> String {
            result
                .columns
                .iter()
                .find(|c| c.eq_ignore_ascii_case(name))
                .and_then(|c| row.get(c))
                .and_then(|v| v.as_text())
                .unwrap_or("")
                .to_string()
        };
        return result
            .rows
            .iter()
            .map(|row| {
                let select_type = cell(row, "select_type");
                let table = cell(row, "table");
                let access_type = cell(row, "type");
                let key = cell(row, "key");
                let possible_keys = cell(row, "possible_keys");
                let rows = cell(row, "rows");
                let filtered = cell(row, "filtered");
                let extra = cell(row, "Extra");
                let operation = if table.is_empty() {
                    if select_type.is_empty() { "EXPLAIN".to_string() } else { select_type.clone() }
                } else if access_type.is_empty() {
                    table.clone()
                } else {
                    format!("{table} ({access_type})")
                };
                let mut details: Vec<String> = Vec::new();
                if !select_type.is_empty() { details.push(format!("select_type={select_type}")); }
                if !key.is_empty() { details.push(format!("key={key}")); }
                if !possible_keys.is_empty() { details.push(format!("possible_keys={possible_keys}")); }
                if !filtered.is_empty() { details.push(format!("filtered={filtered}")); }
                if !extra.is_empty() { details.push(extra.clone()); }
                ExplainNode {
                    operation,
                    detail: details.join(" · "),
                    cost: None,
                    rows: (!rows.is_empty()).then_some(rows),
                    width: None,
                    actual_time: None,
                    actual_rows: None,
                    actual_loops: None,
                    children: Vec::new(),
                }
            })
            .collect();
    }
    // MySQL EXPLAIN TREE format: single column "EXPLAIN" with indented lines
    let Some(first_col) = result.columns.first().cloned() else { return vec![] };
    let lines: Vec<String> = result.rows.iter()
        .filter_map(|row| row.get(&first_col).and_then(|v| match v {
            QueryCellValue::Text(s) => Some(s.clone()),
            _ => None,
        }))
        .collect();
    if lines.is_empty() { return vec![] }

    let mut all_nodes: Vec<(usize, ExplainNode)> = Vec::new();
    for line in &lines {
        let trimmed = line.trim_end();
        if trimmed.is_empty() { continue; }
        // Find "-> " to determine depth
        let arrow_pos = trimmed.find("-> ");
        let (depth, content) = if let Some(pos) = arrow_pos {
            let indent = &trimmed[..pos];
            let depth = indent.len() / 4; // MySQL uses 4-space indent
            (depth, &trimmed[pos + 3..])
        } else {
            // First line might not have arrow
            (0, trimmed)
        };

        // Parse "Operation: detail (actual time=... rows=... loops=...)"
        let (operation, detail, actual_time, actual_rows, actual_loops) = parse_mysql_explain_line(content);
        all_nodes.push((depth, ExplainNode {
            operation,
            detail,
            cost: None,
            rows: None,
            width: None,
            actual_time,
            actual_rows,
            actual_loops,
            children: Vec::new(),
        }));
    }

    // Build tree from flat depth list
    build_tree_from_depth_list(&all_nodes)
}

pub(super) fn parse_explain_sqlite(result: &QueryResult) -> Vec<ExplainNode> {
    if !result.columns.iter().any(|c| c.eq_ignore_ascii_case("detail")) {
        return vec![];
    }
    let cell = |row: &BTreeMap<String, QueryCellValue>, name: &str| -> Option<String> {
        result
            .columns
            .iter()
            .find(|c| c.eq_ignore_ascii_case(name))
            .and_then(|c| row.get(c))
            .and_then(|v| v.as_text())
            .map(|text| text.to_string())
    };
    let mut nodes: Vec<(Option<i64>, Option<i64>, ExplainNode)> = Vec::new();
    for row in &result.rows {
        let detail = cell(row, "detail").unwrap_or_default();
        let id = cell(row, "id").and_then(|v| v.trim().parse::<i64>().ok());
        let parent = cell(row, "parent").and_then(|v| v.trim().parse::<i64>().ok());
        nodes.push((
            id,
            parent,
            ExplainNode {
                operation: detail,
                detail: String::new(),
                cost: None,
                rows: None,
                width: None,
                actual_time: None,
                actual_rows: None,
                actual_loops: None,
                children: Vec::new(),
            },
        ));
    }
    let mut id_to_index: HashMap<i64, usize> = HashMap::new();
    for (index, (id, _, _)) in nodes.iter().enumerate() {
        if let Some(id) = id {
            id_to_index.insert(*id, index);
        }
    }
    let mut children_of: Vec<Vec<usize>> = vec![Vec::new(); nodes.len()];
    let mut roots: Vec<usize> = Vec::new();
    for (index, (_, parent, _)) in nodes.iter().enumerate() {
        if let Some(parent_id) = parent
            && let Some(&parent_index) = id_to_index.get(parent_id)
            && parent_index != index
        {
            children_of[parent_index].push(index);
            continue;
        }
        roots.push(index);
    }
    fn build_sqlite_node(
        index: usize,
        nodes: &[(Option<i64>, Option<i64>, ExplainNode)],
        children_of: &[Vec<usize>],
        visiting: &mut [bool],
    ) -> ExplainNode {
        let mut node = nodes[index].2.clone();
        visiting[index] = true;
        for &child in &children_of[index] {
            if !visiting[child] {
                node.children.push(build_sqlite_node(child, nodes, children_of, visiting));
            }
        }
        visiting[index] = false;
        node
    }
    let mut visiting = vec![false; nodes.len()];
    roots
        .into_iter()
        .map(|index| build_sqlite_node(index, &nodes, &children_of, &mut visiting))
        .collect()
}

pub(super) fn extract_stat(text: &str, key: &str) -> Option<String> {
    let start = text.find(key)? + key.len();
    let rest = &text[start..];
    let end = rest.find(|c: char| c == ' ' || c == ')' || c == ',').unwrap_or(rest.len());
    Some(rest[..end].to_string())
}

pub(super) fn build_tree_from_depth_list(nodes: &[(usize, ExplainNode)]) -> Vec<ExplainNode> {
    if nodes.is_empty() { return vec![] }
    let mut root = ExplainNode {
        operation: "root".into(), detail: String::new(), cost: None, rows: None, width: None,
        actual_time: None, actual_rows: None, actual_loops: None, children: Vec::new(),
    };
    // Stack of (depth, parent_index in a flat vec)
    let mut flat: Vec<ExplainNode> = nodes.iter().map(|(_, n)| n.clone()).collect();
    let depths: Vec<usize> = nodes.iter().map(|(d, _)| *d).collect();

    // Build parent-child relationships
    let mut stack: Vec<usize> = Vec::new(); // indices into flat
    for i in 0..flat.len() {
        while let Some(&top) = stack.last() {
            if depths[top] >= depths[i] {
                stack.pop();
            } else {
                break;
            }
        }
        if let Some(&parent_idx) = stack.last() {
            let child = flat[i].clone();
            flat[parent_idx].children.push(child);
        } else {
            root.children.push(flat[i].clone());
        }
        stack.push(i);
    }
    root.children
}

pub(super) fn render_explain_tree(ui: &mut egui::Ui, nodes: &[ExplainNode], fonts: &ui_theme::FontSizes) {
    for node in nodes {
        render_explain_node(ui, node, 0, fonts);
    }
}

pub(super) fn render_explain_node(ui: &mut egui::Ui, node: &ExplainNode, depth: usize, fonts: &ui_theme::FontSizes) {
    let indent = (depth as f32) * 20.0;

    // Color-code by operation type
    let op_color = if node.operation.contains("Scan") || node.operation.contains("scan") {
        Color32::from_rgb(100, 149, 237) // cornflower blue
    } else if node.operation.contains("Sort") || node.operation.contains("sort") {
        Color32::from_rgb(255, 165, 0) // orange
    } else if node.operation.contains("Join") || node.operation.contains("join")
        || node.operation.contains("Nested") || node.operation.contains("Hash") && node.operation.contains("Join") {
        Color32::from_rgb(72, 199, 142) // green
    } else if node.operation.contains("Filter") || node.operation.contains("filter") {
        Color32::from_rgb(255, 215, 0) // gold
    } else {
        ui.style().visuals.text_color()
    };

    if node.children.is_empty() {
        // Leaf node
        ui.horizontal(|ui| {
            ui.add_space(indent);
            ui.label(RichText::new(&node.operation).color(op_color).strong().size(fonts.base));
            if !node.detail.is_empty() {
                ui.label(RichText::new(&node.detail).size(fonts.base));
            }
            render_explain_stats(ui, node);
        });
    } else {
        // Branch node: use collapsing header
        ui.horizontal(|ui| {
            ui.add_space(indent);
            let header_text = if node.detail.is_empty() {
                node.operation.clone()
            } else {
                format!("{} {}", node.operation, node.detail)
            };
            egui::CollapsingHeader::new(RichText::new(&header_text).color(op_color).strong().size(fonts.base))
                .default_open(depth < 2)
                .show(ui, |ui| {
                    render_explain_stats_row(ui, node);
                    for child in &node.children {
                        render_explain_node(ui, child, depth + 1, fonts);
                    }
                });
        });
    }
}

pub(super) fn render_explain_stats(ui: &mut egui::Ui, node: &ExplainNode) {
    let weak = ui.style().visuals.weak_text_color();
    if let Some(ref time) = node.actual_time {
        ui.label(RichText::new(format!("{}: {}ms", tr!("耗时"), time)).small().color(weak));
    }
    if let Some(ref rows) = node.actual_rows {
        ui.label(RichText::new(format!("{}: {}", tr!("行"), rows)).small().color(weak));
    }
    if let Some(ref cost) = node.cost {
        ui.label(RichText::new(format!("{}: {}", tr!("代价"), cost)).small().color(weak));
    }
}

pub(super) fn render_explain_stats_row(ui: &mut egui::Ui, node: &ExplainNode) {
    let weak = ui.style().visuals.weak_text_color();
    ui.horizontal(|ui| {
        ui.add_space(20.0);
        if let Some(ref time) = node.actual_time {
            ui.label(RichText::new(format!("⏱ {}ms", time)).small().color(weak));
        }
        if let Some(ref rows) = node.actual_rows {
            ui.label(RichText::new(format!("→ {} {}", rows, tr!("行"))).small().color(weak));
        }
        if let Some(ref loops) = node.actual_loops {
            if loops != "1" {
                ui.label(RichText::new(format!("×{}", loops)).small().color(weak));
            }
        }
        if let Some(ref cost) = node.cost {
            ui.label(RichText::new(format!("{}: {}", tr!("代价"), cost)).small().color(weak));
        }
        if let Some(ref width) = node.width {
            ui.label(RichText::new(format!("{}: {}", tr!("宽度"), width)).small().color(weak));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use core_domain::{QueryCellValue, QueryResult};
    use std::collections::BTreeMap;

    fn make_result(columns: &[&str], rows: &[&[&str]]) -> QueryResult {
        let mut result = QueryResult::empty("");
        result.message = None;
        result.columns = columns.iter().map(|c| c.to_string()).collect();
        result.rows = rows
            .iter()
            .map(|values| {
                let mut row = BTreeMap::new();
                for (column, value) in columns.iter().zip(values.iter()) {
                    row.insert((*column).to_string(), QueryCellValue::Text((*value).to_string()));
                }
                row
            })
            .collect();
        result
    }

    #[test]
    fn sqlite_query_plan_builds_tree() {
        let result = make_result(
            &["id", "parent", "notused", "detail"],
            &[
                &["0", "0", "0", "SCAN users"],
                &["1", "0", "0", "SEARCH orders USING INDEX idx_user"],
                &["2", "1", "0", "USE TEMP B-TREE FOR ORDER BY"],
            ],
        );
        let nodes = parse_explain_sqlite(&result);
        assert_eq!(nodes.len(), 1);
        assert_eq!(nodes[0].operation, "SCAN users");
        assert_eq!(nodes[0].children.len(), 1);
        assert_eq!(nodes[0].children[0].operation, "SEARCH orders USING INDEX idx_user");
        assert_eq!(nodes[0].children[0].children[0].operation, "USE TEMP B-TREE FOR ORDER BY");
    }

    #[test]
    fn mysql_tabular_explain_is_parsed() {
        let result = make_result(
            &["id", "select_type", "table", "type", "key", "rows", "Extra"],
            &[&["1", "SIMPLE", "users", "ALL", "NULL", "100", "Using where"]],
        );
        let nodes = parse_explain_mysql(&result);
        assert_eq!(nodes.len(), 1);
        assert_eq!(nodes[0].operation, "users (ALL)");
        assert_eq!(nodes[0].rows.as_deref(), Some("100"));
        assert!(nodes[0].detail.contains("Using where"));
    }
}
