//! 标签页渲染：表汇总 / Schema 汇总 / 表页 / 查询页等大型 render 方法。
//!
//! 从 app/mod.rs 拆出；通过 `use super::*` 访问 DesktopApp 的状态与私有方法。

use super::*;
use super::sql_build::*;
use super::table_view::*;
use super::explain::*;
use super::style::*;
use super::grid::*;
use super::structure::*;
use super::query_editor::*;
use super::sidebar_panels::*;
use super::ai::{AiToolContext, ai_tool_executor};
use i18n::tr;

impl DesktopApp {
pub(super) fn render_schema_summary_tab(
        ui: &mut egui::Ui,
        tab: &mut SchemaSummaryTabState,
        _colors: &ui_theme::ThemeColors,
        fonts: &ui_theme::FontSizes,
    ) -> TabUiAction {
        let palette = mac_ui_palette_from_ui(ui);
        let mut action = TabUiAction::None;

        // 列定义：模式名、拥有者、表数量
        let cols: Vec<(&str, f32, bool)> = vec![
            (tr!("模式名"), 200.0, false),
            (tr!("拥有者"), 160.0, false),
            (tr!("表数量"), 60.0, false),
        ];

        // 过滤/排序缓存
        let filter_changed = tab.search_filter != tab.cached_filter;
        let sort_changed = tab.sort_column != tab.cached_sort_col || tab.sort_ascending != tab.cached_sort_asc;
        let data_changed = tab.schemas.len() != tab.cached_data_len;
        if filter_changed || sort_changed || data_changed {
            let filtered: Vec<usize> = if tab.search_filter.is_empty() {
                (0..tab.schemas.len()).collect()
            } else {
                let q = tab.search_filter.to_lowercase();
                tab.schemas.iter().enumerate()
                    .filter(|(_, s)| s.name.to_lowercase().contains(&q))
                    .map(|(i, _)| i)
                    .collect()
            };

            let mut sorted = filtered;
            if let Some(sort_col) = tab.sort_column {
                sorted.sort_by(|&a, &b| {
                    let sa = &tab.schemas[a];
                    let sb = &tab.schemas[b];
                    let (va, vb): (String, String) = match sort_col {
                        0 => (sa.name.clone(), sb.name.clone()),
                        1 => (sa.owner.clone().unwrap_or_default(), sb.owner.clone().unwrap_or_default()),
                        2 => {
                            let ord = sa.table_count.cmp(&sb.table_count);
                            return if tab.sort_ascending { ord } else { ord.reverse() };
                        }
                        _ => (sa.name.clone(), sb.name.clone()),
                    };
                    let ord = va.cmp(&vb);
                    if tab.sort_ascending { ord } else { ord.reverse() }
                });
            } else {
                sorted.sort_by(|&a, &b| tab.schemas[a].name.cmp(&tab.schemas[b].name));
            }
            tab.cached_sorted_indices = sorted;
            tab.cached_filter = tab.search_filter.clone();
            tab.cached_sort_col = tab.sort_column;
            tab.cached_sort_asc = tab.sort_ascending;
            tab.cached_data_len = tab.schemas.len();
        }
        let sorted_indices = tab.cached_sorted_indices.clone();

        let total = tab.schemas.len();
        let selected_count = tab.selected_indices.len();

        StripBuilder::new(ui)
            .size(Size::exact(38.0))
            .size(Size::remainder())
            .size(Size::exact(26.0))
            .vertical(|mut strip| {
                // 工具栏
                strip.cell(|ui| {
                    egui::Frame::new()
                        .fill(palette.toolbar_bg)
                        .stroke(Stroke::NONE)
                        .inner_margin(egui::Margin::symmetric(10, 6))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                if locate_icon_button(ui, palette.text)
                                    .on_hover_text(tr!("在侧边栏定位"))
                                    .clicked()
                                {
                                    action = TabUiAction::LocateInSidebar {
                                        connection_id: tab.connection_id.clone(),
                                        db_kind: tab.database_kind,
                                        database: Some(tab.database.clone()),
                                        schema: None,
                                        table_name: None,
                                    };
                                }
                                ui.label(RichText::new(tab.title.as_str()).strong().color(palette.text));
                                ui.separator();
                                let search_frame = egui::Frame::new()
                                    .fill(palette.search_bg)
                                    .stroke(egui::Stroke::new(1.0, palette.table_grid))
                                    .corner_radius(palette.radius_lg)
                                    .inner_margin(egui::Margin::symmetric(8, 4));
                                search_frame.show(ui, |ui| {
                                    ui.add(
                                        egui::TextEdit::singleline(&mut tab.search_filter)
                                            .font(egui::TextStyle::Small)
                                            .desired_width(200.0)
                                            .frame(false)
                                            .hint_text(tr!("搜索模式名...")),
                                    );
                                });
                                if selected_count > 0 {
                                    ui.separator();
                                    ui.label(RichText::new(tr!("已选 {} 个", selected_count)).size(fonts.sm).color(palette.weak_text));
                                }
                            });
                        });
                });

                // 内容区
                strip.cell(|ui| {
                    egui::Frame::new()
                        .fill(palette.card_bg)
                        .stroke(Stroke::NONE)
                        .inner_margin(egui::Margin::symmetric(8, 8))
                        .show(ui, |ui| {
                            // 点击列表内容区外（工具栏/搜索框/状态栏等）→ 清除多选行
                            let content_region = ui.available_rect_before_wrap();
                            let click_outside_list = ui.input(|i| {
                                i.pointer.button_clicked(egui::PointerButton::Primary)
                                    && i.pointer
                                        .latest_pos()
                                        .is_some_and(|p| !content_region.contains(p))
                            });
                            if click_outside_list {
                                tab.selected_indices.clear();
                            }
                            if tab.loading {
                                ui.vertical_centered(|ui| {
                                    ui.add_space(80.0);
                                    ui.add(egui::Spinner::new().size(fonts.spinner_size));
                                    ui.add_space(12.0);
                                    ui.label(RichText::new(tr!("加载中...")).color(palette.weak_text));
                                });
                                return;
                            }

                            if tab.schemas.is_empty() {
                                ui.vertical_centered(|ui| {
                                    ui.add_space(60.0);
                                    ui.label(RichText::new(tr!("暂无数据")).color(palette.weak_text));
                                });
                                return;
                            }

                            egui::ScrollArea::horizontal()
                                .id_salt(format!("ss-hscroll-{}", tab.id))
                                .auto_shrink([false, false])
                                .scroll_source(egui::scroll_area::ScrollSource { drag: false, ..Default::default() })
                                .show(ui, |ui| {
                                    ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
                                    let grid_h = subtle_grid_color(palette.table_grid, 30);
                                    let grid_v = Color32::TRANSPARENT;

                                    if tab.col_widths.len() != cols.len() {
                                        tab.col_widths = cols.iter().map(|c| c.1).collect();
                                    }

                                    let header_painter = ui.painter().clone();
                                    let header_y_start = ui.cursor().top();
                                    let mut column_right_edges: Vec<f32> = vec![];
                                    let mut is_hovering_header = false;
                                    let mut hovered_header_col_idx: Option<usize> = None;

                                    let mut table = egui_extras::TableBuilder::new(ui)
                                        .vscroll(true)
                                        .striped(true)
                                        .resizable(false)
                                        .drag_to_scroll(false)
                                        .cell_layout(egui::Layout::left_to_right(egui::Align::Center));

                                    let col_count = tab.col_widths.len();
                                    for (i, w) in tab.col_widths.iter().enumerate() {
                                        if i + 1 == col_count {
                                            table = table.column(egui_extras::Column::remainder().at_least(w.max(72.0)).clip(true));
                                        } else {
                                            table = table.column(egui_extras::Column::initial(*w).at_least(72.0).clip(true));
                                        }
                                    }

                                    let mut local_widths = std::mem::take(&mut tab.col_widths);
                                    let mut local_resize = tab.resize_drag.take();

                                    table
                                        .header(30.0, |mut header| {
                                            for (col_idx, &(title, _, _is_numeric)) in cols.iter().enumerate() {
                                                header.col(|ui| {
                                                    let sort_state = if tab.sort_column == Some(col_idx) {
                                                        Some(!tab.sort_ascending)
                                                    } else {
                                                        None
                                                    };
                                                    let (sort_choice, _, _, _) = table_header_cell(
                                                        ui, &palette, title, true, sort_state, false, false, None, false, false,
                                                    );
                                                    match sort_choice {
                                                        Some(TableHeaderSortChoice::Ascending) => {
                                                            tab.sort_column = Some(col_idx);
                                                            tab.sort_ascending = true;
                                                        }
                                                        Some(TableHeaderSortChoice::Descending) => {
                                                            tab.sort_column = Some(col_idx);
                                                            tab.sort_ascending = false;
                                                        }
                                                        Some(TableHeaderSortChoice::Clear) => {
                                                            tab.sort_column = None;
                                                        }
                                                        None => {}
                                                    }

                                                    // 列宽拖拽调整手柄
                                                    let cell_rect = ui.max_rect();
                                                    column_right_edges.push(cell_rect.right() - 1.0);
                                                    if ui.input(|i| i.pointer.hover_pos()).map_or(false, |p| cell_rect.contains(p)) {
                                                        is_hovering_header = true;
                                                        hovered_header_col_idx = Some(col_idx);
                                                    }
                                                    let resize_handle_x = cell_rect.right() - 3.0;
                                                    let resize_handle_rect = egui::Rect::from_min_max(
                                                        egui::pos2(resize_handle_x, cell_rect.top()),
                                                        cell_rect.right_bottom(),
                                                    );
                                                    let pointer_pos = ui.input(|i| i.pointer.latest_pos());
                                                    let on_handle = pointer_pos.map_or(false, |p| resize_handle_rect.contains(p));
                                                    let pointer_down = ui.input(|i| i.pointer.primary_down());
                                                    let just_pressed = ui.input(|i| i.pointer.primary_pressed());
                                                    let is_resizing = local_resize.as_ref().map_or(false, |&(rc, _)| rc == col_idx);
                                                    if on_handle || is_resizing {
                                                        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeColumn);
                                                    }
                                                    if on_handle && just_pressed {
                                                        local_resize = Some((col_idx, pointer_pos.unwrap().x));
                                                    }
                                                    if let Some((rc, start_x)) = local_resize {
                                                        if rc == col_idx && pointer_down {
                                                            if let Some(pos) = pointer_pos {
                                                                let delta = pos.x - start_x;
                                                                if col_idx < local_widths.len() {
                                                                    local_widths[col_idx] = (local_widths[col_idx] + delta).max(72.0);
                                                                    local_resize = Some((col_idx, pos.x));
                                                                    ui.ctx().request_repaint();
                                                                }
                                                            }
                                                        }
                                                    }
                                                });
                                            }
                                        })
                                        .body(|mut body| {
                                            for &ri in &sorted_indices {
                                                let schema = &tab.schemas[ri];
                                                let row_selected = tab.selected_indices.contains(&ri);
                                                let fill = if row_selected {
                                                    blend_color(palette.selection_bg, palette.card_bg, 0.18)
                                                } else {
                                                    palette.card_bg
                                                };

                                                body.row(28.0, |mut row| {
                                                    // 模式名
                                                    row.col(|ui| {
                                                        let rect = ui.max_rect();
                                                        let response = ui.allocate_rect(rect, egui::Sense::click());
                                                        paint_table_grid_lines(ui, rect, grid_v, grid_h);
                                                        let cell_fill = if row_selected {
                                                            fill
                                                        } else if ri % 2 == 1 {
                                                            palette.table_alt_bg
                                                        } else {
                                                            fill
                                                        };
                                                        ui.painter().rect_filled(rect, 0.0, cell_fill);
                                                        let content_rect = rect.shrink2(egui::vec2(4.0, 1.0));
                                                        ui.painter().text(
                                                            content_rect.left_center(),
                                                            egui::Align2::LEFT_CENTER,
                                                            &schema.name,
                                                            egui::FontId::new(fonts.md, egui::FontFamily::Proportional),
                                                            palette.text,
                                                        );
                                                        let modifiers = ui.ctx().input(|i| i.modifiers);
                                                        if response.double_clicked() {
                                                            tab.pending_actions.push(SchemaContextAction::OpenTableSummary {
                                                                connection_id: tab.connection_id.clone(),
                                                                database: tab.database.clone(),
                                                                schema: schema.name.clone(),
                                                                db_label: schema.name.clone(),
                                                            });
                                                        } else if response.clicked() {
                                                            if modifiers.shift {
                                                                tab.selected_indices.insert(ri);
                                                            } else if modifiers.ctrl || modifiers.command {
                                                                if row_selected {
                                                                    tab.selected_indices.remove(&ri);
                                                                } else {
                                                                    tab.selected_indices.insert(ri);
                                                                }
                                                            } else {
                                                                tab.selected_indices.clear();
                                                                tab.selected_indices.insert(ri);
                                                            }
                                                        }
                                                        response.context_menu(|ui| {
                                                            ctx_menu_style(ui);
                                                            if ui.button(tr!("查看表信息")).clicked() {
                                                                tab.pending_actions.push(SchemaContextAction::OpenTableSummary {
                                                                    connection_id: tab.connection_id.clone(),
                                                                    database: tab.database.clone(),
                                                                    schema: schema.name.clone(),
                                                                    db_label: schema.name.clone(),
                                                                });
                                                                ui.close();
                                                            }
                                                        });
                                                    });

                                                    // 拥有者
                                                    row.col(|ui| {
                                                        let rect = ui.max_rect();
                                                        let response = ui.allocate_rect(rect, egui::Sense::click());
                                                        paint_table_grid_lines(ui, rect, grid_v, grid_h);
                                                        let cell_fill = if row_selected {
                                                            fill
                                                        } else if ri % 2 == 1 {
                                                            palette.table_alt_bg
                                                        } else {
                                                            fill
                                                        };
                                                        ui.painter().rect_filled(rect, 0.0, cell_fill);
                                                        let content_rect = rect.shrink2(egui::vec2(4.0, 1.0));
                                                        let owner = schema.owner.as_deref().unwrap_or("");
                                                        ui.painter().text(
                                                            content_rect.left_center(),
                                                            egui::Align2::LEFT_CENTER,
                                                            owner,
                                                            egui::FontId::new(fonts.md, egui::FontFamily::Proportional),
                                                            palette.text,
                                                        );
                                                        let modifiers = ui.ctx().input(|i| i.modifiers);
                                                        if response.double_clicked() {
                                                            tab.pending_actions.push(SchemaContextAction::OpenTableSummary {
                                                                connection_id: tab.connection_id.clone(),
                                                                database: tab.database.clone(),
                                                                schema: schema.name.clone(),
                                                                db_label: schema.name.clone(),
                                                            });
                                                        } else if response.clicked() {
                                                            if modifiers.shift {
                                                                tab.selected_indices.insert(ri);
                                                            } else if modifiers.ctrl || modifiers.command {
                                                                if row_selected {
                                                                    tab.selected_indices.remove(&ri);
                                                                } else {
                                                                    tab.selected_indices.insert(ri);
                                                                }
                                                            } else {
                                                                tab.selected_indices.clear();
                                                                tab.selected_indices.insert(ri);
                                                            }
                                                        }
                                                    });

                                                    // 表数量
                                                    row.col(|ui| {
                                                        let rect = ui.max_rect();
                                                        let response = ui.allocate_rect(rect, egui::Sense::click());
                                                        paint_table_grid_lines(ui, rect, grid_v, grid_h);
                                                        let cell_fill = if row_selected {
                                                            fill
                                                        } else if ri % 2 == 1 {
                                                            palette.table_alt_bg
                                                        } else {
                                                            fill
                                                        };
                                                        ui.painter().rect_filled(rect, 0.0, cell_fill);
                                                        let content_rect = rect.shrink2(egui::vec2(4.0, 1.0));
                                                        ui.painter().text(
                                                            content_rect.left_center(),
                                                            egui::Align2::LEFT_CENTER,
                                                            &schema.table_count.to_string(),
                                                            egui::FontId::new(fonts.md, egui::FontFamily::Monospace),
                                                            palette.text,
                                                        );
                                                        let modifiers = ui.ctx().input(|i| i.modifiers);
                                                        if response.double_clicked() {
                                                            tab.pending_actions.push(SchemaContextAction::OpenTableSummary {
                                                                connection_id: tab.connection_id.clone(),
                                                                database: tab.database.clone(),
                                                                schema: schema.name.clone(),
                                                                db_label: schema.name.clone(),
                                                            });
                                                        } else if response.clicked() {
                                                            if modifiers.shift {
                                                                tab.selected_indices.insert(ri);
                                                            } else if modifiers.ctrl || modifiers.command {
                                                                if row_selected {
                                                                    tab.selected_indices.remove(&ri);
                                                                } else {
                                                                    tab.selected_indices.insert(ri);
                                                                }
                                                            } else {
                                                                tab.selected_indices.clear();
                                                                tab.selected_indices.insert(ri);
                                                            }
                                                        }
                                                    });
                                                });
                                            }
                                        });

                                    tab.col_widths = local_widths;
                                    tab.resize_drag = if local_resize.is_some() && !ui.input(|i| i.pointer.primary_down()) {
                                        None
                                    } else {
                                        local_resize
                                    };
                                    // 表头悬停时绘制列边界指示线
                                    if is_hovering_header && !column_right_edges.is_empty() {
                                        let header_y_range = egui::Rangef::new(header_y_start, header_y_start + 30.0);
                                        if let Some(idx) = hovered_header_col_idx {
                                            if idx < column_right_edges.len() {
                                                header_painter.vline(column_right_edges[idx], header_y_range, Stroke::new(1.0, palette.accent_button_stroke));
                                            }
                                            if idx > 0 && idx - 1 < column_right_edges.len() {
                                                header_painter.vline(column_right_edges[idx - 1], header_y_range, Stroke::new(1.0, palette.accent_button_stroke));
                                            }
                                        }
                                    }
                                });
                        });
                });

                // 状态栏
                strip.cell(|ui| {
                    egui::Frame::new()
                        .fill(palette.toolbar_bg)
                        .stroke(Stroke::NONE)
                        .inner_margin(egui::Margin::symmetric(10, 4))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new(tr!("共 {} 个模式", total))
                                        .size(fonts.sm)
                                        .color(palette.weak_text),
                                );
                            });
                        });
                });
            });

        action
    }

