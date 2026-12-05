//! EXPLAIN 执行计划解析与树形渲染（MySQL / PostgreSQL）。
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
        DatabaseKind::Sqlite => Vec::new(),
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
    let operation = node.get("Node Type").and_then(|v| v.as_str()).unwrap_or("Unknown").to_string();
    let mut detail_parts = Vec::new();
    if let Some(rel) = node.get("Relation Name").and_then(|v| v.as_str()) {
        detail_parts.push(format!("on {}", rel));
    }
    if let Some(idx) = node.get("Index Name").and_then(|v| v.as_str()) {
        detail_parts.push(format!("using {}", idx));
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
        ui.label(RichText::new(format!("time: {}ms", time)).small().color(weak));
    }
    if let Some(ref rows) = node.actual_rows {
        ui.label(RichText::new(format!("rows: {}", rows)).small().color(weak));
    }
    if let Some(ref cost) = node.cost {
        ui.label(RichText::new(format!("cost: {}", cost)).small().color(weak));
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
            ui.label(RichText::new(format!("→ {} rows", rows)).small().color(weak));
        }
        if let Some(ref loops) = node.actual_loops {
            if loops != "1" {
                ui.label(RichText::new(format!("×{}", loops)).small().color(weak));
            }
        }
        if let Some(ref cost) = node.cost {
            ui.label(RichText::new(format!("cost: {}", cost)).small().color(weak));
        }
        if let Some(ref width) = node.width {
            ui.label(RichText::new(format!("w: {}", width)).small().color(weak));
        }
    });
}
