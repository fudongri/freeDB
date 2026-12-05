//! 复制与导出：单元格/行/表格数据的剪贴板与 SQL/JSON/TSV 生成。

use super::*;
use super::sql_build::*;
use super::grid::*;
use i18n::tr;

impl DesktopApp {
    /// 表信息页 Cmd+C：复制选中行的表/视图/存储过程/函数名
    pub(super) fn copy_summary_selected_names(&mut self, ctx: &egui::Context) -> bool {
        let Some(WorkspaceTab::TableSummary(tab)) = self.tabs.get(self.active_tab) else {
            return false;
        };
        if tab.selected_indices.is_empty() {
            return false;
        }
        let items = match tab.filter {
            SummaryFilter::Tables | SummaryFilter::Views => &tab.table_summaries,
            SummaryFilter::Procedures | SummaryFilter::Functions => &tab.routine_summaries,
        };
        let mut names: Vec<String> = tab.selected_indices.iter()
            .filter_map(|&i| items.get(i))
            .map(|s| s.name.clone())
            .collect();
        if names.is_empty() {
            return false;
        }
        names.sort();
        let text = names.join("\n");
        ctx.copy_text(text.clone());
        self.status_message = tr!("已复制 {}", text);
        true
    }

    /// 将矩形选区的内容复制到剪贴板（TSV 格式）
    pub(super) fn copy_cells_to_clipboard(&mut self, ctx: &egui::Context) {
        let Some(tab) = self.tabs.get_mut(self.active_tab) else { return };
        match tab {
            WorkspaceTab::Query(query_tab) => {
                let Some(sel) = query_tab.result_selections.get(query_tab.selected_result_index) else { return };
                let (Some((ar, ac)), Some((cr, cc))) = (sel.cell_selection_anchor, sel.cell_selection_current) else { return };
                let (min_r, max_r) = (ar.min(cr), ar.max(cr));
                let (min_c, max_c) = (ac.min(cc), ac.max(cc));
                let Some(ref result) = query_tab.result else { return };
                let display_columns = if query_tab.column_order.is_empty() {
                    result.columns.clone()
                } else {
                    let all_set: std::collections::BTreeSet<&String> = result.columns.iter().collect();
                    let mut ordered: Vec<String> = query_tab.column_order
                        .iter()
                        .filter(|c| all_set.contains(c))
                        .cloned()
                        .collect();
                    for col in &result.columns {
                        if !query_tab.column_order.contains(col) {
                            ordered.push(col.clone());
                        }
                    }
                    ordered
                };
                let mut lines = Vec::new();
                for row_idx in min_r..=max_r {
                    let line: Vec<String> = (min_c..=max_c)
                        .map(|col_idx| {
                            display_columns.get(col_idx)
                                .and_then(|col| result.rows.get(row_idx).and_then(|row| row.get(col)))
                                .map(cell_text_for_copy)
                                .unwrap_or_default()
                        })
                        .collect();
                    lines.push(line.join("\t"));
                }
                let row_count = lines.len();
                let col_count = max_c - min_c + 1;
                ctx.copy_text(lines.join("\n"));
                self.status_message = tr!("已复制 {} 行, {} 列", row_count, col_count);
            }
            WorkspaceTab::Table(table_tab) => {
                let (Some((ar, ac)), Some((cr, cc))) = (table_tab.cell_selection_anchor, table_tab.cell_selection_current) else { return };
                let (min_r, max_r) = (ar.min(cr), ar.max(cr));
                let (min_c, max_c) = (ac.min(cc), ac.max(cc));
                let Some(ref preview) = table_tab.preview else { return };
                let columns = table_visible_columns(table_tab);
                let mut lines = Vec::new();
                for row_idx in min_r..=max_r {
                    let line: Vec<String> = (min_c..=max_c)
                        .map(|col_idx| {
                            columns.get(col_idx)
                                .and_then(|col| preview.rows.get(row_idx).and_then(|row| row.get(col)))
                                .map(cell_text_for_copy)
                                .unwrap_or_default()
                        })
                        .collect();
                    lines.push(line.join("\t"));
                }
                let row_count = lines.len();
                let col_count = max_c - min_c + 1;
                ctx.copy_text(lines.join("\n"));
                self.status_message = tr!("已复制 {} 行, {} 列", row_count, col_count);
            }
            _ => {}
        }
    }

pub(super) fn copy_selected_columns(&mut self, ctx: &egui::Context) {
        let Some(tab) = self.tabs.get_mut(self.active_tab) else {
            return;
        };

        match tab {
            WorkspaceTab::Query(query_tab) => {
                let idx = query_tab.selected_result_index;
                if idx >= query_tab.result_selections.len() { return; }
                let selected_columns = query_tab.result_selections[idx].selected_columns.clone();
                if selected_columns.is_empty() {
                    return;
                }
                let Some(ref result) = query_tab.result else { return };
                // 构建 display_columns（与渲染顺序一致）
                let display_columns: Vec<String> = if query_tab.column_order.is_empty() {
                    result.columns.clone()
                } else {
                    let all_set: std::collections::BTreeSet<&String> = result.columns.iter().collect();
                    let mut ordered: Vec<String> = query_tab.column_order
                        .iter()
                        .filter(|c| all_set.contains(c))
                        .cloned()
                        .collect();
                    for col in &result.columns {
                        if !query_tab.column_order.contains(col) {
                            ordered.push(col.clone());
                        }
                    }
                    ordered
                };
                // 用索引获取选中列，避免同名列歧义
                let mut sorted_indices: Vec<usize> = selected_columns.iter().copied().collect();
                sorted_indices.sort();
                let selected_cols: Vec<&String> = sorted_indices
                    .iter()
                    .filter_map(|&idx| display_columns.get(idx))
                    .collect();
                if selected_cols.is_empty() {
                    return;
                }
                let mut lines = Vec::with_capacity(result.rows.len());
                for row in &result.rows {
                    let line: Vec<String> = selected_cols
                        .iter()
                        .map(|col| {
                            row.get(*col)
                                .map(cell_text_for_copy)
                                .unwrap_or_default()
                        })
                        .collect();
                    lines.push(line.join("\t"));
                }
                let text = lines.join("\n");
                let col_count = selected_cols.len();
                let row_count = result.rows.len();
                ctx.copy_text(text);
                self.status_message = tr!("已复制 {} 列, {} 行", col_count, row_count);
                query_tab.current_selections_mut().selected_columns.clear();
                query_tab.current_selections_mut().column_selection_anchor = None;
            }
            WorkspaceTab::Table(table_tab) => {
                if table_tab.selected_columns.is_empty() {
                    return;
                }
                let Some(ref preview) = table_tab.preview else { return };
                let columns = table_visible_columns(table_tab);
                let mut sorted_indices: Vec<usize> = table_tab.selected_columns.iter().copied().collect();
                sorted_indices.sort();
                let selected_cols: Vec<&String> = sorted_indices
                    .iter()
                    .filter_map(|&idx| columns.get(idx))
                    .collect();
                if selected_cols.is_empty() {
                    return;
                }
                let mut lines = Vec::with_capacity(preview.rows.len());
                for row in &preview.rows {
                    let line: Vec<String> = selected_cols
                        .iter()
                        .map(|col| {
                            row.get(*col)
                                .map(cell_text_for_copy)
                                .unwrap_or_default()
                        })
                        .collect();
                    lines.push(line.join("\t"));
                }
                let text = lines.join("\n");
                let col_count = selected_cols.len();
                let row_count = preview.rows.len();
                ctx.copy_text(text);
                self.status_message = tr!("已复制 {} 列, {} 行", col_count, row_count);
                table_tab.selected_columns.clear();
                table_tab.column_selection_anchor = None;
            }
            WorkspaceTab::CreateTable(_) => {}
            WorkspaceTab::Dashboard => {}
            WorkspaceTab::SlowQuery(_) => {}
            WorkspaceTab::TableSummary(_) => {}
            WorkspaceTab::SchemaSummary(_) => {}
            WorkspaceTab::Routine(_) => {}
        }
    }

pub(super) fn copy_active_table_rows_as_insert(&mut self, ctx: &egui::Context, row_indices: &[usize], skip_primary_key: bool) {
        let Some((database_kind, table, definition, rows)) =
            self.active_table_row_contexts(row_indices)
        else {
            return;
        };
        let mut columns = definition
            .as_ref()
            .map(|item| item.columns.iter().map(|column| column.name.clone()).collect::<Vec<_>>())
            .filter(|columns| !columns.is_empty())
            .unwrap_or_else(|| rows.first().map(|row| row.keys().cloned().collect()).unwrap_or_default());
        if skip_primary_key {
            if let Some(def) = definition.as_ref() {
                let pk_cols: std::collections::HashSet<String> = def.columns.iter()
                    .filter(|c| c.primary_key)
                    .map(|c| c.name.clone())
                    .collect();
                columns.retain(|c| !pk_cols.contains(c));
            }
        }
        let text = if database_kind == DatabaseKind::MongoDb {
            let mongo_types = self.tabs.get(self.active_tab)
                .and_then(|tab| match tab {
                    WorkspaceTab::Table(t) => Some(&t.preview.as_ref()?.mongo_types),
                    _ => None,
                });
            build_mongo_insert_commands(&table, &columns, &rows, row_indices, mongo_types)
        } else {
            build_insert_sql_for_existing_rows(database_kind, &table, &columns, &rows)
        };
        ctx.copy_text(text);
        self.status_message = if database_kind == DatabaseKind::MongoDb {
            if row_indices.len() > 1 {
                tr!("已复制 {} 条记录的 insertMany 命令", row_indices.len())
            } else {
                tr!("已复制为 insertOne 命令").into()
            }
        } else if row_indices.len() > 1 {
            tr!("已复制 {} 条记录的 INSERT 语句", row_indices.len())
        } else {
            tr!("已复制为 INSERT 语句").into()
        };
    }

pub(super) fn copy_active_table_rows_as_update(&mut self, ctx: &egui::Context, row_indices: &[usize]) {
        let Some((database_kind, table, definition, rows)) =
            self.active_table_row_contexts(row_indices)
        else {
            return;
        };
        let has_primary_key = definition.as_ref().is_some_and(|item| {
            item.columns.iter().any(|column| column.primary_key)
        });
        if !has_primary_key {
            return;
        }
        let pk_cols: std::collections::HashSet<String> = definition
            .as_ref()
            .map(|def| {
                def.columns
                    .iter()
                    .filter(|c| c.primary_key)
                    .map(|c| c.name.clone())
                    .collect()
            })
            .unwrap_or_default();
        let set_columns = definition
            .as_ref()
            .map(|item| item.columns.iter().map(|column| column.name.clone()).collect::<Vec<_>>())
            .filter(|columns| !columns.is_empty())
            .unwrap_or_else(|| rows.first().map(|row| row.keys().cloned().collect()).unwrap_or_default())
            .into_iter()
            .filter(|column| !pk_cols.contains(column))
            .collect::<Vec<_>>();
        let text = if database_kind == DatabaseKind::MongoDb {
            let mongo_types = self.tabs.get(self.active_tab)
                .and_then(|tab| match tab {
                    WorkspaceTab::Table(t) => Some(&t.preview.as_ref()?.mongo_types),
                    _ => None,
                });
            build_mongo_update_commands(
                &table,
                &set_columns,
                &rows,
                row_indices,
                mongo_types,
                definition.as_ref(),
            )
        } else {
            build_update_sql_for_existing_rows(
                database_kind,
                &table,
                definition.as_ref(),
                &set_columns,
                &rows,
            )
        };
        let Some(text) = text else {
            return;
        };
        ctx.copy_text(text);
        self.status_message = if database_kind == DatabaseKind::MongoDb {
            if row_indices.len() > 1 {
                tr!("已复制 {} 条记录的 updateOne 命令", row_indices.len())
            } else {
                tr!("已复制为 updateOne 命令").into()
            }
        } else if row_indices.len() > 1 {
            tr!("已复制 {} 条记录的 UPDATE 语句", row_indices.len())
        } else {
            tr!("已复制为 UPDATE 语句").into()
        };
    }

pub(super) fn copy_active_table_rows_as_tsv(&mut self, ctx: &egui::Context, row_indices: &[usize], include_header: bool) {
        let Some((_database_kind, _table, definition, rows)) =
            self.active_table_row_contexts(row_indices)
        else {
            return;
        };
        let columns = definition
            .as_ref()
            .map(|item| item.columns.iter().map(|column| column.name.clone()).collect::<Vec<_>>())
            .filter(|cols| !cols.is_empty())
            .unwrap_or_else(|| rows.first().map(|row| row.keys().cloned().collect()).unwrap_or_default());
        let mut lines: Vec<String> = Vec::with_capacity(rows.len() + 1);
        if include_header {
            lines.push(columns.join("\t"));
        }
        for row in &rows {
            let line: Vec<String> = columns
                .iter()
                .map(|col| {
                    row.get(col)
                        .map(cell_text_for_copy)
                        .unwrap_or_default()
                })
                .collect();
            lines.push(line.join("\t"));
        }
        let text = lines.join("\n");
        ctx.copy_text(text);
        self.status_message = if row_indices.len() > 1 {
            tr!("已复制 {} 条记录", row_indices.len())
        } else {
            tr!("已复制数据").into()
        };
    }

pub(super) fn copy_active_table_rows_as_json(&mut self, ctx: &egui::Context, row_indices: &[usize]) {
        let Some((_database_kind, _table, definition, rows)) =
            self.active_table_row_contexts(row_indices)
        else {
            return;
        };
        let columns = definition
            .as_ref()
            .map(|item| item.columns.iter().map(|column| column.name.clone()).collect::<Vec<_>>())
            .filter(|cols| !cols.is_empty())
            .unwrap_or_else(|| rows.first().map(|row| row.keys().cloned().collect()).unwrap_or_default());
        let json_rows: Vec<serde_json::Value> = rows
            .iter()
            .map(|row| {
                let map: serde_json::Map<String, serde_json::Value> = columns
                    .iter()
                    .map(|col| {
                        let val = match row.get(col) {
                            Some(QueryCellValue::Text(s)) => serde_json::Value::String(s.clone()),
                            _ => serde_json::Value::Null,
                        };
                        (col.clone(), val)
                    })
                    .collect();
                serde_json::Value::Object(map)
            })
            .collect();
        let value = if json_rows.len() == 1 {
            json_rows.into_iter().next().unwrap()
        } else {
            serde_json::Value::Array(json_rows)
        };
        let text = serde_json::to_string_pretty(&value).unwrap_or_default();
        ctx.copy_text(text);
        self.status_message = if row_indices.len() > 1 {
            tr!("已复制 {} 条记录", row_indices.len())
        } else {
            tr!("已复制数据").into()
        };
    }
}

/// 复制为文本时如何表示单元格：NULL 为空串，二进制用 0x 十六进制。
fn cell_text_for_copy(value: &QueryCellValue) -> String {
    match value.as_text() {
        Some(text) => text.to_string(),
        None if value.is_null() => String::new(),
        None => value.display_text().into_owned(),
    }
}