pub(super) fn render_query_tab(
        ui: &mut egui::Ui,
        tab: &mut QueryTabState,
        connections: &[ConnectionProfile],
        database_cache: &HashMap<String, Vec<String>>,
        services: &AppServices,
        schema_cache: &SchemaCache,
        autocomplete_usage: &mut AutocompleteUsageMemory,
        loading_autocomplete_columns: &HashSet<String>,
        pending_query_batch_save: bool,
        colors: &ui_theme::ThemeColors,
        fonts: &ui_theme::FontSizes,
        ai_model_store: &AiModelStore,
        runtime: &Runtime,
    ) -> TabUiAction {
        let mut action = TabUiAction::None;
        let chrome = mac_ui_palette_from_ui(ui);
        let selected_connection_label = tab
            .connection_id
            .as_ref()
            .and_then(|id| connections.iter().find(|item| &item.id == id))
            .map(|item| item.name.clone())
            .unwrap_or_else(|| tr!("请选择连接").into());
        let tab_db_kind = tab.connection_id.as_deref()
            .and_then(|cid| connections.iter().find(|c| c.id == cid).map(|c| c.kind));
        let has_bottom_data = tab.result.is_some() || tab.error.is_some() || tab.last_executed_sql.is_some()
            || matches!(tab.active_bottom_tab, QueryBottomTab::History | QueryBottomTab::Messages | QueryBottomTab::ExplainPlan | QueryBottomTab::AiChat);
        // 关闭后底部面板（含折叠条）整体不渲染
        let has_result = has_bottom_data && !tab.bottom_panel_collapsed && !tab.bottom_panel_closed;
        let has_result_data = has_bottom_data && !tab.bottom_panel_closed;
        // 首次打开编辑器高度取默认值
        let editor_height = tab.editor_height.unwrap_or(200.0);
        // 底部面板开合/高度变化后，重新把已保存查询树定位到当前条目，
        // 避免选中的保存查询被挤出可视区；拖拽过程中不重复触发，松手后补一次。
        let layout_signature = (
            has_result,
            tab.bottom_panel_collapsed,
            tab.bottom_panel_closed,
            editor_height.to_bits(),
        );
        let pointer_down = ui.input(|input| input.pointer.any_down());
        if let Some(previous) = tab.saved_query_layout_snapshot {
            if !pointer_down && previous != layout_signature {
                tab.saved_query_layout_snapshot = Some(layout_signature);
                if tab.saved_queries_panel_visible {
                    request_saved_query_locate(tab);
                }
            }
        } else if !pointer_down {
            // 首帧只记录基线，不主动滚动
            tab.saved_query_layout_snapshot = Some(layout_signature);
        }
        let mut query_batch_dialog_open = pending_query_batch_save;
        let mut strip_builder = StripBuilder::new(ui)
            .size(Size::exact(90.0));
        if has_result {
            strip_builder = strip_builder
                .size(Size::exact(editor_height + 12.0))
                .size(Size::exact(14.0))
                .size(Size::remainder());
        } else if has_result_data && tab.bottom_panel_collapsed {
            // 折叠状态：编辑器占剩余空间，底部留28px折叠条
            strip_builder = strip_builder
                .size(Size::remainder())
                .size(Size::exact(28.0));
        } else {
            strip_builder = strip_builder.size(Size::remainder());
        }
        strip_builder.vertical(|mut strip| {
                strip.cell(|ui| {
                    egui::Frame::new()
                        .fill(chrome.toolbar_bg)
                        .stroke(Stroke::NONE)
                        .corner_radius(chrome.radius_sm)
                        .inner_margin(egui::Margin { left: 14, right: 14, top: 5, bottom: 10 })
                        .show(ui, |ui| {
                            ui.spacing_mut().item_spacing = egui::vec2(8.0, 0.0);
                            // 第一行：执行按钮
                            ui.horizontal(|ui| {
                                let is_executing = tab.cancel_flag.is_some();
                                let exec_all_enabled = !is_executing;
                                let exec_sel_enabled = !is_executing;

                                let exec_kind = if is_executing { subtle_button_style(colors, fonts.md) } else { accent_muted_button_style(colors, fonts.md) };

                                if exec_all_enabled {
                                    if query_toolbar_button(ui, tr!("执行全部"), exec_kind)
                                        .on_hover_text(tr!("执行全部 ({}+R)", MOD_KEY))
                                        .clicked()
                                    {
                                        action = TabUiAction::ExecuteQuery(ExecuteMode::Whole);
                                    }
                                } else {
                                    query_toolbar_button(ui, tr!("执行全部"), exec_kind);
                                }
                                if exec_sel_enabled {
                                    if query_toolbar_button(ui, tr!("执行选中语句"), exec_kind)
                                        .on_hover_text(tr!("执行选中语句 ({}+R)", MOD_KEY))
                                        .clicked()
                                    {
                                        let selected = tab.cursor_range
                                            .and_then(|r| if !r.is_empty() { Some(r.slice_str(&tab.sql).to_string()) } else { None });
                                        action = TabUiAction::ExecuteQuery(ExecuteMode::Selection(selected));
                                    }
                                } else {
                                    query_toolbar_button(ui, tr!("执行选中语句"), exec_kind);
                                }
                                // 停止按钮：执行中显示
                                if is_executing {
                                    if query_toolbar_button(ui, tr!("停止"), danger_button_style(colors, fonts.md)).clicked() {
                                        action = TabUiAction::StopExecution;
                                    }
                                }
                                if query_toolbar_button(ui, tr!("历史"), subtle_button_style(colors, fonts.md)).clicked()
                                {
                                    // 历史面板统一展示所有连接的历史
                                    tab.history = load_all_query_history(&services);
                                    tab.active_bottom_tab = QueryBottomTab::History;
                                    // 如果底部面板被隐藏，重置编辑器高度
                                    if tab.editor_height.is_some() && tab.editor_height.unwrap() > 300.0 {
                                        tab.editor_height = Some(200.0);
                                    }
                                    // 如果底部面板折叠，展开它
                                    tab.bottom_panel_collapsed = false;
                                    tab.bottom_panel_closed = false;
                                }
                                if tab.bottom_panel_closed
                                    && query_toolbar_button(ui, tr!("结果面板"), subtle_button_style(colors, fonts.md))
                                        .on_hover_text(tr!("重新打开查询结果面板"))
                                        .clicked()
                                {
                                    tab.bottom_panel_closed = false;
                                    tab.bottom_panel_collapsed = false;
                                }
                                if query_toolbar_button(ui, tr!("保存查询"), subtle_button_style(colors, fonts.md))
                                    .on_hover_text(tr!("保存查询 ({}+S)", MOD_KEY))
                                    .clicked()
                                {
                                    if let Some(connection_id) = tab.connection_id.clone() {
                                        if tab.selected_saved_query_id.is_some() {
                                            action = TabUiAction::UpdateSelectedSavedQuery(connection_id);
                                        } else {
                                            action = TabUiAction::OpenSaveQueryDialog(connection_id);
                                        }
                                    } else {
                                        action = TabUiAction::ShowStatusError(tr!("请先选择一个连接后再保存查询").into());
                                    }
                                }
                                if query_toolbar_button(ui, tr!("美化"), subtle_button_style(colors, fonts.md)).clicked() {
                                    let conn_id = tab.connection_id.as_deref();
                                    let db_kind = conn_id.and_then(|cid|
                                        connections.iter().find(|c| c.id == cid).map(|c| c.kind)
                                    );
                                    let previous = tab.sql.clone();
                                    let formatted = if db_kind == Some(DatabaseKind::MongoDb) {
                                        format_mongo_command(&previous)
                                    } else {
                                        simple_format_sql(&previous)
                                    };
                                    if formatted != previous {
                                        // 美化是程序化替换文本，需要手动补一个撤销点
                                        push_query_editor_undo(ui.ctx(), &tab.id, &previous);
                                        tab.sql = formatted;
                                    }
                                }
                                // EXPLAIN 按钮（放在格式化后面）
                                if !is_executing {
                                    if query_toolbar_button(ui, tr!("解释"), subtle_button_style(colors, fonts.md))
                                        .on_hover_text(tr!("EXPLAIN 执行计划")).clicked()
                                    {
                                        let selected = tab.cursor_range
                                            .and_then(|r| if !r.is_empty() { Some(r.slice_str(&tab.sql).to_string()) } else { None });
                                        // 未选中 SQL 时执行全部
                                        action = TabUiAction::ExplainQuery(match selected {
                                            Some(s) if !s.trim().is_empty() => ExecuteMode::Selection(Some(s)),
                                            _ => ExecuteMode::Whole,
                                        });
                                    }
                                }
                                // AI 助手下拉按钮
                                let ai_items: Vec<&str> = vec![
                                    tr!("AI 助手面板"),
                                    tr!("数据质量检查"),
                                    tr!("数据分析"),
                                    tr!("AI 设置..."),
                                ];
                                let ai_item_refs: Vec<(&str, bool)> = ai_items.iter().map(|s| (*s, false)).collect();
                                let btn = ui.add(
                                    egui::Button::new(egui::RichText::new("").size(chrome.fonts.md))
                                        .fill(Color32::TRANSPARENT)
                                        .stroke(Stroke::NONE)
                                        .corner_radius(chrome.radius_lg)
                                        .min_size(Vec2::new(36.0, 26.0)),
                                );
                                let icon_size = egui::vec2(16.0, 16.0);
                                let icon_color = if btn.hovered() { chrome.text } else { chrome.weak_text };
                                egui::Image::new(egui::include_image!("../../assets/svg/ai-assistant.svg"))
                                    .fit_to_exact_size(icon_size)
                                    .tint(icon_color)
                                    .paint_at(ui, egui::Rect::from_min_size(btn.rect.min + egui::vec2(3.0, 5.0), icon_size));
                                ui.painter().text(
                                    btn.rect.right_top() + egui::vec2(-10.0, 5.5),
                                    egui::Align2::RIGHT_TOP,
                                    "▾",
                                    egui::FontId::proportional(chrome.fonts.md),
                                    icon_color,
                                );
                                if btn.hovered() {
                                    ui.painter().rect_filled(btn.rect, chrome.radius_lg, chrome.secondary_button_stroke.linear_multiply(0.15));
                                }
                                let ai_menu_id = egui::Id::new("ai_menu").with(&tab.id);
                                let is_open = ui.data_mut(|d| d.get_temp::<bool>(ai_menu_id).unwrap_or(false));
                                if btn.clicked() {
                                    ui.data_mut(|d| d.insert_temp(ai_menu_id, !is_open));
                                }
                                if is_open && ui.input(|i| i.pointer.any_released()) && !btn.hovered() {
                                    let popup_rect = ui.data_mut(|d| d.get_temp::<egui::Rect>(ai_menu_id.with("rect")));
                                    if let Some(rect) = popup_rect {
                                        if !rect.contains(ui.input(|i| i.pointer.interact_pos().unwrap_or_default())) {
                                            ui.data_mut(|d| d.insert_temp(ai_menu_id, false));
                                        }
                                    }
                                }
                                let open = ui.data_mut(|d| d.get_temp::<bool>(ai_menu_id).unwrap_or(false));
                                if open {
                                    let below = btn.rect.left_bottom() + egui::vec2(0.0, 4.0);
                                    let area = egui::Area::new(ai_menu_id)
                                        .order(egui::Order::Foreground)
                                        .fixed_pos(below)
                                        .interactable(true);
                                    let area_resp = area.show(ui.ctx(), |ui| {
                                        egui::Frame::new()
                                            .fill(chrome.card_bg)
                                            .stroke(Stroke::new(1.0, chrome.border))
                                            .corner_radius(chrome.radius_lg)
                                            .inner_margin(egui::Margin::symmetric(4, 4))
                                            .show(ui, |ui| {
                                                let item_w = 104.0_f32;
                                                let item_h = 26.0_f32;
                                                ui.set_width(item_w + 8.0);
                                                for (i, (item, _)) in ai_item_refs.iter().enumerate() {
                                                    let (rect, response) = ui.allocate_exact_size(
                                                        egui::vec2(ui.available_width(), item_h),
                                                        egui::Sense::click(),
                                                    );
                                                    let (bg, text_color) = if response.hovered() {
                                                        (chrome.selection_bg, chrome.selection_text)
                                                    } else {
                                                        (Color32::TRANSPARENT, chrome.text)
                                                    };
                                                    ui.painter().rect_filled(rect, chrome.radius_md, bg);
                                                    ui.painter().text(
                                                        egui::pos2(rect.left() + 10.0, rect.center().y),
                                                        egui::Align2::LEFT_CENTER,
                                                        *item,
                                                        FontId::new(chrome.fonts.sm, FontFamily::Proportional),
                                                        text_color,
                                                    );
                                                    if response.clicked() {
                                                        action = match i {
                                                            0 => TabUiAction::OpenAiChat,
                                                            1 => TabUiAction::AiDataQuality,
                                                            2 => TabUiAction::AiDataAnalysis,
                                                            _ => TabUiAction::OpenAiSettings,
                                                        };
                                                        ui.data_mut(|d| d.insert_temp(ai_menu_id, false));
                                                    }
                                                }
                                            });
                                    });
                                    ui.data_mut(|d| d.insert_temp(ai_menu_id.with("rect"), area_resp.response.rect));
                                }
                            });
                            ui.add_space(15.0);
                            // 第二行：连接 + 数据库
                            ui.horizontal(|ui| {
                                ui.set_min_width(ui.available_width());
                                ui.spacing_mut().item_spacing = egui::vec2(8.0, 0.0);
                                // 连接
                                ui.label(RichText::new(tr!("连接")).color(chrome.weak_text));
                                let prev_conn = tab.connection_id.clone();
                                let combo_id = egui::Id::new("toolbar-conn-dropdown").with(&tab.id);
                                let mut conn_items: Vec<(&str, bool)> = vec![
                                    (tr!("请选择连接"), tab.connection_id.is_none()),
                                ];
                                for c in connections {
                                    conn_items.push((&c.name, tab.connection_id.as_deref() == Some(&c.id)));
                                }
                                if let Some(sel) = toolbar_searchable_dropdown(ui, combo_id, &selected_connection_label, 200.0, &conn_items, Color32::from_rgba_unmultiplied(chrome.secondary_button_stroke.r(), chrome.secondary_button_stroke.g(), chrome.secondary_button_stroke.b(), 120)) {
                                    if sel == 0 {
                                        tab.connection_id = None;
                                    } else if let Some(c) = connections.get(sel - 1) {
                                        tab.connection_id = Some(c.id.clone());
                                    }
                                }
                                if tab.connection_id != prev_conn {
                                    let new_connection_id = tab.connection_id.clone();
                                    tab.database = None;
                                    action = TabUiAction::ConnectionChanged {
                                        connection_id: new_connection_id,
                                    };
                                }
                                ui.add_space(24.0);

                                // 数据库
                                ui.label(RichText::new(tr!("数据库")).color(chrome.weak_text));
                                let effective_connection_id = tab.connection_id.clone();
                                let databases = effective_connection_id
                                    .as_ref()
                                    .and_then(|cid| database_cache.get(cid));
                                let db_label = tab
                                    .database
                                    .as_deref()
                                    .unwrap_or(tr!("请选择数据库"))
                                    .to_string();
                                let db_combo_id = egui::Id::new("toolbar-db-dropdown").with(&tab.id);
                                let prev_db = tab.database.clone();
                                let mut db_items: Vec<(&str, bool)> = vec![
                                    (tr!("请选择数据库"), tab.database.is_none()),
                                ];
                                if let Some(dbs) = databases {
                                    for db in dbs {
                                        db_items.push((db, tab.database.as_deref() == Some(db.as_str())));
                                    }
                                }
                                if let Some(sel) = toolbar_searchable_dropdown(ui, db_combo_id, &db_label, 180.0, &db_items, Color32::from_rgba_unmultiplied(chrome.secondary_button_stroke.r(), chrome.secondary_button_stroke.g(), chrome.secondary_button_stroke.b(), 120)) {
                                    if sel == 0 {
                                        tab.database = None;
                                    } else if let Some(dbs) = databases {
                                        if let Some(db) = dbs.get(sel - 1) {
                                            tab.database = Some(db.clone());
                                        }
                                    }
                                }
                                if tab.database != prev_db {
                                    tab.messages.push(tr!("已选择数据库: {}", tab.database.as_deref().unwrap_or(tr!("(无)"))));
                                }

                                // 默认行数限制：对没有 LIMIT 的 SELECT 自动追加 LIMIT 1000
                                ui.add_space(16.0);
                                ui.checkbox(
                                    &mut tab.limit_result_rows,
                                    RichText::new(tr!("限制 1000 行"))
                                        .size(chrome.fonts.sm)
                                        .color(chrome.weak_text),
                                )
                                .on_hover_text(tr!(
                                    "对没有 LIMIT 的 SELECT 自动追加 LIMIT 1000；取消勾选可查询全部"
                                ));

                                // 仅查询：勾选后只允许执行查询语句，拦截写操作
                                ui.add_space(12.0);
                                ui.checkbox(
                                    &mut tab.query_only,
                                    RichText::new(tr!("仅查询"))
                                        .size(chrome.fonts.sm)
                                        .color(chrome.weak_text),
                                )
                                .on_hover_text(tr!(
                                    "勾选后只允许执行查询语句（SELECT/SHOW/EXPLAIN 等），写操作会被拦截"
                                ));
                            });
                        });
                });

                strip.cell(|ui| {
                    let palette = editor_palette_from_ui(ui);
                    egui::Frame::new()
                        .fill(palette.panel_bg)
                        .stroke(Stroke::NONE)
                        .corner_radius(chrome.radius_sm)
                        .inner_margin(egui::Margin::same(0))
                        .show(ui, |ui| {
                            egui::Frame::new()
                                .fill(palette.editor_bg)
                                .corner_radius(chrome.radius_sm)
                                .inner_margin(egui::Margin::same(0))
                                .show(ui, |ui| {
                                    let editor_inner_height = ui.available_height();
                                    if tab.saved_queries_panel_visible {
                                        // 左侧可折叠面板 + 右侧编辑器
                                        let panel_width = tab.saved_queries_panel_width.unwrap_or(250.0);
                                        // 消除 cell 间 spacing，把手宽度并入面板，避免面板与编辑器之间露出 panel_bg 竖带
                                        ui.spacing_mut().item_spacing.x = 0.0;
                                        StripBuilder::new(ui)
                                            .size(Size::exact(panel_width + 8.0))
                                            .size(Size::exact(8.0)) // 拖拽区域
                                            .size(Size::remainder())
                                            .horizontal(|mut h_strip| {
                                                // 左侧面板：已保存查询
                                                h_strip.cell(|ui| {
                                                    render_saved_queries_panel(
                                                        ui,
                                                        tab,
                                                        chrome,
                                                        &mut action,
                                                        &|cid: &str| {
                                                            connections.iter()
                                                                .find(|c| &c.id == cid)
                                                                .map(|c| c.name.clone())
                                                        },
                                                    );
                                                });
                                                // 拖拽把手（背景与两侧同色，视觉上不占独立面板）
                                                h_strip.cell(|ui| {
                                                    let rect = ui.max_rect();
                                                    let ep = editor_palette_from_ui(ui);
                                                    ui.painter().rect_filled(rect, 0.0, ep.editor_bg);
                                                    let palette = mac_ui_palette_from_ui(ui);
                                                    let response = ui.allocate_rect(rect, egui::Sense::drag());
                                                    let interacted = response.hovered() || response.dragged();
                                                    if interacted {
                                                        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
                                                    }
                                                    // 拖拽时更新面板宽度
                                                    if response.dragged() {
                                                        let delta = response.drag_delta().x;
                                                        let new_width = (panel_width + delta).max(150.0).min(400.0);
                                                        tab.saved_queries_panel_width = Some(new_width);
                                                        ui.ctx().request_repaint();
                                                    }
                                                    // 绘制拖拽指示线（默认弱化，悬停/拖拽时高亮）
                                                    let line_color = if interacted {
                                                        palette.accent_button_stroke
                                                    } else {
                                                        palette.accent_button_stroke.linear_multiply(0.35)
                                                    };
                                                    ui.painter().line_segment(
                                                        [
                                                            egui::pos2(rect.center().x, rect.top() + 4.0),
                                                            egui::pos2(rect.center().x, rect.bottom() - 4.0),
                                                        ],
                                                        Stroke::new(1.0, line_color),
                                                    );
                                                });
                                                // 右侧：编辑器
                                                h_strip.cell(|ui| {
                                                    render_query_editor(
                                                        ui,
                                                        tab,
                                                        &palette,
                                                        colors,
                                                        fonts,
                                                        editor_inner_height,
                                                        &mut action,
                                                        schema_cache,
                                                        tab_db_kind,
                                                        autocomplete_usage,
                                                        loading_autocomplete_columns,
                                                    );
                                                });
                                            });
                                    } else {
                                        // 面板折叠时，在编辑器左侧显示展开按钮
                                        StripBuilder::new(ui)
                                            .size(Size::exact(24.0))
                                            .size(Size::remainder())
                                            .horizontal(|mut h_strip| {
                                                h_strip.cell(|ui| {
                                                    let palette = mac_ui_palette_from_ui(ui);
                                                    let (id, rect) = ui.allocate_space(egui::vec2(24.0, ui.available_height()));
                                                    let sense = egui::Sense::click();
                                                    let response = ui.interact(rect, id, sense);
                                                    if response.hovered() {
                                                        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                                                    }
                                                    if response.clicked() {
                                                        tab.saved_queries_panel_visible = true;
                                                    }
                                                    egui::Image::new(egui::include_image!("../../assets/svg/layout.svg"))
                                                        .fit_to_exact_size(egui::vec2(16.0, 16.0))
                                                        .tint(palette.weak_text)
                                                        .paint_at(ui, egui::Rect::from_center_size(egui::pos2(rect.center().x, rect.top() + 19.0), egui::vec2(16.0, 16.0)));
                                                });
                                                h_strip.cell(|ui| {
                                                    render_query_editor(
                                                        ui,
                                                        tab,
                                                        &palette,
                                                        colors,
                                                        fonts,
                                                        editor_inner_height,
                                                        &mut action,
                                                        schema_cache,
                                                        tab_db_kind,
                                                        autocomplete_usage,
                                                        loading_autocomplete_columns,
                                                    );
                                                });
                                            });
                                    }
                                });
                        });
                    }); // end strip.cell (editor)

                // 折叠状态下的薄条 - 显示展开按钮
                // 使用 has_result（frame 开始时计算），不读 bottom_panel_collapsed（可能已被 toolbar 修改）
                if !has_result && has_result_data {
                    strip.cell(|ui| {
                        let palette = mac_ui_palette_from_ui(ui);
                        let (rect, response) = ui.allocate_exact_size(
                            egui::vec2(ui.available_width(), 24.0),
                            egui::Sense::click(),
                        );
                        if response.hovered() {
                            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                        }
                        if response.clicked() {
                            tab.bottom_panel_collapsed = false;
                        }
                        // 绘制背景
                        ui.painter().rect_filled(rect, chrome.radius_md, chrome.toolbar_bg);
                        // 绘制展开指示 ▲
                        let galley = ui.painter().layout_no_wrap(
                            tr!("▲  展开底部面板").to_string(),
                            FontId::new(palette.fonts.xs, FontFamily::Proportional),
                            palette.weak_text,
                        );
                        let text_pos = egui::pos2(
                            rect.center().x - galley.size().x / 2.0,
                            rect.center().y - galley.size().y / 2.0,
                        );
                        ui.painter().galley(text_pos, galley, palette.weak_text);
                    });
                }

                // 拖拽把手（作为单独的 strip cell）
                if has_result {
                    strip.cell(|ui| {
                        let handle_id = egui::Id::from(format!("query-split-handle-{}", tab.id));
                        let (handle_rect, handle_response) = ui.allocate_exact_size(
                            egui::vec2(ui.available_width(), 14.0),
                            egui::Sense::click_and_drag(),
                        );
                        let _ = handle_id;
                        handle_response.widget_info(|| egui::WidgetInfo::drag_value(false, 0.0));
                        if handle_response.hovered() || handle_response.dragged() {
                            ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeVertical);
                        }
                        // 拖拽时更新编辑器高度
                        if handle_response.dragged() {
                            let delta = handle_response.drag_delta().y;
                            let current_height = tab.editor_height.unwrap_or(200.0);
                            let new = (current_height + delta).max(50.0);
                            tab.editor_height = Some(new);
                            ui.ctx().request_repaint();
                        }
                        // 可视把手线 - 加宽更容易点击
                        let line_y = handle_rect.center().y;
                        ui.painter().line_segment(
                            [
                                egui::pos2(handle_rect.left() + 20.0, line_y),
                                egui::pos2(handle_rect.right() - 20.0, line_y),
                            ],
                            Stroke::new(2.0, chrome.soft_border),
                        );
                        // 收起按钮 - 居中放在拖拽条上
                        let label = tr!("▼ 折叠底部面板");
                        let text_galley = ui.painter().layout_no_wrap(
                            label.to_string(),
                            FontId::new(chrome.fonts.tiny, FontFamily::Proportional),
                            chrome.weak_text,
                        );
                        let btn_pad = egui::vec2(12.0, 4.0);
                        let btn_size = text_galley.size() + btn_pad * 2.0;
                        let btn_rect = egui::Rect::from_center_size(
                            handle_rect.center(),
                            btn_size,
                        );
                        let btn_response = ui.allocate_rect(btn_rect, egui::Sense::click());
                        if btn_response.hovered() {
                            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                        }
                        // 悬停高亮
                        if btn_response.hovered() {
                            ui.painter().rect_filled(btn_rect, chrome.radius_md, chrome.search_bg);
                        }
                        ui.painter().galley(
                            egui::pos2(
                                btn_rect.center().x - text_galley.size().x / 2.0,
                                btn_rect.center().y - text_galley.size().y / 2.0,
                            ),
                            text_galley,
                            chrome.weak_text,
                        );
                        if btn_response.clicked() {
                            tab.bottom_panel_collapsed = true;
                        }
                    });
                }

                if has_result {
                    strip.cell(|ui| {
                        egui::Frame::new()
                            .fill(chrome.workspace_bg)
                            .stroke(Stroke::NONE)
                            .corner_radius(chrome.radius_lg)
                            .inner_margin(egui::Margin::symmetric(10, 6))
                            .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 2.0;
                                // 只有存在查询结果时才显示结果 tab
                                if !tab.multi_results.is_empty() {
                                    let label = QueryBottomTab::Results.label();
                                    if segment_button(ui, label, tab.active_bottom_tab == QueryBottomTab::Results).clicked() {
                                        tab.active_bottom_tab = QueryBottomTab::Results;
                                    }
                                }
                                // 执行计划 tab（有 explain 数据时显示）
                                if tab
                                    .explain_tree
                                    .as_ref()
                                    .is_some_and(|tree| !tree.is_empty())
                                    || tab.query_explain_json.is_some()
                                {
                                    let label = QueryBottomTab::ExplainPlan.label();
                                    if segment_button(ui, label, tab.active_bottom_tab == QueryBottomTab::ExplainPlan).clicked() {
                                        tab.active_bottom_tab = QueryBottomTab::ExplainPlan;
                                    }
                                }
                                for pane in [
                                    QueryBottomTab::Messages,
                                    QueryBottomTab::History,
                                    QueryBottomTab::AiChat,
                                ] {
                                    let label = pane.label();
                                    if segment_button(ui, label, tab.active_bottom_tab == pane).clicked() {
                                        tab.active_bottom_tab = pane;
                                    }
                                }
                                // 编辑工具栏（紧跟 History 按钮）
                                if let Some(ref mut edit_ctx) = tab.edit_context {
                                    if edit_ctx.definition.is_some() {
                                        // ESC 在所有情况下都触发取消（独立于 has_pending 检测）
                                        // 但当保存确认弹窗打开时，跳过 ESC 以避免与弹窗冲突
                                        if !edit_ctx.committed_edit_this_frame && !query_batch_dialog_open {
                                            let cancel_esc = ui.ctx().input(|input| input.key_pressed(egui::Key::Escape));
                                            if cancel_esc {
                                                while tab.result_selections.len() <= tab.selected_result_index {
                                                    tab.result_selections.push(QueryResultSelectionState::default());
                                                }
                                                let sel = &mut tab.result_selections[tab.selected_result_index];
                                                if sel.cell_selection_anchor.is_some() {
                                                    // 矩形选区激活：撤销并清除选区
                                                    let columns: Vec<String> = tab.result.as_ref()
                                                        .map(|r| r.columns.clone())
                                                        .unwrap_or_default();
                                                    revert_query_cell_selection_pending(
                                                        sel.cell_selection_anchor, sel.cell_selection_current,
                                                        &columns, &mut edit_ctx.pending_cell_changes,
                                                    );
                                                    clear_query_cell_selection(
                                                        &mut sel.cell_selection_anchor, &mut sel.cell_selection_current,
                                                        &mut sel.cell_selection_typing, &mut sel.cell_selection_input,
                                                        &mut sel.cell_selection_is_null, &mut sel.cell_selection_drag_started,
                                                    );
                                                } else if edit_ctx.editing_cell.is_some() {
                                                    // 有激活的编辑器：取消当前编辑
                                                    if let Some(edit) = edit_ctx.editing_cell.take() {
                                                        if let TableEditTarget::ExistingRow(row_index) = edit.target {
                                                            edit_ctx.pending_cell_changes.remove(&(row_index, edit.column));
                                                        }
                                                    }
                                                } else {
                                                    // 无编辑器：取消全部待保存修改
                                                    action = TabUiAction::CancelQueryTabCellChanges;
                                                }
                                            }
                                        }

                                        let current_edit_changed = edit_ctx.editing_cell.as_ref().map_or(false, |e| {
                                            e.value != e.original_value || e.is_null != e.original_is_null
                                        });
                                        let has_pending = !edit_ctx.pending_cell_changes.is_empty() || current_edit_changed;
                                        if has_pending && !query_batch_dialog_open {
                                            ui.separator();
                                            if edit_ctx.deferred_save_action {
                                                edit_ctx.deferred_save_action = false;
                                                action = TabUiAction::SaveQueryTabCellChanges;
                                                query_batch_dialog_open = true;
                                            }
                                            let editing_active = edit_ctx.editing_cell.is_some();
                                            let multiline_active = edit_ctx.editing_cell.as_ref().map_or(false, |e| e.value.contains('\n'));
                                            let cell_sel_typing = tab.result_selections.get(tab.selected_result_index).map_or(false, |s| s.cell_selection_anchor.is_some() && s.cell_selection_typing);
                                            if editing_active && !cell_sel_typing && !multiline_active {
                                                let save_enter = ui.ctx().input(|input| input.key_pressed(egui::Key::Enter));
                                                if save_enter {
                                                    edit_ctx.deferred_save_action = true;
                                                    ui.ctx().input_mut(|input| { input.consume_key(egui::Modifiers::NONE, egui::Key::Enter); });
                                                }
                                            } else if !edit_ctx.committed_edit_this_frame && !multiline_active {
                                                let save_enter = ui.ctx().input(|input| input.key_pressed(egui::Key::Enter));
                                                if save_enter {
                                                    action = TabUiAction::SaveQueryTabCellChanges;
                                                    query_batch_dialog_open = true;
                                                    ui.ctx().input_mut(|input| { input.consume_key(egui::Modifiers::NONE, egui::Key::Enter); });
                                                }
                                            }
                                            if toolbar_button_sized(ui, tr!("✕ 取消 (Esc)"), danger_button_style(colors, fonts.md), Some(90.0), true).clicked() {
                                                action = TabUiAction::CancelQueryTabCellChanges;
                                            }
                                            if toolbar_button_sized(ui, tr!("💾 保存 (Enter)"), accent_button_style(colors, fonts.md), Some(90.0), true).clicked() {
                                                action = TabUiAction::SaveQueryTabCellChanges;
                                                query_batch_dialog_open = true;
                                            }
                                            {
                                                let count = edit_ctx.pending_cell_changes.len() + if current_edit_changed { 1 } else { 0 };
                                                ui.label(
                                                    RichText::new(tr!("● {} 处未保存的修改", count))
                                                        .size(chrome.fonts.xs)
                                                        .color(chrome.danger),
                                                );
                                            }
                                        }
                                        edit_ctx.committed_edit_this_frame = false;
                                    }
                                }
                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    // 隐藏结果面板：不再显示折叠条，重新执行或点「结果面板」恢复
                                    let close_btn = ui.add(
                                        egui::Button::new(RichText::new("✕").size(chrome.fonts.md))
                                            .frame(false),
                                    );
                                    if close_btn.on_hover_text(tr!("隐藏结果面板")).clicked() {
                                        tab.bottom_panel_closed = true;
                                    }
                                    ui.add_space(6.0);
                                    let summary = match tab.active_bottom_tab {
                                        QueryBottomTab::Results => tab
                                            .result
                                            .as_ref()
                                            .map(|result| {
                                                let base = tr!("{} 列 / {} 行 / {} ms",
                                                    result.columns.len(),
                                                    result.rows.len(),
                                                    result.elapsed_ms
                                                );
                                                let base = if tab.row_limit_applied
                                                    && result.rows.len() >= DEFAULT_QUERY_ROW_LIMIT
                                                {
                                                    format!("{} · {}", base, tr!("限制 1000 行"))
                                                } else {
                                                    base
                                                };
                                                if tab.multi_results.len() > 1 {
                                                    tr!("结果 {}/{} — {}", tab.selected_result_index + 1, tab.multi_results.len(), base)
                                                } else {
                                                    base
                                                }
                                            })
                                            .unwrap_or_else(|| tr!("等待执行").into()),
                                        QueryBottomTab::Messages => tr!("{} 条消息", tab.messages.len() + usize::from(tab.error.is_some())),
                                        QueryBottomTab::History => tr!("{} 条历史", tab.history.len()),
                                        QueryBottomTab::ExplainPlan => tr!("执行计划").into(),
                                        QueryBottomTab::AiChat => {
                                            if tab.ai_is_streaming {
                                                tr!("AI 正在回复...").into()
                                            } else {
                                                tr!("{} 条对话", tab.ai_conversation.len()).into()
                                            }
                                        }
                                    };
                                    // 导出 Excel 图标按钮（有查询结果时可用）
                                    if tab.active_bottom_tab == QueryBottomTab::Results {
                                        let has_result = tab.result.is_some();
                                        let tint = if has_result { chrome.text } else { chrome.weak_text };
                                        let export_resp = export_icon_button(ui, tint);
                                        if export_resp.on_hover_text(tr!("导出 Excel")).clicked() && has_result {
                                            action = TabUiAction::ExportActiveResult(ExportFormat::Xlsx);
                                        }
                                    }
                                    // 刷新：重新执行当前结果页对应的语句
                                    if tab.active_bottom_tab == QueryBottomTab::Results {
                                        let can_refresh = tab
                                            .multi_statements
                                            .get(tab.selected_result_index)
                                            .is_some_and(|statement| !statement.trim().is_empty());
                                        let tint = if can_refresh { chrome.text } else { chrome.weak_text };
                                        let refresh_resp = refresh_icon_button(ui, tint);
                                        if refresh_resp
                                            .on_hover_text(tr!("重新执行查询"))
                                            .clicked()
                                            && can_refresh
                                        {
                                            action = TabUiAction::RefreshQueryResult;
                                        }
                                    }
                                    // 结果被默认 1000 行限制时，提供一键重跑全部
                                    if tab.active_bottom_tab == QueryBottomTab::Results
                                        && tab.row_limit_applied
                                        && tab
                                            .result
                                            .as_ref()
                                            .is_some_and(|r| r.rows.len() >= DEFAULT_QUERY_ROW_LIMIT)
                                    {
                                        let btn = mini_button(
                                            ui,
                                            tr!("显示全部"),
                                            mini_subtle_style(colors, fonts.sm),
                                        );
                                        if btn
                                            .on_hover_text(tr!(
                                                "解除默认 1000 行限制，按上次执行方式重跑"
                                            ))
                                            .clicked()
                                        {
                                            action = TabUiAction::ExecuteQueryUnlimited;
                                        }
                                        ui.add_space(4.0);
                                    }
                                    ui.label(RichText::new(summary).size(chrome.fonts.sm).color(chrome.weak_text));
                                    // 常驻只读标记：避免 hover tooltip 一闪而过
                                    if tab.active_bottom_tab == QueryBottomTab::Results
                                        && tab.result.is_some()
                                        && tab.edit_context.is_none()
                                        && !tab.edit_context_pending
                                    {
                                        ui.add_space(6.0);
                                        ui.label(
                                            RichText::new(tr!("只读"))
                                                .size(chrome.fonts.xs)
                                                .color(chrome.weak_text),
                                        );
                                    }
                                    // 模型名（靠右，summary 左侧）
                                    if let Some(entry) = ai_model_store.models.get(ai_model_store.active_index) {
                                        ui.add_space(8.0);
                                        ui.colored_label(chrome.success, RichText::new("●").size(chrome.fonts.sm));
                                        ui.add_space(4.0);
                                        ui.label(
                                            RichText::new(&entry.name)
                                                .size(chrome.fonts.sm)
                                                .color(chrome.weak_text),
                                        );
                                    }
                                });
                            });
                            ui.add_space(4.0);

                            match tab.active_bottom_tab {
                                QueryBottomTab::Results => {
                                    // 结果页切换器：每次执行追加新结果，历史结果页可手动关闭
                                    if !tab.multi_results.is_empty() {
                                        ui.horizontal_wrapped(|ui| {
                                            ui.spacing_mut().item_spacing.x = 2.0;
                                            let mut close_index: Option<usize> = None;
                                            let mut close_action: Option<(usize, QueryResultCloseScope)> = None;
                                            let tab_count = tab.multi_results.len();
                                            for index in 0..tab.multi_results.len() {
                                                let serial = tab
                                                    .result_serials
                                                    .get(index)
                                                    .copied()
                                                    .unwrap_or((index + 1) as u64);
                                                let label = tr!("结果{}", serial);
                                                let is_selected = index == tab.selected_result_index;
                                                let label_response = segment_button(ui, &label, is_selected);
                                                // 悬停显示该结果对应的语句，便于识别历史结果
                                                if let Some(statement) = tab.multi_statements.get(index) {
                                                    let preview: String = statement
                                                        .trim()
                                                        .lines()
                                                        .next()
                                                        .unwrap_or("")
                                                        .trim()
                                                        .chars()
                                                        .take(80)
                                                        .collect();
                                                    if !preview.is_empty() {
                                                        label_response.clone().on_hover_text(preview);
                                                    }
                                                }
                                                // 右键批量关闭（以右键点击的结果页为锚点）
                                                label_response.context_menu(|ui| {
                                                    ctx_menu_style(ui);
                                                    if ui.button(tr!("关闭当前")).clicked() {
                                                        close_action = Some((index, QueryResultCloseScope::Current));
                                                        ui.close();
                                                    }
                                                    if index > 0 && ui.button(tr!("关闭左侧")).clicked() {
                                                        close_action = Some((index, QueryResultCloseScope::Left));
                                                        ui.close();
                                                    }
                                                    if index + 1 < tab_count
                                                        && ui.button(tr!("关闭右侧")).clicked()
                                                    {
                                                        close_action = Some((index, QueryResultCloseScope::Right));
                                                        ui.close();
                                                    }
                                                    if tab_count > 1 && ui.button(tr!("关闭其他")).clicked() {
                                                        close_action = Some((index, QueryResultCloseScope::Others));
                                                        ui.close();
                                                    }
                                                    ui.separator();
                                                    if ui.button(tr!("关闭所有")).clicked() {
                                                        close_action = Some((index, QueryResultCloseScope::All));
                                                        ui.close();
                                                    }
                                                });
                                                if label_response.clicked() && index != tab.selected_result_index {
                                                    // 待保存修改以行号索引；换结果会把行数据整体换成另一条语句的结果，
                                                    // 保存时会用错表/错行，因此存在未保存修改时拒绝切换。
                                                    if !switch_query_result(tab, index) {
                                                        action = TabUiAction::ShowStatusError(
                                                            tr!("有未保存的修改，请先保存或取消后再切换结果").into(),
                                                        );
                                                    }
                                                }
                                                let close = ui.add(
                                                    egui::Button::new(
                                                        RichText::new("✕")
                                                            .size(chrome.fonts.tiny)
                                                            .color(chrome.weak_text),
                                                    )
                                                    .frame(false),
                                                );
                                                if close.on_hover_text(tr!("关闭该结果")).clicked() {
                                                    close_index = Some(index);
                                                }
                                                ui.add_space(8.0);
                                            }
                                            // 关闭结果会触发编辑上下文重分析并丢弃待保存修改，
                                            // 有未保存修改时先要求用户保存或取消。
                                            let pending_edits = tab
                                                .edit_context
                                                .as_ref()
                                                .is_some_and(|ctx| ctx.has_unsaved_changes());
                                            if let Some((anchor, scope)) = close_action {
                                                if pending_edits {
                                                    action = TabUiAction::ShowStatusError(
                                                        tr!("有未保存的修改，请先保存或取消后再关闭结果").into(),
                                                    );
                                                } else {
                                                    close_query_results(tab, anchor, scope);
                                                }
                                            } else if let Some(index) = close_index {
                                                if pending_edits {
                                                    action = TabUiAction::ShowStatusError(
                                                        tr!("有未保存的修改，请先保存或取消后再关闭结果").into(),
                                                    );
                                                } else {
                                                    close_query_result(tab, index);
                                                }
                                            }
                                        });
                                        ui.add_space(4.0);
                                    }
                                    if let Some(result) = &mut tab.result {
                                        // 渲染表格（先于编辑工具栏）
                                        while tab.result_selections.len() <= tab.selected_result_index {
                                            tab.result_selections.push(QueryResultSelectionState::default());
                                        }
                                        let sel = &mut tab.result_selections[tab.selected_result_index];
                                        // 结果网格所占区域（屏幕坐标，从当前光标向下铺满剩余空间）
                                        let grid_region = egui::Rect::from_min_size(
                                            ui.cursor().min,
                                            egui::vec2(
                                                ui.available_width().max(0.0),
                                                ui.available_height().max(0.0),
                                            ),
                                        );
                                        if let Some(ref mut edit_ctx) = tab.edit_context {
                                            if edit_ctx.definition.is_some() {
                                                let result_action = render_editable_result_table(
                                                    ui, &tab.id, result, edit_ctx,
                                                    &mut tab.result_sort,
                                                    &mut sel.selected_columns,
                                                    &mut sel.column_selection_anchor,
                                                    &mut sel.selected_result_rows,
                                                    &mut sel.selected_result_row,
                                                    &mut sel.selection_anchor_row,
                                                    &mut tab.search,
                                                    &mut tab.column_order,
                                                    &mut tab.column_drag,
                                                    &mut sel.cell_selection_anchor,
                                                    &mut sel.cell_selection_current,
                                                    &mut sel.cell_selection_typing,
                                                    &mut sel.cell_selection_input,
                                                    &mut sel.cell_selection_focus_requested,
                                                    &mut sel.cell_selection_is_null,
                                                    &mut sel.cell_selection_auto_scroll_y,
                                                    &mut sel.cell_selection_drag_started,
                                                    &mut tab.result_column_widths,
                                                    &mut tab.result_column_resize_drag,
                                                    &mut tab.result_row_number_width,
                                                    &mut tab.result_row_num_resize_drag,
                                                );
                                                if !matches!(result_action.action, TabUiAction::None) {
                                                    action = result_action.action;
                                                }
                                            }
                                        } else {
                                            let result_serial = tab.result_serials.get(tab.selected_result_index).copied().unwrap_or(0);
                                            let result_action = render_result_table(ui, &tab.id, result, result_serial, &mut tab.result_sort, false, &mut sel.selected_columns, &mut sel.column_selection_anchor, &mut sel.selected_result_rows, &mut sel.selected_result_row, &mut sel.selection_anchor_row, &mut tab.search, &mut tab.column_order, &mut tab.column_drag, &mut tab.result_column_widths, &mut tab.result_column_resize_drag, &mut tab.result_row_number_width, &mut tab.result_row_num_resize_drag, &mut sel.cell_selection_anchor, &mut sel.cell_selection_current, &mut sel.cell_selection_drag_started);
                                            if !matches!(result_action.action, TabUiAction::None) {
                                                action = result_action.action;
                                            }
                                        }
                                        // 点击查询结果网格区域外（SQL 编辑器/工具栏/侧栏等）→
                                        // 清除该结果表选中（选中行/列/矩形选区），与“失焦取消选中”一致
                                        let click_outside_grid = ui.input(|i| {
                                            i.pointer.button_clicked(egui::PointerButton::Primary)
                                                && i.pointer
                                                    .latest_pos()
                                                    .is_some_and(|p| !grid_region.contains(p))
                                        });
                                        if click_outside_grid {
                                            sel.selected_columns.clear();
                                            sel.column_selection_anchor = None;
                                            sel.selected_result_rows.clear();
                                            sel.selected_result_row = None;
                                            sel.selection_anchor_row = None;
                                            clear_query_cell_selection(
                                                &mut sel.cell_selection_anchor,
                                                &mut sel.cell_selection_current,
                                                &mut sel.cell_selection_typing,
                                                &mut sel.cell_selection_input,
                                                &mut sel.cell_selection_is_null,
                                                &mut sel.cell_selection_drag_started,
                                            );
                                        }
                                    } else {
                                        render_query_empty_state(
                                            ui,
                                            tr!("暂无查询结果"),
                                            tr!("执行一条查询语句后，结果会显示在这里"),
                                        );
                                    }
                                }
                                QueryBottomTab::Messages => {
                                    egui::ScrollArea::vertical()
                                        .id_salt(format!("query-messages-{}", tab.id))
                                        .auto_shrink([false, false])
                                        .stick_to_bottom(true)
                                        .show(ui, |ui| {
                                            for message in tab.messages.iter() {
                                                egui::Frame::new()
                                                    .fill(chrome.search_bg)
                                                    .stroke(Stroke::NONE)
                                                    .corner_radius(chrome.radius_sm)
                                                    .inner_margin(egui::Margin::symmetric(8, 6))
                                                    .show(ui, |ui| {
                                                        ui.label(message);
                                                    });
                                                ui.add_space(4.0);
                                            }
                                        });
                                }
                                QueryBottomTab::History => {
                                    egui::ScrollArea::vertical()
                                        .id_salt(format!("query-history-{}", tab.id))
                                        .show(ui, |ui| {
                                            ui.horizontal(|ui| {
                                                let refresh_enabled = !tab.history_loading;
                                                let refresh_btn = toolbar_button(ui, tr!("刷新"), ghost_button_style(colors, fonts.md));
                                                if refresh_enabled && refresh_btn.clicked() {
                                                    action = TabUiAction::RefreshQueryHistory;
                                                }
                                                if toolbar_button(ui, tr!("清空历史"), ghost_button_style(colors, fonts.md)).clicked() {
                                                    let _ = services.clear_all_query_history();
                                                    tab.history.clear();
                                                }
                                            });
                                            ui.add_space(4.0);
                                            if tab.history_loading {
                                                ui.vertical_centered(|ui| {
                                                    ui.add_space(60.0);
                                                    ui.add(egui::Spinner::new().size(chrome.fonts.lg));
                                                    ui.add_space(8.0);
                                                    ui.label(RichText::new(tr!("加载中...")).color(chrome.weak_text));
                                                });
                                            } else if tab.history.is_empty() {
                                                render_query_empty_state(
                                                    ui,
                                                    tr!("暂无执行历史"),
                                                    tr!("执行过的语句会显示在这里，方便再次使用"),
                                                );
                                            } else {
                                                let db_name = tab.database.clone().unwrap_or_default();
                                                let _available_width = ui.available_width();
                                                let _table = egui_extras::TableBuilder::new(ui)
                                                    .vscroll(false)
                                                    .striped(true)
                                                    .cell_layout(egui::Layout::left_to_right(egui::Align::Center))
                                                    .column(egui_extras::Column::exact(150.0))  // 时间
                                                    .column(egui_extras::Column::exact(60.0))   // 耗时
                                                    .column(egui_extras::Column::exact(50.0))   // 状态
                                                    .column(egui_extras::Column::exact(100.0))  // 连接
                                                    .column(egui_extras::Column::exact(100.0))  // 数据库
                                                    .column(egui_extras::Column::remainder())   // 语句
                                                    .column(egui_extras::Column::exact(60.0))   // 操作
                                                    .header(24.0, |mut header| {
                                                        header.col(|ui| { ui.label(RichText::new(tr!("执行时间")).size(chrome.fonts.xs).color(chrome.weak_text)); });
                                                        header.col(|ui| { ui.label(RichText::new(tr!("耗时")).size(chrome.fonts.xs).color(chrome.weak_text)); });
                                                        header.col(|ui| { ui.label(RichText::new(tr!("状态")).size(chrome.fonts.xs).color(chrome.weak_text)); });
                                                        header.col(|ui| { ui.label(RichText::new(tr!("连接")).size(chrome.fonts.xs).color(chrome.weak_text)); });
                                                        header.col(|ui| { ui.label(RichText::new(tr!("数据库")).size(chrome.fonts.xs).color(chrome.weak_text)); });
                                                        header.col(|ui| { ui.label(RichText::new(tr!("语句")).size(chrome.fonts.xs).color(chrome.weak_text)); });
                                                        header.col(|ui| { ui.label(RichText::new(tr!("操作")).size(chrome.fonts.xs).color(chrome.weak_text)); });
                                                    })
                                                    .body(|mut body| {
                                                        for (history_conn_id, sql_text, executed_at, elapsed_ms, success) in &tab.history {
                                                            let time_str = executed_at.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M:%S").to_string();
                                                            let elapsed_str = if *elapsed_ms >= 1000 {
                                                                format!("{:.1}s", *elapsed_ms as f64 / 1000.0)
                                                            } else {
                                                                format!("{}ms", elapsed_ms)
                                                            };
                                                            let preview = compact_query_preview(sql_text);
                                                            let row_conn_name = connections.iter()
                                                                .find(|c| &c.id == history_conn_id)
                                                                .map(|c| c.name.clone())
                                                                .unwrap_or_default();
                                                            body.row(24.0, |mut row| {
                                                                row.col(|ui| { ui.label(RichText::new(&time_str).size(chrome.fonts.xs).color(chrome.weak_text)); });
                                                                row.col(|ui| { ui.label(RichText::new(&elapsed_str).size(chrome.fonts.xs)); });
                                                                row.col(|ui| {
                                                                    if *success {
                                                                        ui.label(RichText::new(tr!("成功")).size(chrome.fonts.xs).color(chrome.success));
                                                                    } else {
                                                                        ui.label(RichText::new(tr!("失败")).size(chrome.fonts.xs).color(chrome.danger));
                                                                    }
                                                                });
                                                                row.col(|ui| {
                                                                    ui.label(RichText::new(truncate_ui_label(&row_conn_name, 15)).size(chrome.fonts.xs).color(chrome.weak_text));
                                                                });
                                                                row.col(|ui| {
                                                                    ui.label(RichText::new(truncate_ui_label(&db_name, 15)).size(chrome.fonts.xs).color(chrome.weak_text));
                                                                });
                                                                row.col(|ui| {
                                                                    ui.label(RichText::new(truncate_ui_label(&preview, 80)).size(chrome.fonts.xs).color(chrome.text));
                                                                });
                                                                row.col(|ui| {
                                                                    let sql_clone = sql_text.clone();
                                                                    if mini_button(ui, tr!("查看"), mini_borderless_style(colors, fonts.sm, colors.subtle_button_text)).clicked() {
                                                                        tab.sql = sql_clone;
                                                                    }
                                                                });
                                                            });
                                                        }
                                                    });
                                            }
                                        });
                                }
                                QueryBottomTab::ExplainPlan => {
                                    if let Some(tree) = tab
                                        .explain_tree
                                        .as_ref()
                                        .filter(|tree| !tree.is_empty())
                                    {
                                        // MySQL / PostgreSQL 的 EXPLAIN 结果树
                                        egui::ScrollArea::both()
                                            .id_salt(format!("query-explain-tree-{}", tab.id))
                                            .auto_shrink([false, false])
                                            .show(ui, |ui| {
                                                render_explain_tree(ui, tree, &chrome.fonts);
                                            });
                                    } else if let Some(ref json) = tab.query_explain_json {
                                        egui::ScrollArea::both()
                                            .id_salt(format!("query-explain-json-{}", tab.id))
                                            .auto_shrink([false, false])
                                            .show(ui, |ui| {
                                                let font = FontId::new(chrome.fonts.mono, FontFamily::Monospace);
                                                egui::Frame::new()
                                                    .fill(chrome.search_bg)
                                                    .stroke(Stroke::NONE)
                                                    .corner_radius(chrome.radius_sm)
                                                    .inner_margin(egui::Margin::symmetric(10, 8))
                                                    .show(ui, |ui| {
                                                        ui.label(RichText::new(json.as_str()).font(font).color(chrome.text));
                                                    });
                                            });
                                    }
                                }
                                QueryBottomTab::AiChat => {
                                    // 预提取 db_type
                                    let db_type = tab.connection_id.as_ref()
                                        .and_then(|cid| connections.iter().find(|c| &c.id == cid))
                                        .map(|c| match c.kind {
                                            DatabaseKind::MySql => "MySQL",
                                            DatabaseKind::Postgres => "PostgreSQL",
                                            DatabaseKind::MongoDb => "MongoDB",
                                            DatabaseKind::Sqlite => "SQLite",
                                        })
                                        .unwrap_or("SQL")
                                        .to_string();

                                    let config = ai_model_store.active().cloned();

                                    ui.vertical(|ui| {
                                        // 消息列表（滚动区域）
                                        let sa_resp = egui::ScrollArea::vertical()
                                            .id_salt(format!("query-ai-chat-{}", tab.id))
                                            .auto_shrink([false, false])
                                            .stick_to_bottom(true)
                                            .max_height(ui.available_height() - 40.0)
                                            .show(ui, |ui| {
                                                if tab.ai_conversation.is_empty() {
                                                    ui.vertical_centered(|ui| {
                                                        ui.add_space(40.0);
                                                        ui.label(
                                                            RichText::new(tr!("输入问题开始对话..."))
                                                                .size(chrome.fonts.sm)
                                                                .color(chrome.weak_text),
                                                        );
                                                        ui.add_space(4.0);
                                                        ui.label(
                                                            RichText::new(tr!("输入 /clear 清空对话"))
                                                                .size(chrome.fonts.xs)
                                                                .color(chrome.weak_text),
                                                        );
                                                    });
                                                }
                                                // 收集本帧内点击“选择文本/返回渲染视图”的行号，
                                                // 消息循环结束后统一应用，避免迭代期对 tab 的可变借用冲突
                                                let mut ai_toggle_rows: Vec<usize> = Vec::new();
                                                let mut ai_insert_rows: Vec<usize> = Vec::new();
                                                for (row_idx, msg) in tab.ai_conversation.iter().enumerate() {
                                                    let _is_user = matches!(msg.role, AiRole::User);
                                                    let (prefix, prefix_color) = match msg.role {
                                                        AiRole::User => (tr!("你"), chrome.accent_button_text),
                                                        AiRole::Assistant => ("AI", chrome.weak_text),
                                                    };
                                                    let bg_color = if row_idx % 2 == 1 { chrome.table_alt_bg } else { Color32::TRANSPARENT };
                                                    egui::Frame::new()
                                                        .fill(bg_color)
                                                        .stroke(Stroke::NONE)
                                                        .inner_margin(egui::Margin::symmetric(10, 6))
                                                        .show(ui, |ui| {
                                                            // 撑满整行宽度，让背景色铺满面板
                                                            ui.set_min_width(ui.available_width());
                                                            ui.label(
                                                                RichText::new(prefix)
                                                                    .size(chrome.fonts.sm)
                                                                    .strong()
                                                                    .color(prefix_color),
                                                            );
                                                            ui.add_space(2.0);
                                                            // 该条消息是否处于“文本选择”模式
                                                            let raw_select = matches!(msg.role, AiRole::Assistant)
                                                                && tab.ai_text_select_rows.contains(&row_idx);
                                                            if raw_select {
                                                                // 可框选/⌘A 的纯文本视图：绑定每帧重建的本地副本，
                                                                // 实际内容不会被编辑（等效只读），支持拖选与 ⌘A 全选
                                                                let mut raw_text = msg.content.clone();
                                                                ui.add(
                                                                    egui::TextEdit::multiline(&mut raw_text)
                                                                        .desired_width(ui.available_width())
                                                                        .frame(false)
                                                                        .text_color(chrome.text),
                                                                );
                                                                ui.small(
                                                                    RichText::new(tr!("拖选或 ⌘A 全选后复制"))
                                                                        .color(chrome.weak_text),
                                                                );
                                                            } else {
                                                                // 横向滚动容器：正文（含宽表格/代码块）只占面板宽，
                                                                // 超宽内容在该消息内出现横向滚动条，不顶破面板
                                                                egui::ScrollArea::horizontal()
                                                                    .id_salt(("ai_md_hscroll", row_idx))
                                                                    .auto_shrink([false, true])
                                                                    .show(ui, |ui| {
                                                                        // 每条消息的 markdown 套唯一命名空间：
                                                                        // egui_commonmark 表格用 egui::Grid（auto id 含父 ui id），
                                                                        // 不隔离时同帧其它表格/控件可能撞 ID（红色 “Second use of Grid ID” 警告）
                                                                        ui.push_id(("ai_chat_md", row_idx), |ui| {
                                                                            CommonMarkViewer::new().show(ui, &mut tab.md_cache, &msg.content);
                                                                        });
                                                                    });
                                                            }
                                                            // AI 回复下方提供“选择文本”切换与复制按钮
                                                            if matches!(msg.role, AiRole::Assistant) {
                                                                ui.add_space(2.0);
                                                                ui.horizontal(|ui| {
                                                                    ui.with_layout(
                                                                        egui::Layout::right_to_left(egui::Align::Center),
                                                                        |ui| {
                                                                            let copy_btn = mini_button(
                                                                                ui,
                                                                                tr!("📋 复制"),
                                                                                mini_borderless_style(colors, chrome.fonts.sm, chrome.weak_text),
                                                                            );
                                                                            if copy_btn.clicked() {
                                                                                ui.ctx().copy_text(msg.content.clone());
                                                                                show_copied_tooltip(ui, copy_btn.rect.center());
                                                                            }
                                                                            if copy_btn.hovered() {
                                                                                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                                                                            }
                                                                            let toggle_label = if raw_select {
                                                                                tr!("返回渲染视图")
                                                                            } else {
                                                                                tr!("选择文本")
                                                                            };
                                                                            let toggle_btn = mini_button(
                                                                                ui,
                                                                                toggle_label,
                                                                                mini_borderless_style(colors, chrome.fonts.sm, chrome.weak_text),
                                                                            );
                                                                            // 切换延迟到循环结束后统一应用（避免迭代期可变借用）
                                                                            if toggle_btn.clicked() {
                                                                                ai_toggle_rows.push(row_idx);
                                                                            }
                                                                            if toggle_btn.hovered() {
                                                                                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                                                                            }
                                                                            let insert_btn = mini_button(
                                                                                ui,
                                                                                tr!("插入编辑器"),
                                                                                mini_borderless_style(colors, chrome.fonts.sm, chrome.weak_text),
                                                                            );
                                                                            // 延迟到循环结束后应用，避免迭代期可变借用
                                                                            if insert_btn.clicked() {
                                                                                ai_insert_rows.push(row_idx);
                                                                            }
                                                                            if insert_btn.hovered() {
                                                                                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                                                                            }
                                                                        },
                                                                    );
                                                                });
                                                            }
                                                        });
                                                }
                                                // 统一应用本帧的“文本选择/返回渲染”切换
                                                for toggled in ai_toggle_rows.drain(..) {
                                                    if tab.ai_text_select_rows.contains(&toggled) {
                                                        tab.ai_text_select_rows.remove(&toggled);
                                                    } else {
                                                        tab.ai_text_select_rows.insert(toggled);
                                                    }
                                                }
                                                // 插入编辑器：优先取 SQL 代码块，没有则用全文
                                                for row_idx in ai_insert_rows.drain(..) {
                                                    let text = tab
                                                        .ai_conversation
                                                        .get(row_idx)
                                                        .filter(|msg| matches!(msg.role, AiRole::Assistant))
                                                        .map(|msg| {
                                                            extract_sql_code_blocks(&msg.content)
                                                                .unwrap_or_else(|| msg.content.clone())
                                                        });
                                                    if let Some(text) = text {
                                                        insert_text_into_query_editor(tab, &text);
                                                    }
                                                }
                                                if tab.ai_is_streaming {
                                                    ui.label(
                                                        RichText::new("▌")
                                                            .size(chrome.fonts.base)
                                                            .color(chrome.accent_button_text),
                                                    );
                                                }
                                            });
                                        // 流式生成时主动滚动到底部
                                        if tab.ai_is_streaming {
                                            let content_h = sa_resp.content_size.y;
                                            let viewport_h = sa_resp.inner_rect.height();
                                            if content_h > viewport_h {
                                                let mut state = sa_resp.state;
                                                state.offset.y = content_h - viewport_h;
                                                state.store(ui.ctx(), sa_resp.id);
                                            }
                                        }

                                        ui.add_space(4.0);

                                        // 输入框（Enter 发送，Shift+Enter 换行）+ 停止按钮
                                        let enter_send = ui.input(|i| {
                                            i.key_pressed(egui::Key::Enter) && !i.modifiers.shift
                                        });
                                        if enter_send {
                                            ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Enter));
                                        }
                                        let mut stop_clicked = false;
                                        ui.horizontal(|ui| {
                                            if tab.ai_is_streaming {
                                                ui.spacing_mut().item_spacing.x = 8.0;
                                            }
                                            let text_w = if tab.ai_is_streaming {
                                                ui.available_width() - 108.0
                                            } else {
                                                ui.available_width()
                                            };
                                            // 输入框随内容自动增高（类似 Claude Code），最多 8 行后滚动
                                            let line_count = tab.ai_input.matches('\n').count() + 1;
                                            let wrap_estimate = tab.ai_input.chars().count() / 50 + 1;
                                            let input_rows = (line_count.max(wrap_estimate)).clamp(2, 8);
                                            ui.add(
                                                egui::TextEdit::multiline(&mut tab.ai_input)
                                                    .desired_rows(input_rows)
                                                    .desired_width(text_w)
                                                    .hint_text(RichText::new(tr!("继续提问… (/clear 清空)")).color(ui.visuals().weak_text_color())),
                                            );
                                            if tab.ai_is_streaming {
                                                let stop_btn = ui.add(
                                                    egui::Button::new(
                                                        RichText::new(tr!("停止生成"))
                                                            .size(chrome.fonts.sm)
                                                            .color(chrome.danger),
                                                    )
                                                    .fill(Color32::TRANSPARENT)
                                                    .stroke(Stroke::new(1.0, chrome.danger))
                                                    .corner_radius(chrome.radius_md)
                                                    .min_size(Vec2::new(80.0, 38.0)),
                                                );
                                                stop_clicked = stop_btn.clicked();
                                            }
                                        });
                                        let should_send = enter_send && !tab.ai_input.is_empty() && !tab.ai_is_streaming;
                                        if should_send {
                                                    let user_input = tab.ai_input.clone();
                                                    tab.ai_input.clear();

                                                    // /clear 命令：清空对话
                                                    if user_input.trim() == "/clear" {
                                                        tab.ai_conversation.clear();
                                                        tab.ai_streaming_text.clear();
                                                        tab.ai_text_select_rows.clear();
                                                    } else {
                                                        tab.ai_conversation.push(AiMessage {
                                                        role: AiRole::User,
                                                        content: user_input.clone(),
                                                        api_content: None,
                                                        reasoning: String::new(),
                                                    });
                                                    tab.ai_conversation.push(AiMessage {
                                                        role: AiRole::Assistant,
                                                        content: String::new(),
                                                        api_content: None,
                                                        reasoning: String::new(),
                                                    });
                                                    if tab.ai_conversation.len() > MAX_AI_CONVERSATION_LEN {
                                                        let drain_count = tab.ai_conversation.len() - MAX_AI_CONVERSATION_LEN;
                                                        tab.ai_conversation.drain(..drain_count);
                                                        tab.ai_text_select_rows.clear();
                                                    }
                                                    tab.ai_streaming_text.clear();

                                                    if let Some(ref config) = config {
                                                        let system =
                                                            ai_service::prompt::system_prompt(&db_type, "");
                                                        let mut messages: Vec<ai_service::ChatMessage> =
                                                            vec![ai_service::ChatMessage::new(ai_service::Role::System, system)];
                                                        let conversation: Vec<_> =
                                                            tab.ai_conversation.iter().collect();
                                                        let start = if conversation.len() > 20 {
                                                            conversation.len() - 20
                                                        } else {
                                                            0
                                                        };
                                                        for msg in &conversation[start..] {
                                                            // 末尾的空 assistant 只是流式输出的占位；
                                                            // 发给模型会变成空预填充，部分上游直接 400
                                                            if msg.role == AiRole::Assistant
                                                                && msg.content.is_empty()
                                                                && msg.api_content.is_none()
                                                            {
                                                                continue;
                                                            }
                                                            let role = match msg.role {
                                                                AiRole::User => ai_service::Role::User,
                                                                AiRole::Assistant => {
                                                                    ai_service::Role::Assistant
                                                                }
                                                            };
                                                            let mut cm = ai_service::ChatMessage::new(
                                                                role,
                                                                msg.api_content
                                                                    .clone()
                                                                    .unwrap_or_else(|| msg.content.clone()),
                                                            );
                                                            // 思考模型（带 tools 时）要求历史 assistant 消息
                                                            // 必须携带 reasoning_content 字段（即使为空串），否则 400
                                                            if msg.role == AiRole::Assistant {
                                                                cm.reasoning_content =
                                                                    Some(msg.reasoning.clone());
                                                            }
                                                            messages.push(cm);
                                                        }

                                                        // 快照元数据用于工具执行
                                                        let cid = tab.connection_id.clone().unwrap_or_default();
                                                        let tool_ctx = AiToolContext::snapshot(schema_cache, services, &cid);

                                                        let tools = ai_service::tools::tool_definitions();
                                                        let provider =
                                                            ai_service::create_provider(&config.provider);
                                                        let (tx, rx) =
                                                            tokio::sync::mpsc::unbounded_channel();
                                                        tab.ai_stream_rx = Some(rx);
                                                        tab.ai_is_streaming = true;

                                                        let (done_tx, done_rx) =
                                                            tokio::sync::oneshot::channel();
                                                        tab.ai_done_rx = Some(done_rx);

                                                        let handle = runtime.handle().clone();
                                                        tab.ai_task = Some(handle.spawn(async move {
                                                            let executor = ai_tool_executor(tool_ctx);
                                                            let result = ai_service::tools::chat_with_tools(
                                                                &*provider, messages, tools, &executor, Some(tx),
                                                            ).await;
                                                            let _ = done_tx.send(result);
                                                        }));
                                                    }
                                                    } // else（非 /clear 路径）
                                        }
                                        // 停止生成：中断后台任务，避免继续消耗 token
                                        if stop_clicked && tab.ai_is_streaming {
                                            tab.ai_is_streaming = false;
                                            tab.ai_stream_rx = None;
                                            tab.ai_done_rx = None;
                                            if let Some(task) = tab.ai_task.take() {
                                                task.abort();
                                            }
                                        }
                                    });
                                }
                            }
                        });
                });
                }
            });
        action
    }

pub(super) fn render_create_table_tab(ui: &mut egui::Ui, tab: &mut CreateTableState, colors: &ui_theme::ThemeColors, fonts: &ui_theme::FontSizes) -> TabUiAction {
        let mut action = TabUiAction::None;
        let palette = mac_ui_palette_from_ui(ui);

        // ── toolbar ──
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            let seg_cols = tab.active_view == CreateTableView::Columns;
            let seg_idxs = tab.active_view == CreateTableView::Indexes;
            let seg_preview = tab.active_view == CreateTableView::Preview;
            // 字段
            if segment_button_color(ui, tr!("字段"), seg_cols, Some(palette.selection_bg)).clicked() { tab.active_view = CreateTableView::Columns; }
            // 索引
            if segment_button_color(ui, tr!("索引"), seg_idxs, Some(palette.selection_bg)).clicked() { tab.active_view = CreateTableView::Indexes; }
            // 语句预览
            if segment_button_color(ui, tr!("语句预览"), seg_preview, Some(palette.selection_bg)).clicked() { tab.active_view = CreateTableView::Preview; }
        });
        ui.add_space(4.0);

        // ── error banner ──
        if let Some(err) = &tab.error {
            ui.horizontal(|ui| { ui.colored_label(palette.danger, format!("⚠ {}", err)); });
            ui.add_space(2.0);
        }

        // ── content ──
        match tab.active_view {
            CreateTableView::Columns => {
                let act = Self::render_create_table_columns_view(ui, tab, colors, fonts);
                if !matches!(act, TabUiAction::None) { action = act; }
            }
            CreateTableView::Indexes => {
                let act = Self::render_create_table_indexes_view(ui, tab, colors, fonts);
                if !matches!(act, TabUiAction::None) { action = act; }
            }
            CreateTableView::Preview => {
                let act = Self::render_create_table_preview_view(ui, tab, colors, fonts);
                if !matches!(act, TabUiAction::None) { action = act; }
            }
        }

        action
    }

pub(super) fn render_create_table_preview_view(ui: &mut egui::Ui, tab: &mut CreateTableState, colors: &ui_theme::ThemeColors, fonts: &ui_theme::FontSizes) -> TabUiAction {
        let mut action = TabUiAction::None;
        let palette = mac_ui_palette_from_ui(ui);
        let sql = generate_create_table_sql(tab);

        if sql.is_empty() {
            ui.add_space(24.0);
            ui.centered_and_justified(|ui| {
                ui.label(RichText::new(tr!("暂无预览数据")).size(palette.fonts.md).color(palette.weak_text));
            });
            return action;
        }

        // 工具栏：复制按钮（右对齐）
        ui.horizontal(|ui| {
            ui.add_space(ui.available_width() - 60.0);
            let copy_btn = mini_button(ui, tr!("📋 复制"), mini_borderless_style(colors, fonts.sm, colors.subtle_button_text));
            if copy_btn.clicked() {
                show_copied_tooltip(ui, copy_btn.rect.center());
                action = TabUiAction::CopyTextToClipboard {
                    text: sql.clone(),
                    status_message: tr!("已复制预览语句").into(),
                };
            }
        });
        ui.add_space(6.0);

        // SQL 高亮展示区（撑满剩余高度）
        egui::Frame::new()
            .fill(palette.card_bg)
            .stroke(Stroke::NONE)
            .show(ui, |ui| {
                egui::ScrollArea::both()
                    .id_salt("create-table-preview-scroll")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        let available = ui.available_width();
                        let job = sql_highlight_job_with_word_wrap_from_ui(ui, &sql, available - 4.0, Some(tab.database_kind));
                        ui.add(egui::Label::new(job));
                    });
            });

        action
    }



    pub(super) fn render_create_table_columns_view(ui: &mut egui::Ui, tab: &mut CreateTableState, colors: &ui_theme::ThemeColors, fonts: &ui_theme::FontSizes) -> TabUiAction {
        let mut action = TabUiAction::None;
        let palette = mac_ui_palette_from_ui(ui);

        // 工具栏（保存）
        ui.horizontal(|ui| {
            let can_execute = !tab.loading && !tab.table_name.trim().is_empty() && tab.columns.iter().any(|c| !c.is_dropped && !c.name.trim().is_empty());
            if can_execute {
                if toolbar_button(ui, tr!("💾 保存"), accent_button_style(colors, fonts.md)).clicked() {
                    action = TabUiAction::CreateTableExecute;
                }
            } else if tab.loading {
                ui.spinner();
                ui.label(RichText::new(tr!("创建中...")).color(palette.weak_text));
            }
        });
        ui.add_space(6.0);

        let show_auto_increment = tab.database_kind == DatabaseKind::MySql;
        let show_on_update = tab.database_kind == DatabaseKind::MySql;

        // 表名、引擎、字符集、注释
        ui.horizontal(|ui| {
            let name_label = if tab.database_kind == DatabaseKind::MongoDb { tr!("集合名:") } else { tr!("表名:") };
            ui.label(RichText::new(name_label).color(palette.weak_text));
            let visuals = ui.visuals_mut();
            visuals.widgets.inactive.bg_fill = Color32::TRANSPARENT;
            visuals.widgets.inactive.bg_stroke = Stroke::new(1.0, palette.soft_border);
            visuals.widgets.hovered.bg_fill = Color32::TRANSPARENT;
            visuals.widgets.hovered.bg_stroke = Stroke::new(1.0, palette.border);
            visuals.widgets.active.bg_fill = Color32::TRANSPARENT;
            visuals.widgets.active.bg_stroke = Stroke::new(1.0, palette.selection_stroke);
            let name_edit = egui::TextEdit::singleline(&mut tab.table_name)
                .desired_width(180.0)
                .hint_text(RichText::new(tr!("请输入表名")).color(ui.visuals().weak_text_color()));
            let name_resp = ui.add(name_edit);
            if tab.needs_focus {
                name_resp.request_focus();
                tab.needs_focus = false;
            }
            ui.add_space(12.0);
            if tab.database_kind == DatabaseKind::MySql {
                ui.label(RichText::new(tr!("引擎:")).color(palette.weak_text));
                let engine_items: Vec<(&str, bool)> = vec![
                    ("InnoDB", tab.engine == "InnoDB"),
                    ("MyISAM", tab.engine == "MyISAM"),
                    ("Memory", tab.engine == "Memory"),
                ];
                if let Some(sel) = toolbar_dropdown(ui, egui::Id::new("create-engine-dropdown").with(&tab.id), &tab.engine, 100.0, &engine_items) {
                    tab.engine = ["InnoDB", "MyISAM", "Memory"][sel].to_string();
                }
                ui.add_space(8.0);
                ui.label(RichText::new(tr!("字符集:")).color(palette.weak_text));
                let charset_items: Vec<(&str, bool)> = vec![
                    ("utf8mb4", tab.charset == "utf8mb4"),
                    ("utf8", tab.charset == "utf8"),
                    ("latin1", tab.charset == "latin1"),
                    ("ascii", tab.charset == "ascii"),
                ];
                if let Some(sel) = toolbar_dropdown(ui, egui::Id::new("create-charset-dropdown").with(&tab.id), &tab.charset, 100.0, &charset_items) {
                    tab.charset = ["utf8mb4", "utf8", "latin1", "ascii"][sel].to_string();
                }
            }
            // 表注释
            ui.add_space(8.0);
            ui.label(RichText::new(tr!("注释:")).color(palette.weak_text));
            let comment_edit = egui::TextEdit::singleline(&mut tab.table_comment)
                .desired_width(200.0)
                .hint_text(RichText::new(tr!("表注释")).color(ui.visuals().weak_text_color()));
            ui.add(comment_edit);
        });
        ui.add_space(6.0);

        // 添加字段 / 插入字段（挨着表格上方，无边框 + hover 高亮）
        ui.horizontal(|ui| {
            if query_toolbar_button(ui, tr!("添加字段"), accent_button_style(colors, fonts.md)).clicked() {
                tab.columns.push(EditableColumn {
                    name: String::new(),
                    original_name: String::new(),
                    data_type: String::new(),
                    nullable: true,
                    primary_key: false,
                    auto_increment: false,
                    on_update_current_timestamp: false,
                    default_value: String::new(),
                    comment: String::new(),
                    is_new: true,
                    is_dropped: false,
                    needs_focus: true,
                });
            }
            ui.add_space(4.0);
            if query_toolbar_button(ui, tr!("插入字段"), accent_button_style(colors, fonts.md)).clicked() {
                let insert_idx = tab.selected_column_index.unwrap_or(0);
                tab.columns.insert(insert_idx, EditableColumn {
                    name: String::new(),
                    original_name: String::new(),
                    data_type: String::new(),
                    nullable: true,
                    primary_key: false,
                    auto_increment: false,
                    on_update_current_timestamp: false,
                    default_value: String::new(),
                    comment: String::new(),
                    is_new: true,
                    is_dropped: false,
                    needs_focus: true,
                });
            }
        });
        ui.add_space(4.0);

        egui::Frame::new()
            .fill(palette.card_bg)
            .stroke(Stroke::NONE)
            .show(ui, |ui| {
                egui::ScrollArea::vertical()
                    .id_salt("create-table-columns-grid")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
                        let mut table = TableBuilder::new(ui)
                            .vscroll(false)
                            .striped(false)
                            .resizable(false)
                            .cell_layout(egui::Layout::left_to_right(egui::Align::Center).with_cross_align(egui::Align::Center))
                            .column(egui_extras::Column::initial(42.0).at_least(42.0))
                            .column(egui_extras::Column::initial(200.0).at_least(120.0))
                            .column(egui_extras::Column::initial(130.0).at_least(80.0))
                            .column(egui_extras::Column::initial(60.0).at_least(50.0))
                            .column(egui_extras::Column::initial(140.0).at_least(70.0))
                            .column(egui_extras::Column::remainder().at_least(80.0))
                            .column(egui_extras::Column::initial(100.0).at_least(80.0));
                        if show_auto_increment {
                            table = table.column(egui_extras::Column::initial(110.0).at_least(80.0));
                        }
                        if show_on_update {
                            table = table.column(egui_extras::Column::initial(120.0).at_least(80.0));
                        }
                        table = table.column(egui_extras::Column::initial(60.0).at_least(50.0));
                        table
                            .header(30.0, |mut header| {
                                header.col(|ui| {
                                    let (_, _, _, _) = table_header_cell(ui, &palette, "#", false, None, false, false, None, false, false);
                                });
                                for title in [tr!("字段名"), tr!("类型"), tr!("非空"), tr!("默认值"), tr!("注释"), tr!("主键")] {
                                    header.col(|ui| {
                                        let (_, _, _, _) =
                                            table_header_cell(ui, &palette, title, false, None, false, false, None, false, false);
                                    });
                                }
                                if show_auto_increment {
                                    header.col(|ui| {
                                        let (_, _, _, _) =
                                            table_header_cell(ui, &palette, tr!("自增"), false, None, false, false, None, false, false);
                                    });
                                }
                                if show_on_update {
                                    header.col(|ui| {
                                        let (_, _, _, _) =
                                            table_header_cell(ui, &palette, tr!("更新时刷新"), false, None, false, false, None, false, false);
                                    });
                                }
                                header.col(|ui| {
                                    let (_, _, _, _) =
                                        table_header_cell(ui, &palette, tr!("删除"), false, None, false, false, None, false, false);
                                });
                            })
                            .body(|mut body| {
                                let mut delete_idx: Option<usize> = None;
                                let visible: Vec<usize> = tab.columns.iter().enumerate().filter(|(_, c)| !c.is_dropped).map(|(i, _)| i).collect();

                                for (visible_idx, &ci) in visible.iter().enumerate() {
                                    let col = &tab.columns[ci];
                                    let is_selected = tab.selected_column_index == Some(ci);
                                    let _name = col.name.clone();
                                    let _data_type = col.data_type.clone();
                                    let _default_value = col.default_value.clone();
                                    let _comment = col.comment.clone();
                                    let _nullable = col.nullable;
                                    let _pk = col.primary_key;

                                    body.row(28.0, |mut row| {
                                        // 选中行铺选中底色（行号列与其余单元格同色，整行可辨）
                                        let index_fill = if is_selected { selected_field_row_fill(&palette) } else { Color32::TRANSPARENT };
                                        // 序号（点击选中行）
                                        row.col(|ui| {
                                            let resp = table_index_cell(ui, &palette, index_fill, &format!("{}", visible_idx + 1));
                                            // 点击交替选中/取消
                                            if resp.clicked() {
                                                tab.selected_column_index = if is_selected { None } else { Some(ci) };
                                            }
                                        });
                                        // 字段名
                                        row.col(|ui| {
                                            apply_cell_input_style(ui, is_selected);
                                            let col = &mut tab.columns[ci];
                                            let rect = ui.max_rect().shrink(4.0);
                                            let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect).layout(egui::Layout::left_to_right(egui::Align::Center)));
                                            let resp = child.add(
                                                egui::TextEdit::singleline(&mut col.name)
                                                    .font(egui::TextStyle::Monospace)
                                                    .desired_width(f32::INFINITY),
                                            );
                                            if col.needs_focus {
                                                resp.request_focus();
                                                col.needs_focus = false;
                                            }
                                        });
                                        // 类型
                                        row.col(|ui| {
                                            apply_cell_input_style(ui, is_selected);
                                            let col = &mut tab.columns[ci];
                                            let rect = ui.max_rect().shrink(4.0);
                                            let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect).layout(egui::Layout::left_to_right(egui::Align::Center)));
                                            let type_id = egui::Id::new("create_table_type").with(ci);
                                            render_type_input_with_dropdown(&mut child, &mut col.data_type, type_id, tab.database_kind);
                                        });
                                        // 非空
                                        row.col(|ui| {
                                            apply_cell_input_style(ui, is_selected);
                                            let col = &mut tab.columns[ci];
                                            let mut not_null = !col.nullable;
                                            let rect = ui.max_rect();
                                            let center = rect.center();
                                            let cb_rect = egui::Rect::from_center_size(center, egui::vec2(20.0, 20.0));
                                            let resp = ui.put(cb_rect, egui::Checkbox::new(&mut not_null, ""));
                                            if resp.changed() {
                                                col.nullable = !not_null;
                                            }
                                        });
                                        // 默认值
                                        row.col(|ui| {
                                            apply_cell_input_style(ui, is_selected);
                                            let col = &mut tab.columns[ci];
                                            let rect = ui.max_rect().shrink(4.0);
                                            let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect).layout(egui::Layout::left_to_right(egui::Align::Center)));
                                            child.add(
                                                egui::TextEdit::singleline(&mut col.default_value)
                                                    .font(egui::TextStyle::Monospace)
                                                    .desired_width(f32::INFINITY),
                                            );
                                        });
                                        // 注释
                                        row.col(|ui| {
                                            apply_cell_input_style(ui, is_selected);
                                            let col = &mut tab.columns[ci];
                                            let rect = ui.max_rect().shrink(4.0);
                                            let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect).layout(egui::Layout::left_to_right(egui::Align::Center)));
                                            child.add(
                                                egui::TextEdit::singleline(&mut col.comment)
                                                    .desired_width(f32::INFINITY),
                                            );
                                        });
                                        // 主键
                                        row.col(|ui| {
                                            apply_cell_input_style(ui, is_selected);
                                            let col = &mut tab.columns[ci];
                                            let rect = ui.max_rect();
                                            let center = rect.center();
                                            let cb_rect = egui::Rect::from_center_size(center, egui::vec2(20.0, 20.0));
                                            ui.put(cb_rect, egui::Checkbox::new(&mut col.primary_key, ""));
                                        });
                                        // 自增
                                        if show_auto_increment {
                                            row.col(|ui| {
                                                apply_cell_input_style(ui, is_selected);
                                                let col = &mut tab.columns[ci];
                                                let rect = ui.max_rect();
                                                let center = rect.center();
                                                let cb_rect = egui::Rect::from_center_size(center, egui::vec2(20.0, 20.0));
                                                ui.put(cb_rect, egui::Checkbox::new(&mut col.auto_increment, ""));
                                            });
                                        }
                                        // 更新时刷新
                                        if show_on_update {
                                            row.col(|ui| {
                                                apply_cell_input_style(ui, is_selected);
                                                let col = &mut tab.columns[ci];
                                                let is_time_type = {
                                                    let dt = col.data_type.to_lowercase();
                                                    dt.contains("timestamp") || dt.contains("datetime")
                                                };
                                                let rect = ui.max_rect();
                                                let center = rect.center();
                                                let cb_rect = egui::Rect::from_center_size(center, egui::vec2(20.0, 20.0));
                                                ui.add_enabled_ui(is_time_type, |ui| {
                                                    ui.put(cb_rect, egui::Checkbox::new(&mut col.on_update_current_timestamp, ""));
                                                });
                                            });
                                        }
                                        // 删除
                                        row.col(|ui| {
                                            if is_selected {
                                                ui.painter().rect_filled(ui.max_rect(), 0.0, selected_field_row_fill(&palette));
                                            }
                                            let rect = ui.max_rect();
                                            let center = rect.center();
                                            let btn_rect = egui::Rect::from_center_size(center, egui::vec2(28.0, 24.0));
                                            if ui
                                                .put(btn_rect,
                                                    egui::Button::new(
                                                        RichText::new("🗑").size(palette.fonts.lg),
                                                    )
                                                    .fill(Color32::TRANSPARENT)
                                                    .stroke(Stroke::NONE),
                                                )
                                                .clicked()
                                            {
                                                delete_idx = Some(ci);
                                            }
                                        });
                                    });
                                }

                                if let Some(idx) = delete_idx {
                                    tab.columns[idx].is_dropped = true;
                                }
                            });
                    });
            });

        action
    }


    pub(super) fn render_create_table_indexes_view(ui: &mut egui::Ui, tab: &mut CreateTableState, colors: &ui_theme::ThemeColors, fonts: &ui_theme::FontSizes) -> TabUiAction {
        let mut action = TabUiAction::None;
        let palette = mac_ui_palette_from_ui(ui);

        // 工具栏
        ui.horizontal(|ui| {
            if toolbar_button(ui, tr!("＋ 添加索引"), subtle_button_style(colors, fonts.md)).clicked() {
                tab.add_index_dialog_open = true;
                tab.add_index_needs_focus = true;
                tab.new_index_name.clear();
                tab.new_index_columns.clear();
                tab.new_index_unique = false;
                tab.new_index_kind = default_index_kind(tab.database_kind);
                tab.new_index_method = default_index_method(tab.database_kind);
            }
            ui.add_space(8.0);
            let can_execute = !tab.loading && !tab.table_name.trim().is_empty() && tab.columns.iter().any(|c| !c.is_dropped && !c.name.trim().is_empty());
            if tab.loading {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(RichText::new(tr!("创建中...")).color(palette.weak_text));
                });
            } else if toolbar_button(ui, tr!("💾 保存"), if can_execute { accent_button_style(colors, fonts.md) } else { subtle_button_style(colors, fonts.md) }).clicked() && can_execute {
                action = TabUiAction::CreateTableExecute;
            }
        });
        ui.add_space(6.0);

        // 索引列表
        egui::Frame::new()
            .fill(palette.card_bg)
            .stroke(Stroke::NONE)
            .show(ui, |ui| {
                egui::ScrollArea::both()
                    .id_salt("create-table-indexes-grid")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
                        let ctx = ui.ctx().clone();
                        let header_y_start = ui.cursor().top();
                        let header_painter = ui.painter().clone();
                        let mut hovered_header_col_idx: Option<usize> = None;

                        let has_method = tab.database_kind != DatabaseKind::MongoDb
                            && tab.database_kind != DatabaseKind::Sqlite;
                        // 列宽：has_method 时 7 列，否则 6 列（去掉「方法」）。旧保存的 7 列宽度在 has_method=false 时不再使用。
                        let mut index_col_widths = if has_method {
                            if tab.index_col_widths.len() == 7 {
                                tab.index_col_widths.clone()
                            } else {
                                tab.index_resize_drag = None;
                                vec![42.0, 200.0, 100.0, 80.0, 150.0, 120.0, 80.0]
                            }
                        } else {
                            if tab.index_col_widths.len() == 6 {
                                tab.index_col_widths.clone()
                            } else {
                                tab.index_resize_drag = None;
                                vec![42.0, 200.0, 100.0, 150.0, 120.0, 80.0]
                            }
                        };

                        let mut col_idx = 0usize;
                        let mut builder = TableBuilder::new(ui)
                            .vscroll(false)
                            .striped(false)
                            .resizable(false)
                            .cell_layout(egui::Layout::left_to_right(egui::Align::Center));
                        if has_method {
                            builder = builder
                                .column(egui_extras::Column::initial(index_col_widths[0]).at_least(42.0))
                                .column(egui_extras::Column::initial(index_col_widths[1]).at_least(120.0))
                                .column(egui_extras::Column::initial(index_col_widths[2]).at_least(60.0))
                                .column(egui_extras::Column::initial(index_col_widths[3]).at_least(60.0))
                                .column(egui_extras::Column::remainder().at_least(150.0))
                                .column(egui_extras::Column::initial(index_col_widths[5]).at_least(80.0))
                                .column(egui_extras::Column::initial(index_col_widths[6]).at_least(60.0));
                        } else {
                            builder = builder
                                .column(egui_extras::Column::initial(index_col_widths[0]).at_least(42.0))
                                .column(egui_extras::Column::initial(index_col_widths[1]).at_least(120.0))
                                .column(egui_extras::Column::initial(index_col_widths[2]).at_least(60.0))
                                .column(egui_extras::Column::remainder().at_least(150.0))
                                .column(egui_extras::Column::initial(index_col_widths[4]).at_least(80.0))
                                .column(egui_extras::Column::initial(index_col_widths[5]).at_least(60.0));
                        }
                        let titles: &[&str] = if has_method {
                            &["#", tr!("索引名"), tr!("类型"), tr!("方法"), tr!("包含列"), tr!("来源"), tr!("删除")]
                        } else {
                            &["#", tr!("索引名"), tr!("类型"), tr!("包含列"), tr!("来源"), tr!("删除")]
                        };
                        let table = builder.header(30.0, |mut header| {
                            for title in titles {
                                    header.col(|ui| {
                                        let (_, _, _, _) = table_header_cell(ui, &palette, title, false, None, false, false, None, false, false);
                                        let cell_rect = ui.max_rect();
                                        let resize_handle_x = cell_rect.right() - 3.0;
                                        let resize_handle_rect = egui::Rect::from_min_max(egui::pos2(resize_handle_x, cell_rect.top()), cell_rect.right_bottom());
                                        let pointer_pos = ui.input(|i| i.pointer.latest_pos());
                                        let on_resize_handle = pointer_pos.map_or(false, |p| resize_handle_rect.contains(p));
                                        let pointer_down = ui.input(|i| i.pointer.primary_down());
                                        let just_pressed = ui.input(|i| i.pointer.primary_pressed());
                                        let is_resizing_this = tab.index_resize_drag.as_ref().map_or(false, |(rc, _)| *rc == col_idx);
                                        if on_resize_handle || is_resizing_this {
                                            ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeColumn);
                                        }
                                        if on_resize_handle && just_pressed {
                                            tab.index_resize_drag = Some((col_idx, pointer_pos.unwrap().x));
                                        }
                                        if let Some((resize_col, start_x)) = tab.index_resize_drag {
                                            if resize_col == col_idx && pointer_down {
                                                if let Some(pos) = pointer_pos {
                                                    let delta = pos.x - start_x;
                                                    index_col_widths[col_idx] = (index_col_widths[col_idx] + delta).max(40.0);
                                                    tab.index_resize_drag = Some((col_idx, pos.x));
                                                    ctx.request_repaint();
                                                }
                                            }
                                        }
                                        if ui.input(|i| i.pointer.hover_pos()).map_or(false, |p| cell_rect.contains(p)) {
                                            hovered_header_col_idx = Some(col_idx);
                                        }
                                        if col_idx == hovered_header_col_idx.unwrap_or(usize::MAX) {
                                            let y_range = egui::Rangef::new(header_y_start, header_y_start + 30.0);
                                            header_painter.vline(cell_rect.right(), y_range, Stroke::new(1.0, palette.accent_button_stroke));
                                        }
                                        col_idx += 1;
                                    });
                                }
                            });
                        if tab.index_resize_drag.is_some() && !ctx.input(|i| i.pointer.primary_down()) {
                            tab.index_resize_drag = None;
                        }
                        tab.index_col_widths = index_col_widths;
                        table.body(|mut body| {
                            let idx_grid_v = Color32::TRANSPARENT;
                            let idx_grid_h = subtle_grid_color(palette.table_grid, 30);
                            let mut delete_pending: Option<usize> = None;

                            for (i, idx) in tab.pending_indexes.iter_mut().enumerate() {
                                body.row(28.0, |mut row| {
                                    // 序号
                                    row.col(|ui| {
                                        let rect = ui.max_rect();
                                        paint_table_grid_lines(ui, rect, idx_grid_v, idx_grid_h);
                                        let center = rect.center();
                                        let r = egui::Rect::from_center_size(center, egui::vec2(30.0, 20.0));
                                        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(r).layout(egui::Layout::left_to_right(egui::Align::Center).with_main_align(egui::Align::Center)));
                                        child.label(RichText::new(format!("{}", i + 1)).size(palette.fonts.xs).color(palette.index_badge));
                                    });
                                    // 索引名
                                    row.col(|ui| {
                                        let rect = ui.max_rect();
                                        paint_table_grid_lines(ui, rect, idx_grid_v, idx_grid_h);
                                        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect).layout(egui::Layout::left_to_right(egui::Align::Center)));
                                        child.add_space(4.0);
                                        child.label(RichText::new(&idx.name).size(palette.fonts.base).color(palette.index_badge));
                                        index_cell_double_click_copy(ui, rect, &idx.name);
                                    });
                                    // 类型
                                    row.col(|ui| {
                                        let rect = ui.max_rect();
                                        paint_table_grid_lines(ui, rect, idx_grid_v, idx_grid_h);
                                        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect).layout(egui::Layout::left_to_right(egui::Align::Center)));
                                        child.add_space(4.0);
                                        child.label(RichText::new(&idx.kind).size(palette.fonts.base).color(palette.index_badge));
                                        index_cell_double_click_copy(ui, rect, &idx.kind);
                                    });
                                    // 方法
                                    if has_method {
                                        row.col(|ui| {
                                            let rect = ui.max_rect();
                                            paint_table_grid_lines(ui, rect, idx_grid_v, idx_grid_h);
                                            let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect).layout(egui::Layout::left_to_right(egui::Align::Center)));
                                            child.add_space(4.0);
                                            let method_text = if idx.method.is_empty() { "—" } else { idx.method.as_str() };
                                            child.label(RichText::new(method_text).size(palette.fonts.base).color(palette.index_badge));
                                            index_cell_double_click_copy(ui, rect, method_text);
                                        });
                                    }
                                    // 包含列
                                    row.col(|ui| {
                                        let rect = ui.max_rect();
                                        paint_table_grid_lines(ui, rect, idx_grid_v, idx_grid_h);
                                        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect).layout(egui::Layout::left_to_right(egui::Align::Center)));
                                        child.add_space(4.0);
                                        let cols_text = idx.columns.join(", ");
                                        child.label(RichText::new(&cols_text).size(palette.fonts.base).color(palette.index_badge));
                                        index_cell_double_click_copy(ui, rect, &cols_text);
                                    });
                                    // 来源
                                    row.col(|ui| {
                                        let rect = ui.max_rect();
                                        paint_table_grid_lines(ui, rect, idx_grid_v, idx_grid_h);
                                        let content_rect = rect.shrink2(egui::vec2(4.0, 0.0));
                                        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(content_rect).layout(egui::Layout::left_to_right(egui::Align::Center)));
                                        child.label(RichText::new(tr!("新增")).size(palette.fonts.xs).color(palette.index_badge));
                                        index_cell_double_click_copy(ui, rect, tr!("新增"));
                                    });
                                    // 删除
                                    row.col(|ui| {
                                        let rect = ui.max_rect();
                                        paint_table_grid_lines(ui, rect, idx_grid_v, idx_grid_h);
                                        let center = rect.center();
                                        let btn_rect = egui::Rect::from_center_size(center, egui::vec2(28.0, 24.0));
                                        if ui.put(btn_rect, egui::Button::new(RichText::new("🗑").size(palette.fonts.lg)).fill(Color32::TRANSPARENT).stroke(Stroke::NONE))
                                            .on_hover_text(tr!("删除索引"))
                                            .clicked()
                                        {
                                            delete_pending = Some(i);
                                        }
                                    });
                                });
                            }

                            // 空状态
                            if tab.pending_indexes.is_empty() {
                                body.row(28.0, |mut row| {
                                    row.col(|ui| { paint_table_grid_lines(ui, ui.max_rect(), idx_grid_v, idx_grid_h); });
                                    row.col(|ui| {
                                        paint_table_grid_lines(ui, ui.max_rect(), idx_grid_v, idx_grid_h);
                                        ui.label(RichText::new(tr!("暂无索引")).size(palette.fonts.base).color(palette.weak_text));
                                    });
                                    row.col(|ui| { paint_table_grid_lines(ui, ui.max_rect(), idx_grid_v, idx_grid_h); });
                                    if has_method {
                                        row.col(|ui| { paint_table_grid_lines(ui, ui.max_rect(), idx_grid_v, idx_grid_h); });
                                    }
                                    row.col(|ui| { paint_table_grid_lines(ui, ui.max_rect(), idx_grid_v, idx_grid_h); });
                                    row.col(|ui| { paint_table_grid_lines(ui, ui.max_rect(), idx_grid_v, idx_grid_h); });
                                    row.col(|ui| { paint_table_grid_lines(ui, ui.max_rect(), idx_grid_v, idx_grid_h); });
                                });
                            }

                            if let Some(i) = delete_pending {
                                tab.pending_indexes.remove(i);
                            }
                        });
                    });
            });

        // 添加索引对话框
        if tab.add_index_dialog_open {
            let column_names: Vec<String> = tab.columns.iter().filter(|c| !c.is_dropped && !c.name.trim().is_empty()).map(|c| c.name.clone()).collect();
            let mut commit_index = false;
            let mut close_dialog = false;
            let ctx = ui.ctx().clone();
            // 半透明遮罩
            let screen = ctx.content_rect();
            let backdrop_color = colors.dialog_backdrop;
            egui::Area::new(egui::Id::new("create-index-backdrop").with(&tab.id))
                .order(egui::Order::Background)
                .fixed_pos(screen.left_top())
                .show(&ctx, |ui| {
                    ui.allocate_response(screen.size(), egui::Sense::click());
                    ui.painter().rect_filled(screen, 0.0, backdrop_color);
                });

            egui::Area::new(egui::Id::new("create-index-dialog").with(&tab.id))
                .order(egui::Order::Foreground)
                .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
                .show(&ctx, |ui| {
                    egui::Frame::new()
                        .fill(colors.dialog_card_bg)
                        .stroke(Stroke::new(1.0, palette.border))
                        .corner_radius(egui::CornerRadius::same(colors.radius_xxl as u8))
                        .shadow(egui::epaint::Shadow {
                            offset: [0, 8],
                            blur: 24,
                            spread: 0,
                            color: colors.dialog_card_shadow,
                        })
                        .inner_margin(egui::Margin::symmetric(24, 20))
                        .show(ui, |ui| {
                            let dialog_pal = mac_dialog_palette_from_ui(ui);
                            apply_mac_dialog_style(ui, dialog_pal);
                            ui.set_width(400.0);
                            ui.spacing_mut().item_spacing = egui::vec2(0.0, 10.0);

                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing = egui::vec2(8.0, 0.0);
                                ui.label(RichText::new(tr!("创建索引")).size(palette.fonts.heading).color(dialog_pal.title).strong());
                            });
                            ui.add_space(4.0);
                            let label_w = dialog_label_width(ui, &[tr!("索引名："), tr!("类型："), tr!("方法："), tr!("选择列：")]);
                            ui.horizontal(|ui| {
                                dialog_form_label(ui, tr!("索引名："), label_w);
                                let r = ui.add(egui::TextEdit::singleline(&mut tab.new_index_name).desired_width(f32::INFINITY));
                                if tab.add_index_needs_focus { r.request_focus(); tab.add_index_needs_focus = false; }
                            });
                            ui.add_space(4.0);
                            if tab.database_kind == DatabaseKind::MongoDb {
                                ui.checkbox(&mut tab.new_index_unique, "UNIQUE");
                            } else {
                                ui.horizontal(|ui| {
                        dialog_form_label(ui, tr!("类型："), label_w);
                                    let kind_items: Vec<(&str, bool)> = index_kind_options(tab.database_kind)
                                        .iter()
                                        .map(|k| (*k, tab.new_index_kind == *k))
                                        .collect();
                                    if let Some(sel) = toolbar_dropdown(ui, egui::Id::new("new-index-kind").with(&tab.id), &tab.new_index_kind, 110.0, &kind_items) {
                                        tab.new_index_kind = index_kind_options(tab.database_kind)[sel].to_string();
                                        if tab.database_kind == DatabaseKind::MySql
                                            && (tab.new_index_kind == "FULLTEXT" || tab.new_index_kind == "SPATIAL")
                                        {
                                            tab.new_index_method.clear();
                                        }
                                    }
                                });
                                let method_opts = index_method_options(tab.database_kind);
                                if !method_opts.is_empty() {
                                    ui.add_space(4.0);
                                    ui.horizontal(|ui| {
                                dialog_form_label(ui, tr!("方法："), label_w);
                                        let method_items: Vec<(&str, bool)> = method_opts
                                            .iter()
                                            .map(|m| (*m, tab.new_index_method == *m))
                                            .collect();
                                        if let Some(sel) = toolbar_dropdown(ui, egui::Id::new("new-index-method").with(&tab.id), &tab.new_index_method, 110.0, &method_items) {
                                            tab.new_index_method = method_opts[sel].to_string();
                                        }
                                    });
                                }
                            }
                            ui.add_space(4.0);
                            dialog_form_label(ui, tr!("选择列："), label_w);
                            egui::ScrollArea::vertical()
                                .auto_shrink([false, false])
                                .max_height(160.0)
                                .show(ui, |ui| {
                                    dialog_column_picker(ui, &column_names, &mut tab.new_index_columns);
                                });
                            // 列预览
                            ui.add_space(4.0);
                            let cols: String = tab.new_index_columns.iter().filter_map(|&i| column_names.get(i).cloned()).collect::<Vec<_>>().join(",");
                            let preview = cols;
                            let mut preview_ref = preview.as_str();
                            ui.add(egui::TextEdit::multiline(&mut preview_ref).font(egui::TextStyle::Monospace).desired_width(f32::INFINITY).interactive(false));
                            ui.add_space(8.0);
                            ui.horizontal(|ui| {
                                ui.set_width(ui.available_width());
                                ui.add_space(ui.available_width());
                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    ui.spacing_mut().item_spacing = egui::vec2(8.0, 0.0);
                                    let ok_style = ButtonStyle { min_width: 44.0, min_height: 26.0, ..mini_primary_style(colors, palette.fonts.sm) };
                                    let cancel_style = ButtonStyle { min_width: 44.0, min_height: 26.0, ..mini_subtle_style(colors, palette.fonts.sm) };
                                    if mini_button(ui, tr!("确定"), ok_style).clicked()
                                        && !tab.new_index_name.trim().is_empty() && !tab.new_index_columns.is_empty()
                                    {
                                        commit_index = true;
                                    }
                                    if mini_button(ui, tr!("取消"), cancel_style).clicked() {
                                        close_dialog = true;
                                    }
                                });
                            });
                        });
                });

            if commit_index {
                let idx_name = tab.new_index_name.trim().to_string();
                if tab.pending_indexes.iter().all(|i| i.name != idx_name) {
                    let unique = if tab.database_kind == DatabaseKind::MongoDb { tab.new_index_unique } else { tab.new_index_kind == "UNIQUE" };
                    tab.pending_indexes.push(PendingIndex {
                        name: idx_name,
                        columns: tab.new_index_columns.iter().filter_map(|i| column_names.get(*i).cloned()).collect(),
                        unique,
                        kind: tab.new_index_kind.clone(),
                        method: tab.new_index_method.clone(),
                    });
                }
                close_dialog = true;
            }
            if close_dialog {
                tab.add_index_dialog_open = false;
                tab.new_index_name.clear();
                tab.new_index_columns.clear();
                tab.new_index_unique = false;
                tab.new_index_kind = default_index_kind(tab.database_kind);
                tab.new_index_method = default_index_method(tab.database_kind);
            }
        }

        action
    }



    pub(super) fn render_table_summary_tab(
        ui: &mut egui::Ui,
        tab: &mut TableSummaryTabState,
        fonts: &ui_theme::FontSizes,
    ) -> TabUiAction {
        let palette = mac_ui_palette_from_ui(ui);
        let mut action = TabUiAction::None;

        // 根据筛选标签选择合适的列定义
        let cols = match tab.filter {
            SummaryFilter::Tables => summary_table_columns(tab.database_kind),
            SummaryFilter::Views => summary_view_columns(tab.database_kind),
            SummaryFilter::Procedures | SummaryFilter::Functions => summary_routine_columns(tab.database_kind),
        };

        // 仅在输入变化时重新过滤/排序，避免每帧 O(n) 分配
        let filter_changed = tab.search_filter != tab.cached_filter || tab.filter != tab.cached_summary_filter;
        let sort_changed = tab.sort_column != tab.cached_sort_col || tab.sort_ascending != tab.cached_sort_asc;
        let data_changed = match tab.filter {
            SummaryFilter::Tables | SummaryFilter::Views => tab.table_summaries.len() != tab.cached_data_len,
            SummaryFilter::Procedures | SummaryFilter::Functions => tab.routine_summaries.len() != tab.cached_data_len,
        };
        if filter_changed || sort_changed || data_changed {
            let items = Self::summary_display_items(tab);
            let type_filtered: Vec<usize> = match tab.filter {
                SummaryFilter::Tables => items.iter().enumerate()
                    .filter(|(_, s)| !s.table_type.contains("VIEW"))
                    .map(|(i, _)| i)
                    .collect(),
                SummaryFilter::Views => items.iter().enumerate()
                    .filter(|(_, s)| s.table_type.contains("VIEW"))
                    .map(|(i, _)| i)
                    .collect(),
                SummaryFilter::Procedures => items.iter().enumerate()
                    .filter(|(_, s)| s.table_type == "PROCEDURE")
                    .map(|(i, _)| i)
                    .collect(),
                SummaryFilter::Functions => items.iter().enumerate()
                    .filter(|(_, s)| s.table_type == "FUNCTION")
                    .map(|(i, _)| i)
                    .collect(),
            };

            let filtered: Vec<usize> = if tab.search_filter.is_empty() {
                type_filtered
            } else {
                let q = tab.search_filter.to_lowercase();
                type_filtered.into_iter()
                    .filter(|&i| items[i].name.to_lowercase().contains(&q))
                    .collect()
            };

            let mut sorted = filtered;
            if let Some(sort_col) = tab.sort_column {
                let col_name = cols.get(sort_col).map(|c| c.0).unwrap_or_default();
                sorted.sort_by(|&a, &b| {
                    let sa = &items[a];
                    let sb = &items[b];
                    let (na, nb) = match col_name {
                        _ if col_name == tr!("行数") || col_name == tr!("文档数") => (sa.row_count.map(|v| v as f64), sb.row_count.map(|v| v as f64)),
                        _ if col_name == tr!("总大小") => (sa.total_size.map(|v| v as f64), sb.total_size.map(|v| v as f64)),
                        _ if col_name == tr!("数据大小") => (sa.data_size.map(|v| v as f64), sb.data_size.map(|v| v as f64)),
                        _ if col_name == tr!("索引大小") => (sa.index_size.map(|v| v as f64), sb.index_size.map(|v| v as f64)),
                        _ => {
                            let va = summary_cell_value(sa, sort_col, &cols);
                            let vb = summary_cell_value(sb, sort_col, &cols);
                            let ord = va.cmp(&vb);
                            return if tab.sort_ascending { ord } else { ord.reverse() };
                        }
                    };
                    let ord = match (na, nb) {
                        (Some(a), Some(b)) => a.partial_cmp(&b).unwrap_or(std::cmp::Ordering::Equal),
                        (Some(_), None) => std::cmp::Ordering::Less,
                        (None, Some(_)) => std::cmp::Ordering::Greater,
                        (None, None) => std::cmp::Ordering::Equal,
                    };
                    if tab.sort_ascending { ord } else { ord.reverse() }
                });
            } else {
                sorted.sort_by(|&a, &b| {
                    items[a].name.cmp(&items[b].name)
                });
            }
            tab.cached_sorted_indices = sorted;
            tab.cached_filter = tab.search_filter.clone();
            tab.cached_summary_filter = tab.filter.clone();
            tab.cached_sort_col = tab.sort_column;
            tab.cached_sort_asc = tab.sort_ascending;
            tab.cached_data_len = match tab.filter {
                SummaryFilter::Tables | SummaryFilter::Views => tab.table_summaries.len(),
                SummaryFilter::Procedures | SummaryFilter::Functions => tab.routine_summaries.len(),
            };
        }
        let sorted_indices = tab.cached_sorted_indices.clone();

        // 侧边栏"查看定义"打开的待选中对象：数据加载完成后自动定位并选中
        if let Some((target_name, target_filter)) = tab.pending_select_table.clone() {
            if tab.filter != target_filter {
                // 切换筛选标签（触发缓存重算），本次不匹配，下帧重试
                tab.filter = target_filter.clone();
                tab.search_filter.clear();
                tab.cached_filter.clear();
                tab.cached_data_len = 0;
                tab.col_widths.clear();
                tab.sort_column = None;
                tab.selected_indices.clear();
                if matches!(target_filter, SummaryFilter::Procedures | SummaryFilter::Functions)
                    && !tab.routines_loaded
                {
                    tab.pending_actions.push(SummaryContextAction::LoadRoutines);
                }
            } else if !tab.loading {
                // 数据已就绪，按名匹配并选中、滚动
                let items = Self::summary_display_items(tab);
                if let Some(pos) = items.iter().position(|s| s.name == target_name) {
                    set_single_summary_selection(tab, pos);
                    if let Some(vi) = sorted_indices.iter().position(|&ri| ri == pos) {
                        tab.pending_scroll_row = Some(vi);
                    }
                }
                tab.pending_select_table = None;
            }
        }

        let total = match tab.filter {
            SummaryFilter::Tables | SummaryFilter::Views => tab.table_summaries.len(),
            SummaryFilter::Procedures | SummaryFilter::Functions => tab.routine_summaries.len(),
        };
        let selected_count = tab.selected_indices.len();

        // StripBuilder: toolbar(38) + content(rest) + status(26)
        StripBuilder::new(ui)
            .size(Size::exact(38.0))
            .size(Size::remainder())
            .size(Size::exact(26.0))
            .vertical(|mut strip| {
                // ── 工具栏 ──
                strip.cell(|ui| {
                    egui::Frame::new()
                        .fill(palette.toolbar_bg)
                        .stroke(Stroke::NONE)
                        .inner_margin(egui::Margin::symmetric(10, 6))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                if locate_icon_button(ui, palette.text)
                                    .on_hover_text(tr!("在侧边栏定位"))
                                    .clicked()
                                {
                                    action = TabUiAction::LocateInSidebar {
                                        connection_id: tab.connection_id.clone(),
                                        db_kind: tab.database_kind,
                                        database: Some(tab.database.clone()),
                                        schema: tab.schema.clone(),
                                        table_name: None,
                                    };
                                }
                                ui.label(
                                    RichText::new(tab.title.as_str())
                                        .strong()
                                        .color(palette.text),
                                );
                                ui.separator();

                                // 筛选标签按钮（MongoDB 不显示）
                                if tab.database_kind != DatabaseKind::MongoDb {
                                    let filters: Vec<(SummaryFilter, &str)> = match tab.database_kind {
                                        DatabaseKind::MySql | DatabaseKind::Postgres => vec![
                                            (SummaryFilter::Tables, tr!("表")),
                                            (SummaryFilter::Views, tr!("视图")),
                                            (SummaryFilter::Procedures, tr!("存储过程")),
                                            (SummaryFilter::Functions, tr!("函数")),
                                        ],
                                        _ => vec![
                                            (SummaryFilter::Tables, tr!("表")),
                                            (SummaryFilter::Views, tr!("视图")),
                                        ],
                                    };
                                    for (f, label) in filters {
                                        if segment_button(ui, label, tab.filter == f).clicked() {
                                            tab.filter = f.clone();
                                            tab.search_filter.clear();
                                            tab.cached_filter.clear();
                                            tab.cached_data_len = 0;
                                            tab.col_widths.clear();
                                            tab.sort_column = None;
                                            tab.selected_indices.clear();
                                            if matches!(f, SummaryFilter::Procedures | SummaryFilter::Functions)
                                                && !tab.routines_loaded
                                            {
                                                tab.pending_actions.push(SummaryContextAction::LoadRoutines);
                                            }
                                        }
                                    }
                                    ui.separator();
                                }
                                let search_frame = egui::Frame::new()
                                    .fill(palette.search_bg)
                                    .stroke(egui::Stroke::new(1.0, palette.table_grid))
                                    .corner_radius(palette.radius_lg)
                                    .inner_margin(egui::Margin::symmetric(8, 4));
                                search_frame.show(ui, |ui| {
                                    ui.add(
                                        egui::TextEdit::singleline(&mut tab.search_filter)
                                            .font(egui::TextStyle::Small)
                                            .desired_width(200.0)
                                            .frame(false)
                                            .hint_text(match (&tab.database_kind, &tab.filter) {
                                                (_, SummaryFilter::Procedures) => tr!("搜索存储过程名..."),
                                                (_, SummaryFilter::Functions) => tr!("搜索函数名..."),
                                                (DatabaseKind::MongoDb, _) => tr!("搜索集合名..."),
                                                (_, _) => tr!("搜索表名..."),
                                            }),
                                    );
                                });

                                // 选中计数
                                if selected_count > 0 {
                                    ui.separator();
                                    ui.label(
                                        RichText::new(tr!("已选 {} 个", selected_count))
                                            .size(fonts.sm)
                                            .color(palette.weak_text),
                                    );
                                }

                                // DDL 面板开关：置于工具栏最右侧，展开时图标高亮
                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    let tint = if tab.ddl_panel_visible {
                                        palette.accent_button_text
                                    } else {
                                        palette.text
                                    };
                                    if summary_ddl_toolbar_button(ui, tint)
                                        .on_hover_text(tr!("查看 DDL 面板 ({}+2)", MOD_KEY))
                                        .clicked()
                                    {
                                        tab.ddl_panel_visible = !tab.ddl_panel_visible;
                                        action = TabUiAction::SetDdlPanelExpanded(tab.ddl_panel_visible);
                                        // 展开时若有选中行但尚无目标，自动加载选中行的 DDL
                                        if tab.ddl_panel_visible && tab.ddl_target.is_none() {
                                            if let Some(&ri) = tab.selected_indices.iter().next() {
                                                if let Some(s) = Self::summary_display_items(tab).get(ri) {
                                                    let node = summary_to_node(s, tab);
                                                    tab.pending_actions.push(SummaryContextAction::ShowDdl { node });
                                                }
                                            }
                                        }
                                    }
                                });
                            });
                        });
                });

                // ── 内容区 ──
                strip.cell(|ui| {
                    egui::Frame::new()
                        .fill(palette.card_bg)
                        .stroke(Stroke::NONE)
                        .inner_margin(egui::Margin::symmetric(8, 8))
                        .show(ui, |ui| {
                            // 点击列表内容区外（工具栏/搜索框/状态栏等）→ 清除多选行
                            let content_region = ui.available_rect_before_wrap();
                            let click_outside_list = ui.input(|i| {
                                i.pointer.button_clicked(egui::PointerButton::Primary)
                                    && i.pointer
                                        .latest_pos()
                                        .is_some_and(|p| !content_region.contains(p))
                            });
                            if click_outside_list {
                                tab.selected_indices.clear();
                            }
                            if tab.loading {
                                ui.vertical_centered(|ui| {
                                    ui.add_space(80.0);
                                    ui.add(egui::Spinner::new().size(fonts.spinner_size));
                                    ui.add_space(12.0);
                                    ui.label(RichText::new(tr!("加载中...")).color(palette.weak_text));
                                });
                                return;
                            }

                            if Self::summary_display_items(tab).is_empty() {
                                ui.vertical_centered(|ui| {
                                    ui.add_space(60.0);
                                    ui.label(RichText::new(tr!("暂无数据")).color(palette.weak_text));
                                });
                                return;
                            }

                            // 右侧 DDL 面板（展开时）
                            let ddl_resize_info: Option<(f32, egui::Rect, egui::Id)> = if tab.ddl_panel_visible {
                                let (dv, lv) = read_theme_variants(ui);
                                let colors = ui_theme::Theme::from_visuals(ui.visuals(), dv, lv).colors;
                                // 用内容区完整高度确定 y 范围；分隔线绘制与拖拽把手在表格渲染后统一处理
                                let full_rect = ui.available_rect_before_wrap();
                                let panel_id = egui::Id::new(format!("ddl_panel_{}", tab.id));
                                let handle_id = egui::Id::new(format!("ddl_panel_handle_{}", tab.id));
                                // 宽度由 tab.ddl_panel_width 驱动；关闭 SidePanel 自带 resize，
                                // 避免其热区与表格垂直滚动条重叠时被滚动条抢走鼠标（把手在表格渲染后注册，盖过滚动条）
                                let ddl_panel_resp = egui::SidePanel::right(panel_id)
                                    .resizable(false)
                                    .exact_width(tab.ddl_panel_width)
                                    .show_separator_line(false)
                                    .show_inside(ui, |ui| {
                                        ui.set_min_height(ui.available_height());
                                        if let Some(sql) = render_summary_ddl_panel(ui, tab, &colors, fonts) {
                                            action = TabUiAction::OpenSqlInNewQuery {
                                                connection_id: tab.connection_id.clone(),
                                                database: Some(tab.database.clone()),
                                                sql,
                                            };
                                        }
                                    });
                                let line_x = ddl_panel_resp.response.rect.left();
                                Some((line_x, full_rect, handle_id))
                            } else {
                                None
                            };

                            // 外层水平 ScrollArea（与数据表格一致），TableBuilder 负责垂直滚动
                            egui::ScrollArea::horizontal()
                                .id_salt(format!("ts-hscroll-{}", tab.id))
                                .auto_shrink([false, false])
                                .scroll_source(egui::scroll_area::ScrollSource { drag: false, ..Default::default() })
                                .show(ui, |ui| {
                            ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);

                            let grid_h = subtle_grid_color(palette.table_grid, 30);
                            let grid_v = Color32::TRANSPARENT;

                            // 初始化列宽（首次使用估算值，之后由拖拽状态保持）
                            if tab.col_widths.len() != cols.len() {
                                let estimated = estimate_summary_column_widths(&cols, Self::summary_display_items(tab));
                                tab.col_widths = estimated;
                            }

                            let header_painter = ui.painter().clone();
                            let mut column_right_edges: Vec<f32> = vec![];
                            let mut is_hovering_header = false;
                            let mut hovered_header_col_idx: Option<usize> = None;
                            let header_y_start = ui.cursor().top();

                            let mut table = TableBuilder::new(ui)
                                .vscroll(true)
                                .striped(true)
                                .resizable(false)
                                .drag_to_scroll(false)
                                .cell_layout(egui::Layout::left_to_right(egui::Align::Center));
                            if let Some(scroll_row) = tab.pending_scroll_row.take() {
                                table = table.scroll_to_row(scroll_row, None);
                            }

                            let col_count = tab.col_widths.len();
                            for (i, w) in tab.col_widths.iter().enumerate() {
                                if i + 1 == col_count {
                                    table = table.column(egui_extras::Column::remainder().at_least(w.max(72.0)).clip(true));
                                } else {
                                    table = table.column(egui_extras::Column::initial(*w).at_least(72.0).clip(true));
                                }
                            }

                            let _row_count = sorted_indices.len();

                            // 提取到局部变量，供 header 闭包内使用（避免对 tab 的多层借用）
                            let mut local_widths = std::mem::take(&mut tab.col_widths);
                            let mut local_resize = tab.resize_drag.take();

                            table
                                .header(30.0, |mut header| {
                                    for (col_idx, &(title, _, _)) in cols.iter().enumerate() {
                                        header.col(|ui| {
                                            let sort_state = if tab.sort_column == Some(col_idx) {
                                                Some(!tab.sort_ascending)
                                            } else {
                                                None
                                            };
                                            let (sort_choice, _, _, _) = table_header_cell(
                                                ui, &palette, title, true, sort_state, false, false, None, false, false,
                                            );
                                            match sort_choice {
                                                Some(TableHeaderSortChoice::Ascending) => {
                                                    tab.sort_column = Some(col_idx);
                                                    tab.sort_ascending = true;
                                                }
                                                Some(TableHeaderSortChoice::Descending) => {
                                                    tab.sort_column = Some(col_idx);
                                                    tab.sort_ascending = false;
                                                }
                                                Some(TableHeaderSortChoice::Clear) => {
                                                    tab.sort_column = None;
                                                }
                                                None => {}
                                            }

                                            let cell_rect = ui.max_rect();
                                            column_right_edges.push(cell_rect.right() - 1.0);
                                            if ui.input(|i| i.pointer.hover_pos()).map_or(false, |p| cell_rect.contains(p)) {
                                                is_hovering_header = true;
                                                hovered_header_col_idx = Some(col_idx);
                                            }

                                            // 列宽拖拽调整手柄（仅表头）
                                            let resize_handle_x = cell_rect.right() - 3.0;
                                            let resize_handle_rect = egui::Rect::from_min_max(
                                                egui::pos2(resize_handle_x, cell_rect.top()),
                                                cell_rect.right_bottom(),
                                            );
                                            let pointer_pos = ui.input(|i| i.pointer.latest_pos());
                                            let on_handle = pointer_pos.map_or(false, |p| resize_handle_rect.contains(p));
                                            let pointer_down = ui.input(|i| i.pointer.primary_down());
                                            let just_pressed = ui.input(|i| i.pointer.primary_pressed());
                                            let is_resizing = local_resize.as_ref().map_or(false, |&(rc, _)| rc == col_idx);
                                            if on_handle || is_resizing {
                                                ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeColumn);
                                            }
                                            if on_handle && just_pressed {
                                                local_resize = Some((col_idx, pointer_pos.unwrap().x));
                                            }
                                            if let Some((rc, start_x)) = local_resize {
                                                if rc == col_idx && pointer_down {
                                                    if let Some(pos) = pointer_pos {
                                                        let delta = pos.x - start_x;
                                                        if col_idx < local_widths.len() {
                                                            local_widths[col_idx] = (local_widths[col_idx] + delta).max(72.0);
                                                            local_resize = Some((col_idx, pos.x));
                                                            ui.ctx().request_repaint();
                                                        }
                                                    }
                                                }
                                            }
                                        });
                                    }
                                })
                                .body(|body| {
                                    // 虚拟化渲染：仅布局/绘制可视区行，滚动体验与数据页一致
                                    body.rows(28.0, sorted_indices.len(), |mut row| {
                                        let vi = row.index();
                                        let ri = sorted_indices[vi];
                                        // 同一帧内切换筛选标签时，sorted_indices 仍是旧筛选的下标，
                                        // 而 items 已经换成新筛选的列表；越界就跳过该行，不能直接索引。
                                        let (row_name, row_type, node) = {
                                            let Some(item) = Self::summary_display_items(tab).get(ri) else { return; };
                                            (
                                                item.name.clone(),
                                                item.table_type.clone(),
                                                summary_to_node(item, tab),
                                            )
                                        };
                                        let row_selected = summary_row_selected(tab, ri);
                                        let fill = if row_selected {
                                            blend_color(palette.selection_bg, palette.card_bg, 0.18)
                                        } else {
                                            palette.card_bg
                                        };

                                            for (col_idx, &(_, _, is_numeric)) in cols.iter().enumerate() {
                                                row.col(|ui| {
                                                    let rect = ui.max_rect();
                                                    let _response = ui.allocate_rect(rect, egui::Sense::click());

                                                    paint_table_grid_lines(ui, rect, grid_v, grid_h);

                                                    let cell_fill = if row_selected {
                                                        fill
                                                    } else if ri % 2 == 1 {
                                                        palette.table_alt_bg
                                                    } else {
                                                        fill
                                                    };
                                                    ui.painter().rect_filled(rect, 0.0, cell_fill);

                                                    let content_rect = rect.shrink2(egui::vec2(4.0, 1.0));

                                                    // 行数据已在进入列循环前取好（借用已释放）

                                                    let mut response = ui.allocate_rect(rect, egui::Sense::click());
                                                    if col_idx == 0 && tab.renaming_row == Some(ri) {
                                                        // 编辑态背景色（与数据表一致，不使用选中背景色）
                                                        let editor_fill = table_active_cell_fill(&palette, cell_fill, false, false);
                                                        ui.painter().rect_filled(table_cell_fill_rect(rect, row_selected), 0.0, editor_fill);
                                                        // 蓝色描边
                                                        ui.painter().rect_stroke(rect, 0.0, egui::Stroke::new(1.0, palette.selection_stroke), egui::StrokeKind::Inside);
                                                        let mut inner = ui.scope_builder(egui::UiBuilder::new().max_rect(content_rect), |ui| {
                                                            ui.set_min_height(28.0);
                                                            egui::TextEdit::singleline(&mut tab.rename_edit)
                                                                .id_source(egui::Id::new(("ts_rename", ri)))
                                                                .frame(false)
                                                                .margin(egui::Margin::symmetric(4, 1))
                                                                .desired_width(ui.available_width().max(24.0))
                                                                .show(ui)
                                                        });
                                                        if tab.rename_focus_requested {
                                                            inner.inner.response.request_focus();
                                                            let cursor = egui::text::CCursor::new(tab.rename_edit.chars().count());
                                                            inner.inner.state.cursor.set_char_range(Some(egui::text::CCursorRange::one(cursor)));
                                                            inner.inner.state.store(ui.ctx(), inner.inner.response.id);
                                                            tab.rename_focus_requested = false;
                                                        }
                                                        let lost = inner.inner.response.lost_focus();
                                                        let enter = ui.input(|i| i.key_pressed(egui::Key::Enter));
                                                        let escape = ui.input(|i| i.key_pressed(egui::Key::Escape));
                                                        if enter || (lost && !escape) {
                                                            let new_name = tab.rename_edit.trim().to_string();
                                                            let old_name = &row_name;
                                                            if !new_name.is_empty() && new_name != *old_name {
                                                                let is_view = row_type == "VIEW"
                                                                    || row_type == "MATERIALIZED VIEW";
                                                                tab.pending_actions.push(SummaryContextAction::RenameTable {
                                                                    connection_id: tab.connection_id.clone(),
                                                                    database: tab.database.clone(),
                                                                    schema: tab.schema.clone(),
                                                                    old_name: old_name.clone(),
                                                                    new_name,
                                                                    is_view,
                                                                    kind: tab.database_kind,
                                                                });
                                                            }
                                                            tab.renaming_row = None;
                                                        } else if escape {
                                                            tab.renaming_row = None;
                                                        }
                                                        response = inner.inner.response;
                                                        response = response.on_hover_cursor(egui::CursorIcon::Text);
                                                    } else {
                                                    // 正常文本绘制
                                                    let items = Self::summary_display_items(tab);
                                                    let text = summary_cell_value(&items[ri], col_idx, &cols);
                                                    if text.is_empty() {
                                                        // 空值不绘制
                                                    } else {
                                                        let text_color = if row_selected {
                                                            palette.selection_text
                                                        } else {
                                                            palette.text
                                                        };
                                                        let font_id = if is_numeric {
                                                            egui::FontId::new(fonts.base, egui::FontFamily::Monospace)
                                                        } else {
                                                            egui::FontId::new(fonts.base, egui::FontFamily::Proportional)
                                                        };
                                                        let galley = ui.painter().layout_no_wrap(text, font_id, text_color);
                                                        let text_pos = egui::pos2(
                                                            content_rect.left(),
                                                            content_rect.center().y - galley.size().y / 2.0,
                                                        );
                                                        ui.painter().galley(text_pos, galley, text_color);
                                                    }
                                                    } // end else (not renaming)

                                                    // 处理点击事件
                                                    let modifiers = ui.ctx().input(|i| i.modifiers);
                                                    if response.double_clicked() {
                                                        tab.pending_open_table = Some(ri);
                                                    } else if response.clicked() {
                                                        if modifiers.shift {
                                                            extend_summary_selection(tab, ri);
                                                        } else if modifiers.ctrl || modifiers.command {
                                                            toggle_summary_selection(tab, ri);
                                                        } else {
                                                            set_single_summary_selection(tab, ri);
                                                            // 面板可见时，单机选中行 → 联动展示该行 DDL
                                                            if tab.ddl_panel_visible {
                                                                if let Some(s) = Self::summary_display_items(tab).get(ri) {
                                                                    let node = summary_to_node(s, tab);
                                                                    tab.pending_actions.push(SummaryContextAction::ShowDdl { node });
                                                                }
                                                            }
                                                        }
                                                    }
                                                    // 首列 tooltip
                                                    let response = if col_idx == 0 {
                                                        response.on_hover_text(&row_name)
                                                    } else {
                                                        response
                                                    };
                                                    // 所有列都支持右键菜单
                                                    {
                                                        let _ = response.context_menu(|ui| {
                                                            ctx_menu_style(ui);
                                                            let is_view = row_type == "VIEW" || row_type == "MATERIALIZED VIEW";
                                                            let is_routine = row_type == "PROCEDURE" || row_type == "FUNCTION";
                                                            let kind = tab.database_kind;

                                                            // 右键未选中行：选中该行并取消其他选中；已选中则不改变选区
                                                            if !tab.selected_indices.contains(&ri) {
                                                                tab.selected_indices.clear();
                                                                tab.selected_indices.insert(ri);
                                                            }
                                                            let selected = tab.selected_indices.len();
                                                            if selected > 1 {
                                                                if ui.button(if tab.database_kind == DatabaseKind::MongoDb { tr!("打开 {} 个集合", selected) } else { tr!("打开 {} 个表", selected) }).clicked() {
                                                                    for &idx in &tab.selected_indices {
                                                                        if let Some(s) = tab.table_summaries.get(idx) {
                                                                            tab.pending_actions.push(SummaryContextAction::OpenTable {
                                                                                node: summary_to_node(s, tab),
                                                                                load_data: true,
                                                                                force_new_tab: false,
                                                                            });
                                                                        }
                                                                    }
                                                                    ui.close();
                                                                }
                                                                ui.separator();
                                                            }

                                                            // 查看定义
                                                            let def_label = if is_view {
                                                                tr!("查看视图定义")
                                                            } else if is_routine && row_type == "PROCEDURE" {
                                                                tr!("查看存储过程定义")
                                                            } else if is_routine {
                                                                tr!("查看函数定义")
                                                            } else if kind == DatabaseKind::MongoDb {
                                                                tr!("查看集合定义")
                                                            } else {
                                                                tr!("查看表定义")
                                                            };
                                                            if ui.button(def_label).clicked() {
                                                                tab.pending_actions.push(SummaryContextAction::ShowDdl {
                                                                    node: node.clone(),
                                                                });
                                                                ui.close();
                                                            }
                                                            if ui.button(tr!("在新标签页中打开")).clicked() {
                                                                tab.pending_actions.push(SummaryContextAction::OpenTable {
                                                                    node: node.clone(),
                                                                    load_data: true,
                                                                    force_new_tab: true,
                                                                });
                                                                ui.close();
                                                            }
                                                            ui.separator();

                                                            // 在表上新建查询
                                                            let query_label = if is_view {
                                                                tr!("在视图上新建查询")
                                                            } else if is_routine && row_type == "PROCEDURE" {
                                                                tr!("在存储过程上新建查询")
                                                            } else if is_routine {
                                                                tr!("在函数上新建查询")
                                                            } else if kind == DatabaseKind::MongoDb {
                                                                tr!("在集合上新建查询")
                                                            } else {
                                                                tr!("在表上新建查询")
                                                            };
                                                            if menu_button_with_shortcut(ui, query_label, &format!("{}+Shift+D", MOD_KEY)) {
                                                                let sql = if is_routine && row_type == "PROCEDURE" {
                                                                    format!("CALL {}();\n", row_name)
                                                                } else if is_routine {
                                                                    format!("SELECT {}();\n", row_name)
                                                                } else if kind == DatabaseKind::MongoDb {
                                                                    format!("db.{}.find({{}}).limit(100);\n", row_name)
                                                                } else {
                                                                    let from_clause = match kind {
                                                                        DatabaseKind::Postgres => match &tab.schema {
                                                                            Some(sc) => format!("{sc}.{row_name}"),
                                                                            None => row_name.clone(),
                                                                        },
                                                                        _ => row_name.clone(),
                                                                    };
                                                                    format!("SELECT *\nFROM {from_clause}\nLIMIT 100;\n")
                                                                };
                                                                tab.pending_actions.push(SummaryContextAction::NewQuery {
                                                                    connection_id: tab.connection_id.clone(),
                                                                    database: Some(tab.database.clone()),
                                                                    sql,
                                                                });
                                                                ui.close();
                                                            }
                                                            ui.separator();

                                                            if !is_routine {
                                                            // 转储子菜单
                                                            let dump_label = if kind == DatabaseKind::MongoDb {
                                                                tr!("转储数据 ▸")
                                                            } else {
                                                                tr!("转储 ▸")
                                                            };
                                                            ctx_menu_button(ui, dump_label, |ui| {
                                                                if ui.button(tr!("仅结构")).clicked() {
                                                                    tab.pending_actions.push(SummaryContextAction::TriggerSqlDump {
                                                                        connection_id: tab.connection_id.clone(),
                                                                        database: Some(tab.database.clone()),
                                                                        schema: tab.schema.clone(),
                                                                        table: row_name.clone(),
                                                                        is_view,
                                                                        kind,
                                                                        include_data: false,
                                                                    });
                                                                    ui.close();
                                                                }
                                                                if ui.button(tr!("结构和数据")).clicked() {
                                                                    tab.pending_actions.push(SummaryContextAction::TriggerSqlDump {
                                                                        connection_id: tab.connection_id.clone(),
                                                                        database: Some(tab.database.clone()),
                                                                        schema: tab.schema.clone(),
                                                                        table: row_name.clone(),
                                                                        is_view,
                                                                        kind,
                                                                        include_data: true,
                                                                    });
                                                                    ui.close();
                                                                }
                                                            });

                                                            // 复制表子菜单
                                                            let copy_label = if kind == DatabaseKind::MongoDb {
                                                                tr!("复制集合 ▸")
                                                            } else if is_view {
                                                                tr!("复制视图 ▸")
                                                            } else {
                                                                tr!("复制表 ▸")
                                                            };
                                                            ctx_menu_button(ui, copy_label, |ui| {
                                                                if ui.button(tr!("仅结构")).clicked() {
                                                                    tab.pending_actions.push(SummaryContextAction::CopyTable {
                                                                        node: node.clone(),
                                                                        include_data: false,
                                                                    });
                                                                    ui.close();
                                                                }
                                                                if ui.button(tr!("结构和数据")).clicked() {
                                                                    tab.pending_actions.push(SummaryContextAction::CopyTable {
                                                                        node: node.clone(),
                                                                        include_data: true,
                                                                    });
                                                                    ui.close();
                                                                }
                                                            });

                                                            // 重命名
                                                            let rename_label = if is_view {
                                                                tr!("重命名视图")
                                                            } else if kind == DatabaseKind::MongoDb {
                                                                tr!("重命名集合")
                                                            } else {
                                                                tr!("重命名表")
                                                            };
                                                            if ui.button(rename_label).clicked() {
                                                                tab.renaming_row = Some(ri);
                                                                tab.rename_edit = row_name.clone();
                                                                tab.rename_focus_requested = true;
                                                                ui.close();
                                                            }

                                                            ui.separator();
                                                            if selected > 1 {
                                                                // 批量清空（仅含非视图时显示）
                                                                let has_tables = tab.selected_indices.iter().any(|&idx| {
                                                                    tab.table_summaries.get(idx).map_or(false, |s| s.table_type != "VIEW" && s.table_type != "MATERIALIZED VIEW")
                                                                });
                                                                if has_tables {
                                                                    let batch_truncate_label = if tab.database_kind == DatabaseKind::MongoDb { tr!("清空 {} 个集合", selected) } else { tr!("清空 {} 个表", selected) };
                                                                    if ui.button(batch_truncate_label).clicked() {
                                                                        let names: Vec<String> = tab.selected_indices.iter()
                                                                            .filter_map(|&idx| tab.table_summaries.get(idx))
                                                                            .filter(|s| s.table_type != "VIEW" && s.table_type != "MATERIALIZED VIEW")
                                                                            .map(|s| s.name.clone())
                                                                            .collect();
                                                                        let rep_name = names.first().cloned().unwrap_or_default();
                                                                        let title = if kind == DatabaseKind::MongoDb { tr!("清空 {} 个集合", names.len()) } else { tr!("清空 {} 个表", names.len()) };
                                                                        tab.pending_actions.push(SummaryContextAction::DdlDelete(DdlPendingDelete {
                                                                            title: title.into(),
                                                                            name: rep_name.clone(),
                                                                            action: DdlAction::TruncateTable {
                                                                                connection_id: tab.connection_id.clone(),
                                                                                database: tab.database.clone(),
                                                                                schema: tab.schema.clone(),
                                                                                name: rep_name,
                                                                                kind,
                                                                            },
                                                                            confirm_on_enter: false,
                                                                            is_truncate: true,
                                                                            batch_count: names.len(),
                                                                            names,
                                                                        }));
                                                                        ui.close();
                                                                    }
                                                                }
                                                                // 批量删除
                                                                let batch_del_label = if tab.database_kind == DatabaseKind::MongoDb { tr!("删除 {} 个集合", selected) } else { tr!("删除 {} 个表", selected) };
                                                                if ui.button(batch_del_label).clicked() {
                                                                    let names: Vec<String> = tab.selected_indices.iter()
                                                                        .filter_map(|&idx| tab.table_summaries.get(idx))
                                                                        .map(|s| s.name.clone())
                                                                        .collect();
                                                                    let rep_name = names.first().cloned().unwrap_or_default();
                                                                    let title = if kind == DatabaseKind::MongoDb { tr!("删除 {} 个集合", names.len()) } else { tr!("删除 {} 个表", names.len()) };
                                                                    tab.pending_actions.push(SummaryContextAction::DdlDelete(DdlPendingDelete {
                                                                        title: title.into(),
                                                                        name: rep_name.clone(),
                                                                        action: DdlAction::DropTable {
                                                                            connection_id: tab.connection_id.clone(),
                                                                            database: tab.database.clone(),
                                                                            schema: tab.schema.clone(),
                                                                            name: rep_name,
                                                                            is_view,
                                                                            kind,
                                                                        },
                                                                        confirm_on_enter: false,
                                                                        is_truncate: false,
                                                                        batch_count: names.len(),
                                                                        names,
                                                                    }));
                                                                    ui.close();
                                                                }
                                                            } else {
                                                                // 单个清空
                                                                if !is_view {
                                                                    let truncate_label = if kind == DatabaseKind::MongoDb {
                                                                        tr!("清空集合")
                                                                    } else {
                                                                        tr!("清空表")
                                                                    };
                                                                    if ui.button(truncate_label).clicked() {
                                                                        tab.pending_actions.push(SummaryContextAction::DdlDelete(DdlPendingDelete {
                                                                            title: truncate_label.into(),
                                                                            name: row_name.clone(),
                                                                            action: DdlAction::TruncateTable {
                                                                                connection_id: tab.connection_id.clone(),
                                                                                database: tab.database.clone(),
                                                                                schema: tab.schema.clone(),
                                                                                name: row_name.clone(),
                                                                                kind,
                                                                            },
                                                                            confirm_on_enter: false,
                                                                            is_truncate: true,
                                                                            batch_count: 1,
                                                                            names: Vec::new(),
                                                                        }));
                                                                        ui.close();
                                                                    }
                                                                }
                                                                // 单个删除
                                                                let del_label = if is_view {
                                                                    tr!("删除视图")
                                                                } else if kind == DatabaseKind::MongoDb {
                                                                    tr!("删除集合")
                                                                } else {
                                                                    tr!("删除表")
                                                                };
                                                                if ui.button(del_label).clicked() {
                                                                    tab.pending_actions.push(SummaryContextAction::DdlDelete(DdlPendingDelete {
                                                                        title: del_label.into(),
                                                                        name: row_name.clone(),
                                                                        action: DdlAction::DropTable {
                                                                            connection_id: tab.connection_id.clone(),
                                                                            database: tab.database.clone(),
                                                                            schema: tab.schema.clone(),
                                                                            name: row_name.clone(),
                                                                            is_view,
                                                                            kind,
                                                                        },
                                                                        confirm_on_enter: false,
                                                                        is_truncate: false,
                                                                        batch_count: 1,
                                                                        names: Vec::new(),
                                                                    }));
                                                                    ui.close();
                                                                }
                                                            }
                                                            ui.separator();
                                                            // 新建表
                                                            let new_table_label = if kind == DatabaseKind::MongoDb {
                                                                tr!("新建集合")
                                                            } else {
                                                                tr!("新建表")
                                                            };
                                                            if ui.button(new_table_label).clicked() {
                                                                tab.pending_actions.push(SummaryContextAction::NewTable {
                                                                    connection_id: tab.connection_id.clone(),
                                                                    database: tab.database.clone(),
                                                                    schema: tab.schema.clone(),
                                                                });
                                                                ui.close();
                                                            }
                                                            } // end if !is_routine

                                                            // 刷新
                                                            if menu_button_with_shortcut(ui, tr!("刷新"), &format!("{}+R", MOD_KEY)) {
                                                                tab.pending_actions.push(SummaryContextAction::Reload);
                                                                ui.close();
                                                            }
                                                        });
                                                    }
                                                });
                                            }
                                        });
                                });
                                // 写回列宽和拖拽状态，鼠标松开时清除拖拽
                                tab.col_widths = local_widths;
                                tab.resize_drag = if local_resize.is_some() && !ui.input(|i| i.pointer.primary_down()) {
                                    None
                                } else {
                                    local_resize
                                };
                                // 表头悬停时绘制列边界指示线
                                if is_hovering_header && !column_right_edges.is_empty() {
                                    let header_y_range = egui::Rangef::new(header_y_start, header_y_start + 30.0);
                                    if let Some(idx) = hovered_header_col_idx {
                                        if idx < column_right_edges.len() {
                                            header_painter.vline(column_right_edges[idx], header_y_range, Stroke::new(1.0, palette.accent_button_stroke));
                                        }
                                        if idx > 0 && idx - 1 < column_right_edges.len() {
                                            header_painter.vline(column_right_edges[idx - 1], header_y_range, Stroke::new(1.0, palette.accent_button_stroke));
                                        }
                                    }
                                }
                                }); // ScrollArea::horizontal

                                // DDL 面板分隔线拖拽把手：在表格（含滚动条）渲染后注册，
                                // Foreground 层 + 更晚注册确保能选中；把手极窄（6px），
                                // 与线重合于 line_x+2，拖滑块时鼠标不可能误入把手抢 hover
                                if let Some((line_x, full_rect, handle_id)) = ddl_resize_info {
                                    let handle_x0 = line_x + 2.0;
                                    let handle_w = 6.0;
                                    let handle_rect = egui::Rect::from_min_max(
                                        egui::pos2(handle_x0, full_rect.top()),
                                        egui::pos2(handle_x0 + handle_w, full_rect.bottom() - 14.0),
                                    );
                                    let resp = egui::Area::new(handle_id)
                                        .order(egui::Order::Foreground)
                                        .fixed_pos(handle_rect.min)
                                        .default_size(handle_rect.size())
                                        .constrain(false)
                                        .movable(false)
                                        .interactable(false)
                                        .show(ui.ctx(), |ui| {
                                            ui.allocate_rect(
                                                ui.max_rect(),
                                                egui::Sense::drag(),
                                            )
                                        })
                                        .inner;
                                    let hovered = resp.hovered();
                                    let dragged = resp.dragged();
                                    if dragged {
                                        let delta = resp.drag_delta().x;
                                        // 右侧面板：向右拖（delta>0）左边界右移 → 面板变窄，故用减法
                                        let new_width = (tab.ddl_panel_width - delta)
                                            .clamp(150.0, 1000.0);
                                        if new_width != tab.ddl_panel_width {
                                            tab.ddl_panel_width = new_width;
                                            ui.ctx().request_repaint();
                                        }
                                    }
                                    let interacted = hovered || dragged;
                                    if interacted {
                                        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
                                    }
                                    // 拖拽/悬停时线加宽并高亮
                                    let line_width = if interacted { 2.5 } else { 1.0 };
                                    let line_color = if interacted {
                                        palette.accent_button_stroke
                                    } else {
                                        palette.accent_button_stroke.linear_multiply(0.35)
                                    };
                                    let painter = ui.ctx().layer_painter(
                                        egui::LayerId::new(egui::Order::Foreground, egui::Id::new("ddl_panel_resize_line")),
                                    );
                                    painter.line_segment(
                                        [
                                            egui::pos2(handle_x0, full_rect.top() + 4.0),
                                            egui::pos2(handle_x0, full_rect.bottom() - 4.0),
                                        ],
                                        Stroke::new(line_width, line_color),
                                    );
                                }
                        });
                });

                // ── 状态栏 ──
                strip.cell(|ui| {
                    egui::Frame::new()
                        .fill(palette.toolbar_bg)
                        .stroke(Stroke::NONE)
                        .inner_margin(egui::Margin::symmetric(10, 4))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                let label = match (&tab.database_kind, &tab.filter) {
                                    (_, SummaryFilter::Procedures) => tr!("共 {} 个存储过程", total),
                                    (_, SummaryFilter::Functions) => tr!("共 {} 个函数", total),
                                    (DatabaseKind::MongoDb, _) => tr!("共 {} 个集合", total),
                                    (_, _) => tr!("共 {} 个表", total),
                                };
                                ui.label(RichText::new(label).size(fonts.sm).color(palette.weak_text));
                                if selected_count > 0 {
                                    ui.separator();
                                    ui.label(RichText::new(tr!("已选 {} 个", selected_count)).size(fonts.sm).color(palette.weak_text));
                                }
                                if !tab.search_filter.is_empty() {
                                    ui.separator();
                                    ui.label(RichText::new(tr!("筛选 {} 个", sorted_indices.len())).size(fonts.sm).color(palette.weak_text));
                                }
                            });
                        });
                });
            });

        // 懒加载所有未加载的集合统计信息（仅 MongoDB）
        // 启动单个后台任务，按顺序加载所有集合，避免连接池竞争
        if tab.database_kind == DatabaseKind::MongoDb && !tab.loading && !tab.stats_loading {
            let collections: Vec<String> = tab.table_summaries.iter()
                .filter(|s| s.row_count.is_none() && !tab.pending_stats.contains(&s.name))
                .map(|s| s.name.clone())
                .collect();
            if !collections.is_empty() {
                tracing::info!(count = collections.len(), "开始加载集合统计信息");
                for name in &collections {
                    tab.pending_stats.insert(name.clone());
                }
                tab.stats_loading = true;
                let action = SummaryContextAction::LoadCollectionStats {
                    connection_id: tab.connection_id.clone(),
                    database: tab.database.clone(),
                    collections,
                };
                tab.pending_actions.push(action);
            }
        }

        action
    }

    pub(super) fn render_table_tab(ui: &mut egui::Ui, tab: &mut TableTabState, pending_batch_save: bool, colors: &ui_theme::ThemeColors, fonts: &ui_theme::FontSizes) -> TabUiAction {
        tab.committed_edit_this_frame = false;
        let palette = mac_ui_palette_from_ui(ui);
        let show_table_loading = |ui: &mut egui::Ui, label: &str| {
            ui.vertical_centered(|ui| {
                ui.add_space(80.0);
                ui.add(egui::Spinner::new().size(fonts.spinner_size));
                ui.add_space(12.0);
                ui.label(RichText::new(label).color(palette.weak_text));
            });
        };
        let mut action = TabUiAction::None;
        let show_footer = matches!(tab.active_view, TableViewMode::Data)
            && tab.preview.is_some();
        let mut sb = StripBuilder::new(ui)
            .size(Size::exact(38.0))
            .size(Size::remainder());
        if show_footer {
            sb = sb.size(Size::exact(26.0));
        }
        sb.vertical(|mut strip| {
                strip.cell(|ui| {
                    egui::Frame::new()
                        .fill(palette.toolbar_bg)
                        .stroke(Stroke::NONE)
                        .inner_margin(egui::Margin::symmetric(10, 6))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                if locate_icon_button(ui, palette.text)
                                    .on_hover_text(tr!("在侧边栏定位"))
                                    .clicked()
                                {
                                    action = TabUiAction::LocateInSidebar {
                                        connection_id: tab.table.connection_id.clone(),
                                        db_kind: tab.database_kind,
                                        database: tab.table.database.clone(),
                                        schema: tab.table.schema.clone(),
                                        table_name: Some(tab.table.table.clone()),
                                    };
                                }
                                ui.label(
                                    RichText::new(tab.title.as_str())
                                        .strong()
                                        .color(palette.text),
                                );
                                ui.separator();
                                for mode in [
                                    TableViewMode::Data,
                                    TableViewMode::Structure,
                                    TableViewMode::Indexes,
                                    TableViewMode::Definition,
                                ] {
                                    if segment_button(ui, mode.label(), tab.active_view == mode).clicked() {
                                        tab.active_view = mode;
                                        if matches!(mode, TableViewMode::Data)
                                            && tab.preview.as_ref().is_none_or(|p| p.rows.is_empty())
                                            && tab.error.is_none()
                                        {
                                            action = TabUiAction::RefreshActiveTable { reload_definition: true };
                                        }
                                    }
                                }
                            });
                        });
                });

                strip.cell(|ui| {
                    egui::Frame::new()
                        .fill(palette.card_bg)
                        .stroke(Stroke::NONE)
                        .inner_margin(egui::Margin::symmetric(8, 8))
                        .show(ui, |ui| {
                            if let Some(error) = &tab.error {
                                ui.colored_label(palette.danger, error);
                                ui.separator();
                            }

                            match tab.active_view {
                                TableViewMode::Data => {
                                    if tab.preview.is_some() || tab.error.is_some() {
                                        let live_preview_cursor = if tab.preview_limit_enabled
                                            && tab.database_kind == DatabaseKind::MongoDb
                                            && {
                                                let active: Vec<_> = tab.preview_sort.clauses.iter().filter(|c| c.enabled && c.column.is_some()).collect();
                                                active.is_empty()
                                                    || (active.len() == 1 && active[0].column.as_deref() == Some("_id"))
                                            }
                                            && tab.current_page > 0
                                        {
                                            tab.mongo_page_cursors.get(tab.current_page.saturating_sub(1)).map(|s| s.as_str())
                                        } else {
                                            None
                                        };
                                        let live_preview_offset = if !tab.preview_limit_enabled || live_preview_cursor.is_some() {
                                            None
                                        } else {
                                            Some(tab.current_page * tab.preview_page_size.max(1) as usize)
                                        };
                                        let live_preview_limit = if tab.preview_limit_enabled {
                                            Some(tab.preview_page_size.max(1))
                                        } else {
                                            None
                                        };
                                        let live_preview_sql = build_table_preview_display_sql(
                                            tab.database_kind,
                                            &tab.table,
                                            &tab.preview_filter,
                                            &tab.preview_sort,
                                            live_preview_limit,
                                            live_preview_offset,
                                            tab.definition.as_ref(),
                                            live_preview_cursor,
                                        );
                                        let mut column_btn_rect: Option<egui::Rect> = None;
                                        let mut gen_data_btn_rect: Option<egui::Rect> = None;
                                        ui.horizontal(|ui| {
                                            if toolbar_button(ui, tr!("刷新"), ghost_button_style(colors, fonts.md))
                                                .on_hover_text(tr!("刷新 ({}+R)", MOD_KEY))
                                                .clicked()
                                            {
                                                tab.current_page = 0;
                                                tab.mongo_page_cursors.clear();
                                                action =
                                                    TabUiAction::RefreshActiveTable { reload_definition: true };
                                            }
                                            if toolbar_button(ui, tr!("新增"), ghost_button_style(colors, fonts.md)).clicked() {
                                                let columns = table_editable_columns(tab);
                                                tab.pending_insert_row =
                                                    Some(create_empty_insert_row(&columns));
                                                tab.scroll_to_insert_row = true;
                                                tab.selected_preview_row = None;
                                                tab.selected_preview_rows.clear();
                                                tab.selection_anchor_row = None;
                                                tab.editing_cell = columns.first().map(|column| {
                                                    TableCellEditState {
                                                        target: TableEditTarget::PendingInsert,
                                                        column: column.clone(),
                                                        value: String::new(),
                                                        is_null: false,
                                                        original_value: String::new(),
                                                        original_is_null: false,
                                                        focus_requested: true,
                                                    }
                                                });
                                            }
                                            let filter_active = tab.show_preview_filter
                                                || table_filter_summary(&tab.preview_filter)
                                                    .is_some();
                                            let filter_kind = if filter_active {
                                                ghost_selection_button_style(colors, fonts.md)
                                            } else {
                                                ghost_button_style(colors, fonts.md)
                                            };
                                            if toolbar_button(ui, tr!("筛选"), filter_kind).clicked() {
                                                tab.show_preview_filter = !tab.show_preview_filter;
                                                if tab.show_preview_filter {
                                                    tab.show_preview_sort = false;
                                                }
                                            }
                                            let sort_active = tab.show_preview_sort
                                                || table_sort_summary(&tab.preview_sort)
                                                    .is_some();
                                            let sort_kind = if sort_active {
                                                ghost_selection_button_style(colors, fonts.md)
                                            } else {
                                                ghost_button_style(colors, fonts.md)
                                            };
                                            if toolbar_button(ui, tr!("排序"), sort_kind).clicked() {
                                                tab.show_preview_sort = !tab.show_preview_sort;
                                                if tab.show_preview_sort {
                                                    tab.show_preview_filter = false;
                                                }
                                            }
                                            let export_popup_id = egui::Id::new(("export-popup", &tab.id));
                                            let export_btn = toolbar_button(ui, tr!("导出 ▾"), ghost_button_style(colors, fonts.md));
                                            if export_btn.clicked() {
                                                let is_open = egui::Popup::is_id_open(ui.ctx(), export_popup_id);
                                                if is_open {
                                                    egui::Popup::close_id(ui.ctx(), export_popup_id);
                                                } else {
                                                    egui::Popup::open_id(ui.ctx(), export_popup_id);
                                                }
                                            }
                                            popup_below_widget_styled(
                                                ui,
                                                export_popup_id,
                                                &export_btn,
                                                egui::PopupCloseBehavior::CloseOnClickOutside,
                                                |ui| {
                                                    ui.set_min_width(80.0);
                                                    if ui.button("CSV").clicked() {
                                                        action = TabUiAction::ExportActiveResult(ExportFormat::Csv);
                                                        ui.close();
                                                    }
                                                    if ui.button("XLSX").clicked() {
                                                        action = TabUiAction::ExportActiveResult(ExportFormat::Xlsx);
                                                        ui.close();
                                                    }
                                                    let sql_label = if tab.database_kind == DatabaseKind::MongoDb { tr!("脚本") } else { tr!("SQL") };
                                                    if ui.button(sql_label).clicked() {
                                                        action = TabUiAction::ExportActiveResult(ExportFormat::Sql);
                                                        ui.close();
                                                    }
                                                },
                                            );
                                            let all_columns = table_editable_columns(tab);
                                            let column_filter_kind = if !tab.hidden_columns.is_empty() {
                                                ghost_accent_active_button_style(colors, fonts.md)
                                            } else {
                                                ghost_button_style(colors, fonts.md)
                                            };
                                            let column_btn_response = toolbar_button(ui, tr!("列"), column_filter_kind);
                                            if column_btn_response.clicked() {
                                                tab.show_column_filter = !tab.show_column_filter;
                                                if tab.show_column_filter && tab.column_order.is_empty() {
                                                    tab.column_order = all_columns.clone();
                                                }
                                            }
                                            column_btn_rect = Some(column_btn_response.rect);
                                            // 生成数据按钮
                                            let gen_data_btn_response = toolbar_button(ui, tr!("生成数据"), ghost_button_style(colors, fonts.md));
                                            gen_data_btn_rect = Some(gen_data_btn_response.rect);
                                            if gen_data_btn_response.clicked() {
                                                tab.show_generate_data_popup = !tab.show_generate_data_popup;
                                                if tab.show_generate_data_popup {
                                                    tab.generate_data_needs_focus = true;
                                                    tab.generate_data_count.clear();
                                                    tab.generate_data_progress = None;
                                                }
                                            }
                                            let current_edit_changed = tab.editing_cell.as_ref().map_or(false, |edit| {
                                                matches!(edit.target, TableEditTarget::ExistingRow(_))
                                                && (edit.value != edit.original_value || edit.is_null != edit.original_is_null)
                                            });
                                            let has_pending = !tab.pending_cell_changes.is_empty() || current_edit_changed;
                                            if has_pending && !pending_batch_save {
                                                if tab.deferred_save_action {
                                                    tab.deferred_save_action = false;
                                                    action = TabUiAction::SavePendingCellChanges;
                                                }
                                                let editing_active = tab.editing_cell.is_some();
                                                let multiline_active = tab.editing_cell.as_ref().map_or(false, |e| e.value.contains('\n'));
                                                if editing_active && !multiline_active {
                                                    let save_enter = ui.ctx().input(|input| input.key_pressed(egui::Key::Enter));
                                                    if save_enter {
                                                        tab.deferred_save_action = true;
                                                        ui.ctx().input_mut(|input| { input.consume_key(egui::Modifiers::NONE, egui::Key::Enter); });
                                                    }
                                                    let cancel_esc = ui.ctx().input(|input| input.key_pressed(egui::Key::Escape));
                                                    if cancel_esc {
                                                        if let Some(edit) = tab.editing_cell.take() {
                                                            if let TableEditTarget::ExistingRow(row_index) = edit.target {
                                                                tab.pending_cell_changes.remove(&(row_index, edit.column));
                                                            }
                                                        }
                                                    }
                                                } else if !tab.committed_edit_this_frame && !multiline_active {
                                                    let save_enter = ui.ctx().input(|input| input.key_pressed(egui::Key::Enter));
                                                    if save_enter {
                                                        action = TabUiAction::SavePendingCellChanges;
                                                        ui.ctx().input_mut(|input| { input.consume_key(egui::Modifiers::NONE, egui::Key::Enter); });
                                                    }
                                                    let cancel_esc = ui.ctx().input(|input| input.key_pressed(egui::Key::Escape));
                                                    if cancel_esc {
                                                        action = TabUiAction::CancelPendingCellChanges;
                                                    }
                                                }
                                                ui.separator();
                                                if toolbar_button_sized(ui, tr!("✕ 取消 (Esc)"), danger_button_style(colors, fonts.md), Some(90.0), true).clicked() {
                                                    action = TabUiAction::CancelPendingCellChanges;
                                                }
                                                if toolbar_button_sized(ui, tr!("💾 保存 (Enter)"), accent_button_style(colors, fonts.md), Some(90.0), true).clicked() {
                                                    action = TabUiAction::SavePendingCellChanges;
                                                }
                                                {
                                                    let count = tab.pending_cell_changes.len() + if current_edit_changed { 1 } else { 0 };
                                                    ui.label(
                                                        RichText::new(tr!("● {} 处未保存的修改", count))
                                                            .size(palette.fonts.xs)
                                                            .color(palette.danger),
                                                    );
                                                }
                                            }
                                            if tab.pending_insert_row.is_some() {
                                                ui.separator();
                                                if toolbar_button(ui, tr!("✕ 取消新增"), danger_button_style(colors, fonts.md))
                                                    .clicked()
                                                {
                                                    tab.pending_insert_row = None;
                                                    tab.editing_cell = None;
                                                }
                                                if toolbar_button(ui, tr!("💾 保存新增"), accent_button_style(colors, fonts.md)).clicked()
                                                {
                                                    action = TabUiAction::SavePendingInsertRow;
                                                }
                                            }
                                            if let Some(summary) =
                                                table_filter_summary(&tab.preview_filter)
                                            {
                                                ui.small(
                                                    RichText::new(tr!("筛选: {}", summary))
                                                        .color(palette.selection_text),
                                                );
                                            }
                                        });
                                        // 列筛选弹出面板
                                        if tab.show_column_filter {
                                            if let Some(btn_rect) = column_btn_rect {
                                                let all_cols = table_editable_columns(tab);
                                                if tab.column_order.is_empty() {
                                                    tab.column_order = all_cols.clone();
                                                }
                                                let popup_id = egui::Id::new("column-filter-popup");
                                                let panel_width = 200.0_f32;
                                                let item_height = 26.0_f32;
                                                let max_visible = 12;
                                                let visible_count = tab.column_order.len().min(max_visible);
                                                let list_height = visible_count as f32 * item_height;
                                                let popup_pos = egui::pos2(
                                                    btn_rect.left(),
                                                    btn_rect.bottom() + 4.0,
                                                );
                                                let area = egui::Area::new(popup_id)
                                                    .order(egui::Order::Foreground)
                                                    .fixed_pos(popup_pos)
                                                    .interactable(true);
                                                let mut close_popup = false;
                                                let mut reorder_request: Option<(usize, isize)> = None;
                                                area.show(ui.ctx(), |ui| {
                                                    egui::Frame::new()
                                                        .fill(palette.card_bg)
                                                        .stroke(Stroke::new(1.0, palette.border))
                                                        .corner_radius(colors.radius_lg)
                                                        .inner_margin(egui::Margin::same(8))
                                                        .show(ui, |ui| {
                                                            ui.set_width(panel_width);
                                                            ui.horizontal(|ui| {
                                                                ui.strong(tr!("显示列"));
                                                                ui.with_layout(
                                                                    egui::Layout::right_to_left(egui::Align::Center),
                                                                    |ui| {
                                                                        if mini_button(ui, tr!("全不选"), mini_subtle_style(colors, fonts.sm)).clicked() {
                                                                            for col in &tab.column_order {
                                                                                tab.hidden_columns.insert(col.clone());
                                                                            }
                                                                            tab.preview_column_widths.clear();
                                                                        }
                                                                        if mini_button(ui, tr!("全选"), mini_subtle_style(colors, fonts.sm)).clicked() {
                                                                            tab.hidden_columns.clear();
                                                                            tab.preview_column_widths.clear();
                                                                        }
                                                                    },
                                                                );
                                                            });
                                                            ui.add_space(4.0);
                                                            egui::ScrollArea::vertical()
                                                                .max_height(list_height)
                                                                .show(ui, |ui| {
                                                                    let order_len = tab.column_order.len();
                                                                    for i in 0..order_len {
                                                                        let col_name = tab.column_order[i].clone();
                                                                        let mut visible = !tab.hidden_columns.contains(&col_name);
                                                                        ui.horizontal(|ui| {
                                                                            let up_clicked = if i > 0 {
                                                                                mini_button(ui, "▲", mini_subtle_style(colors, fonts.sm)).clicked()
                                                                            } else {
                                                                                ui.add_enabled(false, egui::Button::new(RichText::new("▲").size(palette.fonts.sm).color(palette.weak_text)).fill(palette.subtle_button_bg).stroke(Stroke::new(1.0, palette.subtle_button_stroke)).corner_radius(colors.radius_md).min_size(Vec2::new(34.0, 22.0))).clicked()
                                                                            };
                                                                            let down_clicked = if i + 1 < order_len {
                                                                                mini_button(ui, "▼", mini_subtle_style(colors, fonts.sm)).clicked()
                                                                            } else {
                                                                                ui.add_enabled(false, egui::Button::new(RichText::new("▼").size(palette.fonts.sm).color(palette.weak_text)).fill(palette.subtle_button_bg).stroke(Stroke::new(1.0, palette.subtle_button_stroke)).corner_radius(colors.radius_md).min_size(Vec2::new(34.0, 22.0))).clicked()
                                                                            };
                                                                            if up_clicked {
                                                                                reorder_request = Some((i, -1));
                                                                            }
                                                                            if down_clicked {
                                                                                reorder_request = Some((i, 1));
                                                                            }
                                                                            if ui.checkbox(&mut visible, &col_name).changed() {
                                                                                if visible {
                                                                                    tab.hidden_columns.remove(&col_name);
                                                                                } else {
                                                                                    tab.hidden_columns.insert(col_name.clone());
                                                                                }
                                                                                tab.preview_column_widths.clear();
                                                                            }
                                                                        });
                                                                    }
                                                                });
                                                        });
                                                    // 点击面板外关闭
                                                    let pointer = ui.ctx().input(|i| i.pointer.any_pressed());
                                                    if pointer {
                                                        let panel_rect = ui.min_rect();
                                                        let hover = ui.ctx().input(|i| i.pointer.hover_pos());
                                                        if let Some(pos) = hover {
                                                            if !panel_rect.contains(pos) && !btn_rect.contains(pos) {
                                                                close_popup = true;
                                                            }
                                                        }
                                                    }
                                                });
                                                if let Some((idx, delta)) = reorder_request {
                                                    let new_idx = idx as isize + delta;
                                                    if new_idx >= 0 && (new_idx as usize) < tab.column_order.len() {
                                                        tab.column_order.swap(idx, new_idx as usize);
                                                        tab.preview_column_widths.clear();
                                                    }
                                                }
                                                if close_popup {
                                                    tab.show_column_filter = false;
                                                    tab.preview_column_widths.clear();
                                                }
                                            }
                                        }
                                        // 生成数据弹出面板
                                        if tab.show_generate_data_popup {
                                            if let Some(btn_rect) = gen_data_btn_rect {
                                                let area_id = egui::Id::new("generate_data_popup");
                                                let mut close_gen_popup = false;
                                                egui::Area::new(area_id)
                                                    .order(egui::Order::Foreground)
                                                    .fixed_pos(egui::pos2(
                                                        btn_rect.left(),
                                                        btn_rect.bottom() + 4.0,
                                                    ))
                                                    .show(ui.ctx(), |ui| {
                                                        egui::Frame::new()
                                                            .fill(palette.card_bg)
                                                            .stroke(Stroke::new(1.0, palette.border))
                                                            .corner_radius(colors.radius_lg)
                                                            .inner_margin(egui::Margin::same(8))
                                                            .show(ui, |ui| {
                                                                ui.set_min_width(320.0);
                                                                if tab.generate_data_running {
                                                                    // 进度状态
                                                                    ui.label(RichText::new(tr!("正在生成测试数据...")).strong());
                                                                    ui.add_space(8.0);
                                                                    if let Some(ref progress) = tab.generate_data_progress {
                                                                        let fraction = if progress.total > 0 {
                                                                            progress.completed as f32 / progress.total as f32
                                                                        } else {
                                                                            0.0
                                                                        };
                                                                        ui.add(egui::ProgressBar::new(fraction).show_percentage());
                                                                        ui.label(format!("{}/{}", progress.completed, progress.total));
                                                                    }
                                                                    ui.add_space(8.0);
                                                                    if toolbar_button(ui, tr!("停止"), subtle_button_style(colors, fonts.md)).clicked() {
                                                                        action = TabUiAction::GenerateData;
                                                                    }
                                                                } else if let Some(ref progress) = tab.generate_data_progress {
                                                                    // 完成状态
                                                                    ui.label(RichText::new(
                                                                        tr!("已生成 {} 条测试数据", progress.completed)
                                                                    ).strong());
                                                                    ui.add_space(4.0);
                                                                    ui.label(RichText::new(tr!("数据为随机测试数据")).small().color(palette.weak_text));
                                                                    ui.add_space(8.0);
                                                                    if toolbar_button(ui, tr!("再次生成"), primary_button_style(colors, fonts.md)).clicked() {
                                                                        tab.generate_data_progress = None;
                                                                    }
                                                                    // 点击外部关闭
                                                                    let pointer = ui.ctx().input(|i| i.pointer.any_pressed());
                                                                    if pointer {
                                                                        let panel_rect = ui.min_rect();
                                                                        let hover = ui.ctx().input(|i| i.pointer.hover_pos());
                                                                        if let Some(pos) = hover {
                                                                            if !panel_rect.contains(pos) && !btn_rect.contains(pos) {
                                                                                close_gen_popup = true;
                                                                            }
                                                                        }
                                                                    }
                                                                } else {
                                                                    // 配置状态
                                                                    ui.label(RichText::new(tr!("生成测试数据")).strong());
                                                                    ui.add_space(8.0);
                                                                    ui.horizontal(|ui| {
                                                                        ui.label(tr!("生成数量"));
                                                                        // 仅过滤非数字字符，保留用户输入
                                                                        let filtered: String = tab.generate_data_count.chars().filter(|c| c.is_ascii_digit()).collect();
                                                                        if filtered != tab.generate_data_count {
                                                                            tab.generate_data_count = filtered;
                                                                        }
                                                                        // 临时修改样式，让输入框在浅色模式下有明显边框
                                                                        let orig_stroke = ui.visuals().widgets.inactive.bg_stroke;
                                                                        ui.visuals_mut().widgets.inactive.bg_stroke = Stroke::new(1.0, palette.border);
                                                                        ui.visuals_mut().widgets.hovered.bg_stroke = Stroke::new(1.0, palette.border);
                                                                        ui.visuals_mut().widgets.active.bg_stroke = Stroke::new(1.0, palette.border);
                                                                        let text_edit = egui::TextEdit::singleline(&mut tab.generate_data_count)
                                                                            .desired_width(80.0);
                                                                        let response = ui.add(text_edit);
                                                                        ui.visuals_mut().widgets.inactive.bg_stroke = orig_stroke;
                                                                        ui.visuals_mut().widgets.hovered.bg_stroke = orig_stroke;
                                                                        ui.visuals_mut().widgets.active.bg_stroke = orig_stroke;
                                                                        if tab.generate_data_needs_focus {
                                                                            response.request_focus();
                                                                            tab.generate_data_needs_focus = false;
                                                                        }
                                                                        ui.label(tr!("行"));
                                                                    });
                                                                    // 列约束配置
                                                                    if let Some(ref def) = tab.definition {
                                                                        let constrainable: Vec<_> = def.columns.iter().collect();
                                                                        if !constrainable.is_empty() {
                                                                            ui.add_space(8.0);
                                                                            ui.horizontal(|ui| {
                                                                                ui.label(RichText::new(tr!("列约束")).strong());
                                                                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                                                                    if mini_button(ui, tr!("清除全部"), mini_subtle_style(colors, fonts.sm)).clicked() {
                                                                                        tab.generate_data_constraints.clear();
                                                                                        tab.generate_data_default_columns.clear();
                                                                                        tab.generate_data_expanded_col = None;
                                                                                        tab.generate_data_edit_state = None;
                                                                                    }
                                                                                });
                                                                            });
                                                                            ui.add_space(4.0);
                                                                            egui::ScrollArea::vertical()
                                                                                .id_salt("gen_constraints_scroll")
                                                                                .max_height(200.0)
                                                                                .show(ui, |ui| {
                                                                                    for col in &constrainable {
                                                                                        let col_name = &col.name;
                                                                                        let has_constraint = tab.generate_data_constraints.contains_key(col_name);
                                                                                        let is_expanded = tab.generate_data_expanded_col.as_deref() == Some(col_name.as_str());
                                                                                        ui.horizontal(|ui| {
                                                                                            ui.label(RichText::new(col_name).strong());
                                                                                            ui.label(RichText::new(&col.data_type).small().color(palette.weak_text));
                                                                                            // NULL 开关（仅 nullable 列可操作）
                                                                                            if col.nullable {
                                                                                                let mut allow_null = tab.generate_data_null_columns.contains(col_name);
                                                                                                let resp = ui.checkbox(&mut allow_null, tr!("允许NULL值"));
                                                                                                if resp.changed() {
                                                                                                    if allow_null {
                                                                                                        tab.generate_data_null_columns.insert(col_name.clone());
                                                                                                    } else {
                                                                                                        tab.generate_data_null_columns.remove(col_name);
                                                                                                    }
                                                                                                }
                                                                                            } else {
                                                                                                ui.add_enabled(false, egui::Checkbox::new(&mut false, tr!("允许NULL值")));
                                                                                            }
                                                                                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                                                                                let is_default = tab.generate_data_default_columns.contains(col_name);
                                                                                                if has_constraint || is_default {
                                                                                                    if mini_button(ui, "×", mini_danger_style(colors, fonts.sm)).clicked() {
                                                                                                        tab.generate_data_constraints.remove(col_name);
                                                                                                        tab.generate_data_default_columns.remove(col_name);
                                                                                                        tab.generate_data_edit_state = None;
                                                                                                        if is_expanded {
                                                                                                            tab.generate_data_expanded_col = None;
                                                                                                        }
                                                                                                    }
                                                                                                    if has_constraint {
                                                                                                        let summary = tab.generate_data_constraints.get(col_name)
                                                                                                            .map(|c| Self::constraint_summary(c))
                                                                                                            .unwrap_or_default();
                                                                                                        ui.label(RichText::new(summary).small().color(palette.weak_text));
                                                                                                    } else if is_default {
                                                                                                        ui.label(RichText::new(tr!("使用默认值")).small().color(palette.weak_text));
                                                                                                    }
                                                                                                } else if !is_expanded {
                                                                                                    if mini_button(ui, tr!("设置"), mini_accent_style(colors, fonts.sm)).clicked() {
                                                                                                        tab.generate_data_expanded_col = Some(col_name.clone());
                                                                                                        let dt = col.data_type.to_lowercase();
                                                                                                        let is_num = dt.contains("int") || dt.contains("serial")
                                                                                                            || dt.contains("float") || dt.contains("double")
                                                                                                            || dt.contains("decimal") || dt.contains("numeric")
                                                                                                            || dt.contains("real");
                                                                                                        let mut state = ConstraintEditState::default();
                                                                                                        if tab.generate_data_default_columns.contains(col_name) {
                                                                                                            state.kind = 3;
                                                                                                        } else if !is_num { state.kind = 1; }
                                                                                                        tab.generate_data_edit_state = Some((col_name.clone(), state));
                                                                                                    }
                                                                                                } else {
                                                                                                    if mini_button(ui, tr!("收起"), mini_subtle_style(colors, fonts.sm)).clicked() {
                                                                                                        tab.generate_data_expanded_col = None;
                                                                                                        tab.generate_data_edit_state = None;
                                                                                                    }
                                                                                                }
                                                                                            });
                                                                                        });
                                                                                        // 展开的约束编辑面板
                                                                                        if is_expanded {
                                                                                            let dt = col.data_type.to_lowercase();
                                                                                            let is_numeric = dt.contains("int") || dt.contains("serial")
                                                                                                || dt.contains("float") || dt.contains("double")
                                                                                                || dt.contains("decimal") || dt.contains("numeric")
                                                                                                || dt.contains("real");
                                                                                            // 取出编辑状态到局部变量，避免借用冲突
                                                                                            let mut edit_state = if let Some((ref name, _)) = tab.generate_data_edit_state {
                                                                                                if name == col_name {
                                                                                                    tab.generate_data_edit_state.take().map(|(_, s)| s)
                                                                                                } else {
                                                                                                    None
                                                                                                }
                                                                                            } else {
                                                                                                None
                                                                                            };
                                                                                            let mut apply_clicked = false;
                                                                                            if let Some(ref mut es) = edit_state {
                                                                                                let mut kinds: Vec<(u8, &str)> = Vec::new();
                                                                                                kinds.push((3, tr!("使用默认值")));
                                                                                                if is_numeric {
                                                                                                    kinds.push((0, tr!("范围")));
                                                                                                }
                                                                                                kinds.push((1, tr!("枚举")));
                                                                                                kinds.push((2, tr!("正则")));
                                                                                                // 约束类型选择行
                                                                                                ui.horizontal(|ui| {
                                                                                                    for (kind_id, label) in &kinds {
                                                                                                        let is_selected = es.kind == *kind_id;
                                                                                                        let btn = egui::SelectableLabel::new(is_selected, *label);
                                                                                                        if ui.add(btn).clicked() && !is_selected {
                                                                                                            es.kind = *kind_id;
                                                                                                        }
                                                                                                    }
                                                                                                });
                                                                                                // 根据选中类型显示编辑区域
                                                                                                match es.kind {
                                                                                                    0 if is_numeric => {
                                                                                                        let orig_stroke = ui.visuals().widgets.inactive.bg_stroke;
                                                                                                        ui.visuals_mut().widgets.inactive.bg_stroke = Stroke::new(1.0, palette.border);
                                                                                                        ui.visuals_mut().widgets.hovered.bg_stroke = Stroke::new(1.0, palette.border);
                                                                                                        ui.visuals_mut().widgets.active.bg_stroke = Stroke::new(1.0, palette.border);
                                                                                                        ui.horizontal(|ui| {
                                                                                                            ui.label(tr!("最小值"));
                                                                                                            let min_filtered: String = es.range_min.chars().filter(|c| c.is_ascii_digit() || *c == '-' || *c == '.').collect();
                                                                                                            if es.range_min != min_filtered { es.range_min = min_filtered; }
                                                                                                            ui.add(egui::TextEdit::singleline(&mut es.range_min).desired_width(60.0));
                                                                                                            ui.label(tr!("最大值"));
                                                                                                            let max_filtered: String = es.range_max.chars().filter(|c| c.is_ascii_digit() || *c == '-' || *c == '.').collect();
                                                                                                            if es.range_max != max_filtered { es.range_max = max_filtered; }
                                                                                                            ui.add(egui::TextEdit::singleline(&mut es.range_max).desired_width(60.0));
                                                                                                        });
                                                                                                        ui.visuals_mut().widgets.inactive.bg_stroke = orig_stroke;
                                                                                                        ui.visuals_mut().widgets.hovered.bg_stroke = orig_stroke;
                                                                                                        ui.visuals_mut().widgets.active.bg_stroke = orig_stroke;
                                                                                                    }
                                                                                                    1 => {
                                                                                                        let orig_stroke = ui.visuals().widgets.inactive.bg_stroke;
                                                                                                        ui.visuals_mut().widgets.inactive.bg_stroke = Stroke::new(1.0, palette.border);
                                                                                                        ui.visuals_mut().widgets.hovered.bg_stroke = Stroke::new(1.0, palette.border);
                                                                                                        ui.visuals_mut().widgets.active.bg_stroke = Stroke::new(1.0, palette.border);
                                                                                                        ui.add(
                                                                                                            egui::TextEdit::multiline(&mut es.enum_text)
                                                                                                                .desired_rows(2)
                                                                                                                .desired_width(280.0)
                                                                                                                .hint_text(RichText::new(tr!("值列表（逗号分隔）")).color(ui.visuals().weak_text_color())),
                                                                                                        );
                                                                                                        ui.visuals_mut().widgets.inactive.bg_stroke = orig_stroke;
                                                                                                        ui.visuals_mut().widgets.hovered.bg_stroke = orig_stroke;
                                                                                                        ui.visuals_mut().widgets.active.bg_stroke = orig_stroke;
                                                                                                    }
                                                                                                    2 => {
                                                                                                        let orig_stroke = ui.visuals().widgets.inactive.bg_stroke;
                                                                                                        ui.visuals_mut().widgets.inactive.bg_stroke = Stroke::new(1.0, palette.border);
                                                                                                        ui.visuals_mut().widgets.hovered.bg_stroke = Stroke::new(1.0, palette.border);
                                                                                                        ui.visuals_mut().widgets.active.bg_stroke = Stroke::new(1.0, palette.border);
                                                                                                        let mut test_clicked = false;
                                                                                                        ui.horizontal(|ui| {
                                                                                                            ui.add(
                                                                                                                egui::TextEdit::singleline(&mut es.regex_pattern)
                                                                                                                    .desired_width(200.0)
                                                                                                                    .hint_text(RichText::new(tr!("正则表达式")).color(ui.visuals().weak_text_color())),
                                                                                                            );
                                                                                                            test_clicked = mini_button(ui, tr!("测试"), mini_accent_style(colors, fonts.sm)).clicked();
                                                                                                        });
                                                                                                        ui.visuals_mut().widgets.inactive.bg_stroke = orig_stroke;
                                                                                                        ui.visuals_mut().widgets.hovered.bg_stroke = orig_stroke;
                                                                                                        ui.visuals_mut().widgets.active.bg_stroke = orig_stroke;
                                                                                                        // 点击测试按钮时生成并存储示例
                                                                                                        if test_clicked && !es.regex_pattern.is_empty() {
                                                                                                            let seed = Self::make_seed(0, col_name);
                                                                                                            let mut examples = Vec::new();
                                                                                                            for i in 0..3u64 {
                                                                                                                if let Some(s) = Self::generate_from_regex(&es.regex_pattern, seed.wrapping_add(i * 9973)) {
                                                                                                                    examples.push(s);
                                                                                                                }
                                                                                                            }
                                                                                                            tab.generate_data_regex_tests.insert(col_name.clone(), examples);
                                                                                                        }
                                                                                                        // 持久显示已存储的示例
                                                                                                        if let Some(examples) = tab.generate_data_regex_tests.get(col_name) {
                                                                                                            if !examples.is_empty() {
                                                                                                                ui.label(
                                                                                                                    RichText::new(tr!("示例: {}", examples.join(", ")))
                                                                                                                        .small()
                                                                                                                        .color(palette.weak_text),
                                                                                                                );
                                                                                                            }
                                                                                                        }
                                                                                                    }
                                                                                                    _ => {}
                                                                                                }
                                                                                                // 应用按钮
                                                                                                ui.horizontal(|ui| {
                                                                                                    if mini_button(ui, tr!("应用"), mini_accent_style(colors, fonts.sm)).clicked() {
                                                                                                        apply_clicked = true;
                                                                                                    }
                                                                                                });
                                                                                            }
                                                                                            // 处理应用点击
                                                                                            if apply_clicked {
                                                                                                if let Some(es) = edit_state.take() {
                                                                                                    if es.kind == 3 {
                                                                                                        // 使用默认值：设置 use_default，移除已有约束
                                                                                                        tab.generate_data_default_columns.insert(col_name.clone());
                                                                                                        tab.generate_data_constraints.remove(col_name);
                                                                                                        tab.generate_data_expanded_col = None;
                                                                                                    } else {
                                                                                                        // 选择约束类型时，取消使用默认值
                                                                                                        tab.generate_data_default_columns.remove(col_name);
                                                                                                        let constraint = match es.kind {
                                                                                                            0 if is_numeric => {
                                                                                                                let min_val = es.range_min.parse::<f64>().unwrap_or(0.0);
                                                                                                                let max_val = es.range_max.parse::<f64>().unwrap_or(0.0);
                                                                                                                if min_val > max_val {
                                                                                                                    tab.generate_data_edit_state = Some((col_name.clone(), es));
                                                                                                                    None
                                                                                                                } else {
                                                                                                                    Some(ColumnConstraint::Range {
                                                                                                                        min: es.range_min,
                                                                                                                        max: es.range_max,
                                                                                                                    })
                                                                                                                }
                                                                                                            },
                                                                                                            1 => {
                                                                                                                let vals: Vec<String> = es.enum_text.split(',')
                                                                                                                    .map(|s| s.trim().to_string())
                                                                                                                    .filter(|s| !s.is_empty())
                                                                                                                    .collect();
                                                                                                                if vals.is_empty() { None } else { Some(ColumnConstraint::Enum(vals)) }
                                                                                                            }
                                                                                                            2 => {
                                                                                                                if es.regex_pattern.is_empty() { None }
                                                                                                                else { Some(ColumnConstraint::Regex(es.regex_pattern)) }
                                                                                                            }
                                                                                                            _ => None,
                                                                                                        };
                                                                                                        if let Some(c) = constraint {
                                                                                                            tab.generate_data_constraints.insert(col_name.clone(), c);
                                                                                                            tab.generate_data_expanded_col = None;
                                                                                                        }
                                                                                                    }
                                                                                                }
                                                                                            } else if let Some(state) = edit_state {
                                                                                                tab.generate_data_edit_state = Some((col_name.clone(), state));
                                                                                            }
                                                                                            ui.add_space(4.0);
                                                                                        }
                                                                                    }
                                                                                });
                                                                        }
                                                                    }
                                                                    ui.add_space(8.0);
                                                                    let count_valid = tab.generate_data_count.parse::<usize>().map_or(false, |n| n > 0);
                                                                    let btn_kind = if count_valid { primary_button_style(colors, fonts.md) } else { subtle_button_style(colors, fonts.md) };
                                                                    if toolbar_button(ui, tr!("开始生成"), btn_kind).clicked() && count_valid {
                                                                        action = TabUiAction::GenerateData;
                                                                    }
                                                                    // 点击外部关闭
                                                                    let pointer = ui.ctx().input(|i| i.pointer.any_pressed());
                                                                    if pointer {
                                                                        let panel_rect = ui.min_rect();
                                                                        let hover = ui.ctx().input(|i| i.pointer.hover_pos());
                                                                        if let Some(pos) = hover {
                                                                            if !panel_rect.contains(pos) && !btn_rect.contains(pos) {
                                                                                close_gen_popup = true;
                                                                            }
                                                                        }
                                                                    }
                                                                }
                                                            });
                                                    });
                                                if close_gen_popup {
                                                    tab.show_generate_data_popup = false;
                                                }
                                            }
                                        }
                                        let available_columns = table_filter_columns(tab);
                                        ensure_table_filter_column(
                                            &mut tab.preview_filter,
                                            &available_columns,
                                        );
                                        ensure_table_sort_column(
                                            &mut tab.preview_sort,
                                            &available_columns,
                                        );
                                        if tab.show_preview_filter
                                        {
                                            ui.add_space(6.0);
                                            egui::Frame::new()
                                                .fill(palette.search_bg)
                                                .stroke(Stroke::NONE)
                                                .corner_radius(colors.radius_lg)
                                                .inner_margin(egui::Margin::symmetric(8, 8))
                                                .show(ui, |ui| {
                                                    ui.horizontal(|ui| {
                                                        if mini_button(ui, tr!("应用"), mini_borderless_style(colors, fonts.md, colors.accent_button_text))
                                                            .on_hover_text(tr!("应用筛选 ({}+R)", MOD_KEY))
                                                            .clicked()
                                                        {
                                                            tab.current_page = 0;
                                                            tab.mongo_page_cursors.clear();
                                                            action = TabUiAction::RecordFilterHistory {
                                                                connection_id: tab.table.connection_id.clone(),
                                                                database: tab.table.database.clone(),
                                                                schema: tab.table.schema.clone(),
                                                                table: tab.table.table.clone(),
                                                                state: tab.preview_filter.clone(),
                                                            };
                                                        }
                                                        if mini_button(ui, tr!("清空"), mini_borderless_style(colors, fonts.md, colors.danger_button_text)).clicked()
                                                        {
                                                            tab.preview_filter =
                                                                TableFilterState::default();
                                                            ensure_table_filter_column(
                                                                &mut tab.preview_filter,
                                                                &available_columns,
                                                            );
                                                            tab.current_page = 0;
                                                            tab.mongo_page_cursors.clear();
                                                            action =
                                                                TabUiAction::RefreshActiveTable {
                                                                    reload_definition: false,
                                                                };
                                                        }
                                                        if mini_button(ui, tr!("隐藏面板"), mini_borderless_style(colors, fonts.md, colors.hide_button_text)).clicked()
                                                        {
                                                            tab.show_preview_filter = false;
                                                        }
                                                        ui.add_space(6.0);
                                                        if mini_button(ui, tr!("历史"), mini_borderless_style(colors, fonts.md, colors.index_badge)).clicked()
                                                        {
                                                            action = TabUiAction::ToggleFilterHistory;
                                                        }
                                                    });
                                                    ui.add_space(8.0);
                                                    let mut pending_remove_clause = None;
                                                    let mut add_clause = false;
                                                    let clause_count = tab.preview_filter.clauses.len();
                                                    for (index, clause) in
                                                        tab.preview_filter.clauses.iter_mut().enumerate()
                                                    {
                                                        if index > 0 {
                                                            ui.add_space(6.0);
                                                        }
                                                        ui.horizontal_wrapped(|ui| {
                                                            if index == 0 {
                                                                let first_items: Vec<(&str, bool)> = vec![(tr!("首个"), true)];
                                                                toolbar_dropdown(
                                                                    ui,
                                                                    egui::Id::new(format!("table-filter-first-{}", tab.title)),
                                                                    tr!("首个"),
                                                                    72.0,
                                                                    &first_items,
                                                                );
                                                            } else {
                                                                let joiner_items: Vec<(&str, bool)> = TableFilterJoiner::ALL
                                                                    .iter()
                                                                    .map(|j| (j.label(), *j == clause.joiner))
                                                                    .collect();
                                                                if let Some(sel) = toolbar_dropdown(
                                                                    ui,
                                                                    egui::Id::new(format!("table-filter-joiner-{}-{}", tab.title, index)),
                                                                    clause.joiner.label(),
                                                                    72.0,
                                                                    &joiner_items,
                                                                ) {
                                                                    clause.joiner = TableFilterJoiner::ALL[sel];
                                                                }
                                                            }
                                                            let column_label = clause.column.clone().unwrap_or_else(|| tr!("选择列").into());
                                                            let column_items: Vec<(String, bool)> = available_columns
                                                                .iter()
                                                                .map(|c| (c.clone(), clause.column.as_ref() == Some(c)))
                                                                .collect();
                                                            let column_items_ref: Vec<(&str, bool)> = column_items.iter().map(|(s, b)| (s.as_str(), *b)).collect();
                                                            if let Some(sel) = toolbar_dropdown(
                                                                ui,
                                                                egui::Id::new(format!("table-filter-column-{}-{}", tab.title, index)),
                                                                &column_label,
                                                                140.0,
                                                                &column_items_ref,
                                                            ) {
                                                                clause.column = Some(available_columns[sel].clone());
                                                                clause.column_type = tab.definition.as_ref().and_then(|def| {
                                                                    def.columns.iter().find(|c| c.name == available_columns[sel]).map(|c| c.data_type.clone())
                                                                });
                                                            }
                                                            let operator_items: Vec<(&str, bool)> = TableFilterOperator::ALL
                                                                .iter()
                                                                .map(|op| (op.label(), *op == clause.operator))
                                                                .collect();
                                                            if let Some(sel) = toolbar_dropdown(
                                                                ui,
                                                                egui::Id::new(format!("table-filter-operator-{}-{}", tab.title, index)),
                                                                clause.operator.label(),
                                                                110.0,
                                                                &operator_items,
                                                            ) {
                                                                clause.operator = TableFilterOperator::ALL[sel];
                                                            }
                                                            // 浅色模式下给输入框加边框
                                                            let prev_inactive_stroke = ui.style().visuals.widgets.inactive.bg_stroke;
                                                            ui.style_mut().visuals.widgets.inactive.bg_stroke = Stroke::new(1.0, palette.border);
                                                            if clause.operator == TableFilterOperator::Custom {
                                                                let value_resp = ui.add_sized(
                                                                    [360.0, 22.0],
                                                                    TextEdit::singleline(&mut clause.value)
                                                                        .hint_text(RichText::new(tr!("输入原始条件")).color(ui.visuals().weak_text_color())),
                                                                );
                                                                release_text_edit_on_outside_click(ui, &value_resp, None);
                                                            } else if clause.operator.uses_secondary_value() {
                                                                let start_resp = ui.add_sized(
                                                                    [150.0, 22.0],
                                                                    TextEdit::singleline(&mut clause.value)
                                                                        .hint_text(RichText::new(tr!("起始值")).color(ui.visuals().weak_text_color())),
                                                                );
                                                                release_text_edit_on_outside_click(ui, &start_resp, None);
                                                                ui.small(
                                                                    RichText::new(tr!("到"))
                                                                        .color(palette.weak_text),
                                                                );
                                                                let end_resp = ui.add_sized(
                                                                    [150.0, 22.0],
                                                                    TextEdit::singleline(
                                                                        &mut clause.second_value,
                                                                    )
                                                                    .hint_text(RichText::new(tr!("结束值")).color(ui.visuals().weak_text_color())),
                                                                );
                                                                release_text_edit_on_outside_click(ui, &end_resp, None);
                                                            } else if clause.operator.uses_primary_value() {
                                                                let has_suggestions = clause.column.as_ref()
                                                                    .and_then(|col| tab.filter_value_suggestions.get(col))
                                                                    .map(|v| !v.is_empty())
                                                                    .unwrap_or(false);
                                                                let popup_id = egui::Id::new(format!("filter-val-popup-{}-{}", tab.title, index));
                                                                let resp = ui.add_sized(
                                                                    [240.0, 22.0],
                                                                    TextEdit::singleline(&mut clause.value)
                                                                        .hint_text(RichText::new(clause.operator.value_hint()).color(ui.visuals().weak_text_color())),
                                                                );
                                                                release_text_edit_on_outside_click(ui, &resp, None);
                                                                if has_suggestions {
                                                                    // 点击输入框切换下拉
                                                                    if resp.clicked() {
                                                                        if egui::Popup::is_id_open(ui.ctx(), popup_id) {
                                                                            egui::Popup::close_id(ui.ctx(), popup_id);
                                                                        } else {
                                                                            egui::Popup::open_id(ui.ctx(), popup_id);
                                                                        }
                                                                    }
                                                                    // 输入时自动打开下拉
                                                                    if resp.changed() && !egui::Popup::is_id_open(ui.ctx(), popup_id) {
                                                                        egui::Popup::open_id(ui.ctx(), popup_id);
                                                                    }
                                                                    let filter_text = clause.value.to_ascii_uppercase();
                                                                    if let Some(vals) = clause.column.as_ref().and_then(|col| tab.filter_value_suggestions.get(col)) {
                                                                        let has_matches = filter_text.is_empty()
                                                                            || vals.iter().any(|(v, _)| v.to_ascii_uppercase().contains(&filter_text));
                                                                        if !has_matches && egui::Popup::is_id_open(ui.ctx(), popup_id) {
                                                                            egui::Popup::close_id(ui.ctx(), popup_id);
                                                                        }
                                                                        popup_below_widget_styled(ui, popup_id, &resp, egui::PopupCloseBehavior::CloseOnClick, |ui| {
                                                                            ui.set_min_width(220.0);
                                                                            for (val, _) in vals {
                                                                                if !filter_text.is_empty() && !val.to_ascii_uppercase().contains(&filter_text) {
                                                                                    continue;
                                                                                }
                                                                                if ui.selectable_label(false, val).clicked() {
                                                                                    clause.value.clone_from(val);
                                                                                    egui::Popup::close_id(ui.ctx(), popup_id);
                                                                                }
                                                                            }
                                                                        });
                                                                    }
                                                                }
                                                            } else {
                                                                ui.small(
                                                                    RichText::new(tr!("当前条件无需输入值"))
                                                                        .color(palette.weak_text),
                                                                );
                                                            }
                                                            ui.style_mut().visuals.widgets.inactive.bg_stroke = prev_inactive_stroke;
                                                            let toggle_label = if clause.enabled { "✓" } else { "⊘" };
                                                            let toggle_style = if clause.enabled {
                                                                mini_accent_style(colors, fonts.sm)
                                                            } else {
                                                                mini_subtle_style(colors, fonts.sm)
                                                            };
                                                            let toggle_btn = mini_button(ui, toggle_label, toggle_style);
                                                            let check_hint = if clause.enabled { tr!("已启用") } else { tr!("已禁用") };
                                                            if toggle_btn.on_hover_text(check_hint).clicked() {
                                                                clause.enabled = !clause.enabled;
                                                            }
                                                            let add_enabled = clause_count < 8;
                                                            let add_btn = ui.add_enabled_ui(add_enabled, |ui| {
                                                                mini_button(ui, "+", mini_subtle_style(colors, fonts.sm))
                                                            }).inner;
                                                            if add_enabled && add_btn.on_hover_text(tr!("新增条件")).clicked()
                                                            {
                                                                add_clause = true;
                                                            }
                                                            if mini_button(
                                                                    ui,
                                                                    "−",
                                                                    mini_subtle_style(colors, fonts.sm),
                                                                )
                                                                .clicked()
                                                            {
                                                                pending_remove_clause = Some(index);
                                                            }
                                                        });
                                                    }
                                                    if add_clause {
                                                        let mut clause = tab
                                                            .preview_filter
                                                            .clauses
                                                            .last()
                                                            .cloned()
                                                            .unwrap_or_default();
                                                        clause.joiner = TableFilterJoiner::And;
                                                        clause.enabled = true;
                                                        if clause.column.is_none() {
                                                            clause.column = available_columns.first().cloned();
                                                        }
                                                        clause.column_type = clause.column.as_ref().and_then(|col_name| {
                                                            tab.definition.as_ref().and_then(|def| {
                                                                def.columns.iter().find(|c| &c.name == col_name).map(|c| c.data_type.clone())
                                                            })
                                                        });
                                                        clause.value.clear();
                                                        clause.second_value.clear();
                                                        tab.preview_filter.clauses.push(clause);
                                                    }
                                                    if let Some(index) = pending_remove_clause {
                                                        tab.preview_filter.clauses.remove(index);
                                                        if tab.preview_filter.clauses.is_empty() {
                                                            tab.preview_filter
                                                                .clauses
                                                                .push(TableFilterClause::default());
                                                        }
                                                        ensure_table_filter_column(
                                                            &mut tab.preview_filter,
                                                            &available_columns,
                                                        );
                                                    }
                                                    ui.add_space(12.0);
                                                    egui::Frame::new()
                                                        .fill(palette.card_bg)
                                                        .stroke(Stroke::new(
                                                            1.0,
                                                            palette.soft_border,
                                                        ))
                                                        .corner_radius(colors.radius_lg)
                                                        .inner_margin(egui::Margin { left: 0, right: 0, top: 0, bottom: 4 })
                                                        .show(ui, |ui| {
                                                            ui.horizontal(|ui| {
                                                                let copy_btn = mini_button(ui, tr!("📋 复制"), mini_borderless_style(colors, fonts.sm, colors.subtle_button_text));
                                                                if copy_btn.clicked() {
                                                                    show_copied_tooltip(ui, copy_btn.rect.center());
                                                                    action =
                                                                        TabUiAction::CopyTextToClipboard {
                                                                            text: live_preview_sql
                                                                                .clone(),
                                                                            status_message:
                                                                                tr!("已复制预览语句")
                                                                                    .into(),
                                                                        };
                                                                }
                                                                if tab
                                                                    .last_preview_sql
                                                                    .as_ref()
                                                                    .is_some_and(|sql| sql != &live_preview_sql)
                                                                {
                                                                    ui.small(
                                                                        RichText::new(tr!("未应用"))
                                                                            .color(palette.selection_text),
                                                                    );
                                                                }
                                                            });
                                                            egui::Frame::new()
                                                                .inner_margin(egui::Margin::same(6))
                                                                .show(ui, |ui| {
                                                                    let mut sql_text = live_preview_sql.clone();
                                                                    ui.add(
                                                                        TextEdit::multiline(
                                                                            &mut sql_text,
                                                                        )
                                                                        .font(
                                                                            egui::TextStyle::Monospace,
                                                                        )
                                                                        .desired_width(f32::INFINITY)
                                                                        .desired_rows(2)
                                                                        .frame(false),
                                                                    );
                                                                });
                                                        });
                                                });
                                        }
                                        if tab.show_preview_sort {
                                            ui.add_space(6.0);
                                            egui::Frame::new()
                                                .fill(palette.search_bg)
                                                .stroke(Stroke::NONE)
                                                .corner_radius(colors.radius_lg)
                                                .inner_margin(egui::Margin::symmetric(8, 8))
                                                .show(ui, |ui| {
                                                    ui.horizontal(|ui| {
                                                        if mini_button(ui, tr!("应用"), mini_borderless_style(colors, fonts.md, colors.accent_button_text)).on_hover_text(tr!("应用排序 ({}+R)", MOD_KEY))
                                                        .clicked()
                                                        {
                                                            tab.current_page = 0;
                                                            tab.mongo_page_cursors.clear();
                                                            action = TabUiAction::RecordSortHistory {
                                                                connection_id: tab.table.connection_id.clone(),
                                                                database: tab.table.database.clone(),
                                                                schema: tab.table.schema.clone(),
                                                                table: tab.table.table.clone(),
                                                                state: tab.preview_sort.clone(),
                                                            };
                                                        }
                                                        if mini_button(ui, tr!("清空"), mini_borderless_style(colors, fonts.md, colors.danger_button_text)).clicked()
                                                        {
                                                            clear_table_sort_state(&mut tab.preview_sort);
                                                            tab.current_page = 0;
                                                            tab.mongo_page_cursors.clear();
                                                            action =
                                                                TabUiAction::RefreshActiveTable {
                                                                    reload_definition: false,
                                                                };
                                                        }
                                                        if mini_button(ui, tr!("隐藏面板"), mini_borderless_style(colors, fonts.md, colors.hide_button_text)).clicked()
                                                        {
                                                            tab.show_preview_sort = false;
                                                        }
                                                        ui.add_space(6.0);
                                                        if mini_button(ui, tr!("历史"), mini_borderless_style(colors, fonts.md, colors.index_badge)).clicked()
                                                        {
                                                            action = TabUiAction::ToggleSortHistory;
                                                        }
                                                    });
                                                    ui.add_space(8.0);
                                                    let mut pending_remove = None;
                                                    let mut add_clause = false;
                                                    let clause_count = tab.preview_sort.clauses.len();
                                                    if clause_count == 0 {
                                                        if mini_button(ui, tr!("添加排序字段"), mini_subtle_style(colors, fonts.sm)).clicked() {
                                                            add_clause = true;
                                                        }
                                                    }
                                                    for (index, clause) in
                                                        tab.preview_sort.clauses.iter_mut().enumerate()
                                                    {
                                                        if index > 0 {
                                                            ui.add_space(6.0);
                                                        }
                                                        ui.horizontal_wrapped(|ui| {
                                                            let column_label = clause.column.clone().unwrap_or_else(|| tr!("选择列").into());
                                                            let column_items: Vec<(String, bool)> = available_columns
                                                                .iter()
                                                                .map(|c| (c.clone(), clause.column.as_ref() == Some(c)))
                                                                .collect();
                                                            let column_items_ref: Vec<(&str, bool)> = column_items.iter().map(|(s, b)| (s.as_str(), *b)).collect();
                                                            if let Some(sel) = toolbar_dropdown(
                                                                ui,
                                                                egui::Id::new(format!("table-sort-column-{}-{}", tab.title, index)),
                                                                &column_label,
                                                                140.0,
                                                                &column_items_ref,
                                                            ) {
                                                                clause.column = Some(available_columns[sel].clone());
                                                            }
                                                            let dir_label = if clause.descending { tr!("降序") } else { tr!("升序") };
                                                            let dir_items: Vec<(&str, bool)> = vec![
                                                                (tr!("升序"), !clause.descending),
                                                                (tr!("降序"), clause.descending),
                                                            ];
                                                            if let Some(sel) = toolbar_dropdown(
                                                                ui,
                                                                egui::Id::new(format!("table-sort-dir-{}-{}", tab.title, index)),
                                                                dir_label,
                                                                72.0,
                                                                &dir_items,
                                                            ) {
                                                                clause.descending = sel == 1;
                                                            }
                                                            let toggle_label = if clause.enabled { "✓" } else { "⊘" };
                                                            let toggle_style = if clause.enabled {
                                                                mini_accent_style(colors, fonts.sm)
                                                            } else {
                                                                mini_subtle_style(colors, fonts.sm)
                                                            };
                                                            let toggle_btn = mini_button(ui, toggle_label, toggle_style);
                                                            let check_hint = if clause.enabled { tr!("已启用") } else { tr!("已禁用") };
                                                            if toggle_btn.on_hover_text(check_hint).clicked() {
                                                                clause.enabled = !clause.enabled;
                                                            }
                                                            let add_enabled = clause_count < 8;
                                                            let add_btn = ui.add_enabled_ui(add_enabled, |ui| {
                                                                mini_button(ui, "+", mini_subtle_style(colors, fonts.sm))
                                                            }).inner;
                                                            if add_enabled && add_btn.clicked() {
                                                                add_clause = true;
                                                            }
                                                            if mini_button(ui, "−", mini_subtle_style(colors, fonts.sm)).clicked() {
                                                                pending_remove = Some(index);
                                                            }
                                                        });
                                                    }
                                                    if let Some(idx) = pending_remove {
                                                        tab.preview_sort.clauses.remove(idx);
                                                        if tab.preview_sort.clauses.is_empty() {
                                                            tab.preview_sort.clauses.push(TableSortClause::default());
                                                        }
                                                    }
                                                    if add_clause && tab.preview_sort.clauses.len() < 8 {
                                                        tab.preview_sort.clauses.push(TableSortClause::default());
                                                    }
                                                    ui.add_space(12.0);
                                                    egui::Frame::new()
                                                        .fill(palette.card_bg)
                                                        .stroke(Stroke::new(
                                                            1.0,
                                                            palette.soft_border,
                                                        ))
                                                        .corner_radius(colors.radius_lg)
                                                        .inner_margin(egui::Margin { left: 0, right: 0, top: 0, bottom: 4 })
                                                        .show(ui, |ui| {
                                                            ui.horizontal(|ui| {
                                                                let copy_btn = mini_button(ui, tr!("📋 复制"), mini_borderless_style(colors, fonts.sm, colors.subtle_button_text));
                                                                if copy_btn.clicked() {
                                                                    show_copied_tooltip(ui, copy_btn.rect.center());
                                                                    action =
                                                                        TabUiAction::CopyTextToClipboard {
                                                                            text: live_preview_sql
                                                                                .clone(),
                                                                            status_message:
                                                                                tr!("已复制预览语句")
                                                                                    .into(),
                                                                        };
                                                                }
                                                                if tab
                                                                    .last_preview_sql
                                                                    .as_ref()
                                                                    .is_some_and(|sql| sql != &live_preview_sql)
                                                                {
                                                                    ui.small(
                                                                        RichText::new(tr!("未应用"))
                                                                            .color(palette.selection_text),
                                                                    );
                                                                }
                                                            });
                                                            egui::Frame::new()
                                                                .inner_margin(egui::Margin::same(6))
                                                                .show(ui, |ui| {
                                                                    let mut sql_text = live_preview_sql.clone();
                                                                    ui.add(
                                                                        TextEdit::multiline(
                                                                            &mut sql_text,
                                                                        )
                                                                        .font(
                                                                            egui::TextStyle::Monospace,
                                                                        )
                                                                        .desired_width(f32::INFINITY)
                                                                        .desired_rows(2)
                                                                        .frame(false),
                                                                    );
                                                                });
                                                        });
                                                });
                                        }
                                        if let Some(preview) = &mut tab.preview {
                                            ui.data_mut(|data| {
                                                data.insert_temp(
                                                    egui::Id::new("table-preview-meta"),
                                                    (
                                                        preview.columns.len(),
                                                        preview.elapsed_ms,
                                                    ),
                                                );
                                            });
                                            ui.add_space(6.0);
                                            ui.separator();
                                            ui.add_space(6.0);
                                            let table_action = render_editable_table(ui, tab);
                                            if !matches!(table_action, TabUiAction::None) {
                                                action = table_action;
                                            }
                                        }
                                    } else if tab.error.is_none() {
                                        show_table_loading(ui, tr!("正在加载表数据..."));
                                        ui.data_mut(|data| {
                                            data.insert_temp(
                                                egui::Id::new("table-preview-meta"),
                                                (0usize, 0u128),
                                            );
                                        });
                                    } else {
                                        ui.label(tr!("暂无预览数据"));
                                        ui.data_mut(|data| {
                                            data.insert_temp(
                                                egui::Id::new("table-preview-meta"),
                                                (0usize, 0u128),
                                            );
                                        });
                                    }
                                }
                                TableViewMode::Structure => {
                                    let structure_action = render_structure_view(ui, tab, colors, fonts);
                                    if !matches!(structure_action, TabUiAction::None) {
                                        action = structure_action;
                                    }
                                }
                                TableViewMode::Indexes => {
                                    let indexes_action = render_indexes_view(ui, tab, colors, fonts);
                                    if !matches!(indexes_action, TabUiAction::None) {
                                        action = indexes_action;
                                    }
                                }
                                TableViewMode::Definition => {
                                    if let Some(definition) = &tab.definition {
                                        if let Some(create_sql) = &definition.create_sql {
                                            if let Some(sql) = render_definition_sql_view(
                                                ui,
                                                &tab.title,
                                                create_sql,
                                                colors,
                                                fonts,
                                                tab.database_kind,
                                            ) {
                                                action = TabUiAction::OpenSqlInNewQuery {
                                                    connection_id: tab.table.connection_id.clone(),
                                                    database: tab.table.database.clone(),
                                                    sql,
                                                };
                                            }
                                        } else {
                                            ui.label(tr!("当前对象没有可展示的 DDL"));
                                        }
                                    } else if tab.error.is_none() {
                                        show_table_loading(ui, tr!("正在加载 DDL..."));
                                    } else {
                                        ui.label(tr!("暂无 DDL"));
                                    }
                                }
                            }
                        });
                });

                if show_footer {
                strip.cell(|ui| {
                    let row_count = tab.preview.as_ref().map(|item| item.rows.len()).unwrap_or(0);
                    let page_size = if tab.preview_limit_enabled {
                        tab.preview_page_size.max(1) as u32
                    } else {
                        u32::MAX
                    };
                    let (result_column_count, result_elapsed_ms) = ui
                        .data(|data| {
                            data.get_temp::<(usize, u128)>(egui::Id::new("table-preview-meta"))
                        })
                        .unwrap_or((0, 0));
                    ui.horizontal(|ui| {
                        let total_pages = if row_count == 0 {
                            1
                        } else {
                            ((row_count as f64) / (page_size as f64)).ceil() as usize
                        };
                        let _current_page = tab.current_page.min(total_pages.saturating_sub(1));
                        let mut footer_refresh_requested = false;

                        let page_size = if tab.preview_limit_enabled {
                            tab.preview_page_size.max(1) as usize
                        } else {
                            usize::MAX
                        };
                        let current_page = tab.current_page;
                        let row_count = tab.preview.as_ref().map(|p| p.rows.len()).unwrap_or(0);
                        // Last page detection: fewer rows than page_size means no more data
                        let last_page = row_count < page_size;

                        // << first page
                        let first_enabled = current_page > 0;
                        let first_btn = ui.add_enabled_ui(first_enabled, |ui| {
                            mini_button(ui, "<<", mini_subtle_style(colors, fonts.sm))
                        });
                        let first_hover = first_btn.response.clone();
                        if first_btn.inner.clicked() {
                            tab.current_page = 0;
                            tab.mongo_page_cursors.clear();
                            footer_refresh_requested = true;
                        }
                        first_hover.on_hover_ui(|ui| {
                            ui.small(RichText::new(tr!("跳到首页")).color(palette.weak_text));
                        });

                        // < prev page
                        let prev_enabled = current_page > 0;
                        let prev_btn = ui.add_enabled_ui(prev_enabled, |ui| {
                            mini_button(ui, "<", mini_subtle_style(colors, fonts.sm))
                        });
                        let prev_hover = prev_btn.response.clone();
                        if prev_btn.inner.clicked() {
                            tab.current_page = current_page.saturating_sub(1);
                            footer_refresh_requested = true;
                        }
                        prev_hover.on_hover_ui(|ui| {
                            ui.small(
                                RichText::new(if prev_enabled {
                                    tr!("跳到第 {} 页", current_page)
                                } else {
                                    tr!("已在第一页").to_string()
                                })
                                .color(palette.weak_text),
                            );
                        });

                        ui.label(
                            RichText::new(tr!("第 {} 页", current_page + 1))
                                .size(fonts.sm)
                                .color(palette.weak_text),
                        );
                        ui.separator();

                        // > next page
                        let next_enabled = !last_page;
                        let next_btn = ui.add_enabled_ui(next_enabled, |ui| {
                            mini_button(ui, ">", mini_subtle_style(colors, fonts.sm))
                        });
                        let next_hover = next_btn.response.clone();
                        if next_btn.inner.clicked() {
                            tab.current_page = current_page + 1;
                            footer_refresh_requested = true;
                        }
                        next_hover.on_hover_ui(|ui| {
                            ui.small(
                                RichText::new(if next_enabled {
                                    tr!("跳到第 {} 页", current_page + 2)
                                } else {
                                    tr!("已在最后一页").to_string()
                                })
                                .color(palette.weak_text),
                            );
                        });

                        // >> last page — always disabled (unknown total)
                        let last_btn = ui.add_enabled_ui(false, |ui| {
                            mini_button(ui, ">>", mini_subtle_style(colors, fonts.sm))
                        });
                        let last_hover = last_btn.response.clone();
                        last_hover.on_hover_ui(|ui| {
                            ui.small(RichText::new(tr!("总页数未知，无法跳到最后一页")).color(palette.weak_text));
                        });

                        ui.separator();
                        ui.label(RichText::new(tr!("记录 {}", row_count)).size(palette.fonts.sm).color(palette.weak_text));
                        ui.separator();
                        ui.label(
                            RichText::new(tr!("列 {}", result_column_count)).size(palette.fonts.sm).color(palette.weak_text),
                        );
                        ui.separator();
                        ui.label(
                            RichText::new(tr!("耗时 {} ms", result_elapsed_ms)).size(palette.fonts.sm).color(palette.weak_text),
                        );
                        ui.separator();
                        let prev_text_color = ui.visuals().override_text_color;
                        ui.visuals_mut().override_text_color = Some(palette.weak_text);
                        let limit_changed = ui
                            .add_sized([48.0, 22.0], egui::Checkbox::new(&mut tab.preview_limit_enabled, tr!("限制")))
                            .changed();
                        let page_size_changed = ui
                            .add_enabled_ui(tab.preview_limit_enabled, |ui| {
                                ui.visuals_mut().override_text_color = Some(palette.weak_text);
                                ui.add_sized(
                                    [64.0, 22.0],
                                    egui::DragValue::new(&mut tab.preview_page_size)
                                        .range(1..=100_000)
                                        .speed(1.0),
                                )
                            })
                            .inner
                            .changed();
                        ui.visuals_mut().override_text_color = prev_text_color;
                        ui.add_space(2.0);
                        ui.label(RichText::new(tr!("条记录（每页）")).size(palette.fonts.sm).color(palette.weak_text));
                        ui.add_space(2.0);
                        let gear_popup_id = egui::Id::new("footer_gear_popup");
                        let gear_btn = ui.add_sized(
                            [22.0, 22.0],
                            egui::Button::new(RichText::new("⚙").size(palette.fonts.lg).color(palette.weak_text))
                                .fill(Color32::TRANSPARENT),
                        );
                        if gear_btn.clicked() {
                            egui::Popup::toggle_id(ui.ctx(), gear_popup_id);
                        }
                        popup_below_widget_styled(
                            ui,
                            gear_popup_id,
                            &gear_btn,
                            egui::PopupCloseBehavior::CloseOnClickOutside,
                            |ui| {
                            ui.set_min_width(140.0);
                            if ui.button(tr!("重置为 1000")).clicked() {
                                tab.preview_limit_enabled = true;
                                tab.preview_page_size = 1000;
                                footer_refresh_requested = true;
                                ui.close();
                            }
                            if ui
                                .button(if tab.preview_limit_enabled {
                                    tr!("关闭限制")
                                } else {
                                    tr!("开启限制")
                                })
                                .clicked()
                            {
                                tab.preview_limit_enabled = !tab.preview_limit_enabled;
                                if !tab.preview_limit_enabled {
                                    tab.current_page = 0;
                                    tab.mongo_page_cursors.clear();
                                }
                                footer_refresh_requested = true;
                                ui.close();
                            }
                            if ui.button(tr!("刷新数据")).clicked() {
                                footer_refresh_requested = true;
                                ui.close();
                            }
                        });
                        if limit_changed || page_size_changed || footer_refresh_requested {
                            action = TabUiAction::RefreshActiveTable {
                                reload_definition: false,
                            };
                        }
                    });
                });
                } // end if show_footer
            });
        action
    }

}
