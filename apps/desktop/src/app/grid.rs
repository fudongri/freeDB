//! 结果/表数据网格：单元格渲染、选区、编辑提交、搜索与排序。
//!
//! 从 app/mod.rs 拆出的纯渲染与状态辅助函数。

use super::*;
use super::table_view::*;
use super::style::*;
use i18n::tr;

pub(super) fn render_result_table(
    ui: &mut egui::Ui,
    tab_id: &str,
    result: &mut QueryResult,
    result_serial: u64,
    sort_state: &mut TableSortState,
    sql_driven_sort: bool,
    selected_columns: &mut BTreeSet<usize>,
    column_selection_anchor: &mut Option<usize>,
    selected_rows: &mut BTreeSet<usize>,
    selected_row: &mut Option<usize>,
    selection_anchor: &mut Option<usize>,
    search: &mut TableSearchState,
    column_order: &mut Vec<String>,
    column_drag: &mut Option<TableColumnDragState>,
    result_column_widths: &mut Option<Vec<f32>>,
    result_column_resize_drag: &mut Option<(usize, f32)>,
    row_number_width: &mut f32,
    row_num_resize_drag: &mut Option<f32>,
    cell_selection_anchor: &mut Option<(usize, usize)>,
    cell_selection_current: &mut Option<(usize, usize)>,
    cell_selection_drag_started: &mut bool,
) -> ResultTableActionResult {
    let palette = mac_ui_palette_from_ui(ui);
    // 结果页切换/重新执行后，序列号变化，丢弃上一页遗留的内联编辑器
    let readonly_edit_key = egui::Id::new(("query-cell-readonly-edit", tab_id));
    if ui
        .data(|data| data.get_temp::<QueryCellReadOnlyEditState>(readonly_edit_key))
        .is_some_and(|state| state.result_serial != result_serial)
    {
        ui.data_mut(|data| data.remove::<QueryCellReadOnlyEditState>(readonly_edit_key));
    }
    if result.columns.is_empty() {
        ui.label(tr!("当前语句没有结果集"));
        return ResultTableActionResult { sort_click: None, action: TabUiAction::None };
    }

    // Recompute search matches when needed
    if search.open && search.needs_recompute {
        search.needs_recompute = false;
        search.matches = compute_search_matches(&search.committed_keyword, &result.columns, &result.rows, search.use_regex);
        search.match_set = search.matches.iter().copied().collect();
        search.current_index = clamp_search_index(search.current_index, search.matches.len());
        if !search.matches.is_empty() {
            search.scroll_to_row = Some(search.matches[0].0);
        }
    }
    let current_match_pos = search.matches.get(search.current_index).copied();

    let viewport_width = ui.available_width().max(0.0);
    let viewport_height = ui.available_height().max(220.0);
    let sort_click_result = None;

    // 按 column_order 排序的列列表
    let display_columns: Vec<String> = if column_order.is_empty() {
        result.columns.clone()
    } else {
        let all_set: BTreeSet<&String> = result.columns.iter().collect();
        let mut ordered: Vec<String> = column_order
            .iter()
            .filter(|c| all_set.contains(c))
            .cloned()
            .collect();
        // 追加新列（不在 column_order 中的）
        for col in &result.columns {
            if !column_order.contains(col) {
                ordered.push(col.clone());
            }
        }
        ordered
    };

    let pending_header_copy: Cell<Option<(TableHeaderCopyAction, String, Option<String>)>> = Cell::new(None);
    let pending_row_action: Cell<Option<TabUiAction>> = Cell::new(None);

    egui::Frame::new()
        .fill(palette.card_bg)
        .stroke(Stroke::NONE)
        .show(ui, |ui| {
            ui.set_width(viewport_width);
            ui.set_min_height(viewport_height);
            if search.open {
                let match_count = search.matches.len();
                render_table_search_bar(ui, &palette, search, match_count);
                ui.add_space(2.0);
            }
            let scroll_target_row = search.scroll_to_row.take();
            let mut selected_sort = None;
            let ctx = ui.ctx().clone();
            let modifiers = ctx.input(|input| input.modifiers);
            let ctrl_held = modifiers.ctrl || modifiers.command;
            let mut column_widths = if let Some(w) = result_column_widths {
                if w.len() == display_columns.len() { w.clone() } else { estimate_query_column_widths(&display_columns, &result.rows) }
            } else {
                estimate_query_column_widths(&display_columns, &result.rows)
            };
            // 行号列宽度自适应
            let auto_rn_width = estimate_row_number_width(result.rows.len()).max(42.0);
            if (*row_number_width - 42.0).abs() < 0.1 || (*row_number_width - auto_rn_width).abs() < 0.1 {
                *row_number_width = auto_rn_width;
            }
            let mut header_cell_rects: Vec<egui::Rect> = Vec::with_capacity(display_columns.len());
            let mut sort_click_result = None;
            let mut sa_result = egui::ScrollArea::horizontal()
                .id_salt(format!(
                    "result-grid-{}-{}",
                    result.columns.len(),
                    result.rows.len()
                ))
                .auto_shrink([false, false])
                .scroll_source(egui::scroll_area::ScrollSource { drag: false, ..Default::default() })
                .show(ui, |ui| {
                    // 保存 clip_rect 供后续边缘检测使用
                    let scroll_clip_rect = ui.clip_rect();
                    ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
                    let header_y_start = ui.cursor().top();
                    let painter = ui.painter().clone();
                    let mut column_right_edges: Vec<f32> = vec![];
                    let mut is_hovering_header = false;
                    let mut hovered_header_col_idx: Option<usize> = None;
                    let mut table = TableBuilder::new(ui)
                        .vscroll(true)
                        .striped(true)
                        .resizable(false)
                        .drag_to_scroll(false)
                        .cell_layout(egui::Layout::left_to_right(egui::Align::Center).with_cross_align(egui::Align::Center))
                        .cell_layout(egui::Layout::left_to_right(egui::Align::Center));
                    if let Some(row_idx) = scroll_target_row {
                        table = table.scroll_to_row(row_idx, Some(egui::Align::Center));
                    }
                    // Row number column
                    table = table.column(
                        egui_extras::Column::initial(*row_number_width)
                            .at_least(42.0)
                            .clip(true),
                    );
                    for width in column_widths.iter() {
                        table = table.column(
                            egui_extras::Column::initial(*width)
                                .at_least(72.0)
                                .clip(true),
                        );
                    }
                    // 用纯展示空列补齐剩余宽度，避免最后一个真实数据列被强制拉伸。
                    table = table.column(
                        egui_extras::Column::remainder()
                            .at_least(0.0)
                            .clip(true),
                    );
                    let table = table
                        .header(30.0, |mut header| {
                            // Row number header
                            header.col(|ui| {
                                let (_, clicked, _, _) = table_header_cell(ui, &palette, "#", false, None, false, false, None, false, false);
                                if clicked {
                                    select_all_query_rows(selected_rows, selected_row, selection_anchor, result.rows.len());
                                    // 全选/取消全选行时清除列选中
                                    selected_columns.clear();
                                    *column_selection_anchor = None;
                                    ui.ctx().request_repaint();
                                }
                                // Cmd+A → 全选行（无矩形选区时）
                                if should_table_handle_select_all(ui.ctx()) && ui.input(|i| i.modifiers.command && i.key_pressed(egui::Key::A)) {
                                    if cell_selection_anchor.is_none() {
                                        select_all_query_rows(selected_rows, selected_row, selection_anchor, result.rows.len());
                                        selected_columns.clear();
                                        *column_selection_anchor = None;
                                    }
                                }
                                let cell_rect = ui.max_rect();
                                column_right_edges.push(cell_rect.right() - 1.0);
                                if ui.input(|i| i.pointer.hover_pos()).map_or(false, |p| cell_rect.contains(p)) { is_hovering_header = true; hovered_header_col_idx = Some(0); }
                                let resize_handle_x = cell_rect.right() - 3.0;
                                let resize_handle_rect = egui::Rect::from_min_max(
                                    egui::pos2(resize_handle_x, cell_rect.top()),
                                    cell_rect.right_bottom(),
                                );
                                let pointer_pos = ui.input(|i| i.pointer.latest_pos());
                                let on_resize_handle = pointer_pos.map_or(false, |p| resize_handle_rect.contains(p));
                                let pointer_down = ui.input(|i| i.pointer.primary_down());
                                let just_pressed = ui.input(|i| i.pointer.primary_pressed());
                                let is_resizing_row_num = row_num_resize_drag.is_some();
                                if on_resize_handle || is_resizing_row_num {
                                    ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeColumn);
                                }
                                if on_resize_handle && just_pressed {
                                    *row_num_resize_drag = Some(pointer_pos.unwrap().x);
                                }
                                if let Some(start_x) = *row_num_resize_drag {
                                    if pointer_down {
                                        if let Some(pos) = pointer_pos {
                                            let delta = pos.x - start_x;
                                            *row_number_width = (*row_number_width + delta).max(42.0);
                                            *row_num_resize_drag = Some(pos.x);
                                            ctx.request_repaint();
                                        }
                                    }
                                }
                            });
                            for (col_idx, column) in display_columns.iter().enumerate() {
                                header.col(|ui| {
                                    let cell_rect = ui.max_rect();
                                    column_right_edges.push(cell_rect.right() - 1.0);
                                    if ui.input(|i| i.pointer.hover_pos()).map_or(false, |p| cell_rect.contains(p)) { is_hovering_header = true; hovered_header_col_idx = Some(col_idx + 1); }
                                    let is_dragged = column_drag.as_ref().map_or(false, |d| d.source_index == col_idx);
                                    let has_column_values = !result.rows.is_empty();
                                    let (sort_choice, clicked, cell_dragged, copy_action) = table_header_cell(
                                        ui,
                                        &palette,
                                        column,
                                        true,
                                        sort_indicator(sort_state, column),
                                        false,
                                        is_dragged,
                                        None,
                                        has_column_values,
                                        false,
                                    );
                                    if let Some(choice) = sort_choice {
                                        selected_sort = Some((column.clone(), choice));
                                    }
                                    if let Some(act) = copy_action {
                                        pending_header_copy.set(Some((act, column.clone(), None)));
                                    }
                                    if clicked {
                                        if modifiers.shift {
                                            extend_column_selection(selected_columns, column_selection_anchor, col_idx);
                                        } else if ctrl_held {
                                            toggle_column_selection(selected_columns, column_selection_anchor, col_idx);
                                        } else {
                                            set_single_column_selection(selected_columns, column_selection_anchor, col_idx);
                                        }
                                        // 选列时清除行选中
                                        *selected_row = None;
                                        selected_rows.clear();
                                        *selection_anchor = None;
                                        ui.ctx().request_repaint();
                                    }
                                    // 列宽调整手柄（表头右侧拖拽）
                                    let resize_handle_x = cell_rect.right() - 3.0;
                                    let resize_handle_rect = egui::Rect::from_min_max(
                                        egui::pos2(resize_handle_x, cell_rect.top()),
                                        cell_rect.right_bottom(),
                                    );
                                    let pointer_pos = ui.input(|i| i.pointer.latest_pos());
                                    let on_resize_handle = pointer_pos.map_or(false, |p| resize_handle_rect.contains(p));
                                    let pointer_down = ui.input(|i| i.pointer.primary_down());
                                    let just_pressed = ui.input(|i| i.pointer.primary_pressed());
                                    let is_resizing_this = result_column_resize_drag
                                        .as_ref()
                                        .map_or(false, |(rc, _)| *rc == col_idx);
                                    if on_resize_handle || is_resizing_this {
                                        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeColumn);
                                    }
                                    if on_resize_handle && just_pressed {
                                        *result_column_resize_drag = Some((col_idx, pointer_pos.unwrap().x));
                                    }
                                    if let Some((resize_col, start_x)) = *result_column_resize_drag {
                                        if resize_col == col_idx && pointer_down {
                                            if let Some(pos) = pointer_pos {
                                                let delta = pos.x - start_x;
                                                if col_idx < column_widths.len() {
                                                    column_widths[col_idx] = (column_widths[col_idx] + delta).max(40.0);
                                                    *result_column_resize_drag = Some((col_idx, pos.x));
                                                    ctx.request_repaint();
                                                }
                                            }
                                        }
                                    }
                                    // 拖拽开始（列宽调整时不触发）
                                    if cell_dragged && column_drag.is_none() && result_column_resize_drag.is_none() {
                                        let initial_x = cell_rect.left();
                                        *column_drag = Some(TableColumnDragState::new(col_idx, col_idx, initial_x));
                                    }
                                    header_cell_rects.push(cell_rect);
                                });
                            }
                            header.col(|ui| {
                                table_filler_header_cell(ui, &palette);
                            });
                        });
                        // 在表头悬停时绘制悬浮列的左右边界线
                        if is_hovering_header && !column_right_edges.is_empty() {
                            let header_y_range = egui::Rangef::new(header_y_start, header_y_start + 30.0);
                            if let Some(idx) = hovered_header_col_idx {
                                if idx < column_right_edges.len() {
                                    painter.vline(column_right_edges[idx], header_y_range, Stroke::new(1.0, palette.accent_button_stroke));
                                }
                                if idx > 0 && idx - 1 < column_right_edges.len() {
                                    painter.vline(column_right_edges[idx - 1], header_y_range, Stroke::new(1.0, palette.accent_button_stroke));
                                }
                            }
                        }
                        let _body_output = table
                        .body(|body| {
                            let _body_start_1 = std::time::Instant::now();
                            let mut _row_count_1 = 0usize;
                            body.rows(28.0, result.rows.len(), |mut row_ui| {
                                _row_count_1 += 1;
                                let index = row_ui.index();
                                let row_selected = query_row_is_selected(selected_rows, selected_row, index);
                                let fill = table_row_fill(&palette, index, row_selected, false);
                                // Row number cell
                                row_ui.col(|ui| {
                                    let row_num_value = QueryCellValue::Text(format!("{}", index + 1));
                                    let (response, _, _) = render_table_body_interactive_cell(
                                        ui,
                                        &palette,
                                        fill,
                                        &row_num_value,
                                        false,
                                        row_selected,
                                        false,
                                        false,
                                        false,
                                        "",
                                        false, false, false, false, "", false,
                                        None,
                                    );
                                    let modifiers = ui.ctx().input(|input| input.modifiers);
                                    if response.clicked() {
                                        if modifiers.shift {
                                            extend_query_selection(selected_rows, selected_row, selection_anchor, index);
                                        } else if modifiers.ctrl || modifiers.command {
                                            toggle_query_selection(selected_rows, selected_row, selection_anchor, index);
                                        } else {
                                            set_single_query_selection(selected_rows, selected_row, selection_anchor, index);
                                        }
                                        // 选行时清除列选中
                                        selected_columns.clear();
                                        *column_selection_anchor = None;
                                        ui.ctx().request_repaint();
                                    }
                                    response.context_menu(|ui| {
                                        ctx_menu_style(ui);
                                        let selected_indices = query_selected_row_indices(selected_rows, selected_row, index);
                                        let copy_label = if selected_indices.len() > 1 {
                                            tr!("复制选中 {} 条数据", selected_indices.len())
                                        } else {
                                            tr!("复制数据").into()
                                        };
                                        ctx_menu_button(ui, copy_label, |ui| {
                                            if ui.button(tr!("带表头复制")).clicked() {
                                                pending_row_action.set(Some(TabUiAction::CopyQueryRowsAsTsv(selected_indices.clone(), display_columns.clone(), true)));
                                                ui.close();
                                            }
                                            if ui.button(tr!("不带表头复制")).clicked() {
                                                pending_row_action.set(Some(TabUiAction::CopyQueryRowsAsTsv(selected_indices.clone(), display_columns.clone(), false)));
                                                ui.close();
                                            }
                                        });
                                        if ui.button(tr!("复制为 JSON")).clicked() {
                                            pending_row_action.set(Some(TabUiAction::CopyQueryRowsAsJson(selected_indices, display_columns.clone())));
                                            ui.close();
                                        }
                                    });
                                });
                                let row = &result.rows[index];
                                for (col_idx, column) in display_columns.iter().enumerate() {
                                    row_ui.col(|ui| {
                                        let column_selected = selected_columns.contains(&col_idx);
                                        let search_highlight = search.open && search.match_set.contains(&(index, col_idx));
                                        let is_current_match = current_match_pos == Some((index, col_idx));
                                        let cell_value = row.get(column).unwrap_or(&QueryCellValue::Null);
                                        let in_selection = query_cell_in_selection(*cell_selection_anchor, *cell_selection_current, index, col_idx);
                                        // 只读结果也允许进入内联编辑态：可拖选/复制，修改不会保存
                                        let editor_state = ui.data(|data| {
                                            data.get_temp::<QueryCellReadOnlyEditState>(readonly_edit_key)
                                        });
                                        if let Some(mut state) = editor_state.filter(|state| {
                                            state.result_serial == result_serial
                                                && state.row_index == index
                                                && state.column == *column
                                        }) {
                                            // 刚打开的这一帧不判定失焦，避免编辑器一出现就关闭
                                            let just_opened = state.focus_requested;
                                            let editor_fill = table_active_cell_fill(&palette, fill, false, false);
                                            ui.painter().rect_filled(
                                                table_cell_fill_rect(ui.max_rect(), false),
                                                0.0,
                                                editor_fill,
                                            );
                                            let inner = egui::Frame::new()
                                                .fill(Color32::TRANSPARENT)
                                                .stroke(Stroke::new(1.0, palette.selection_stroke))
                                                .inner_margin(egui::Margin::ZERO)
                                                .show(ui, |ui| {
                                                    ui.set_min_height(28.0);
                                                    egui::TextEdit::singleline(&mut state.input)
                                                        .id(egui::Id::new((
                                                            "query-cell-readonly-edit-widget",
                                                            tab_id,
                                                            index,
                                                            column,
                                                        )))
                                                        .frame(false)
                                                        .margin(egui::Margin::symmetric(4, 1))
                                                        .desired_width(ui.available_width().max(24.0))
                                                        .show(ui)
                                                });
                                            let mut output = inner.inner;
                                            if state.focus_requested {
                                                output.response.request_focus();
                                                let cursor = egui::text::CCursor::new(state.input.chars().count());
                                                output.state.cursor.set_char_range(Some(egui::text::CCursorRange::one(cursor)));
                                                output.state.store(ui.ctx(), output.response.id);
                                                state.focus_requested = false;
                                            }
                                            let response = output.response;
                                            let esc = ui.input_mut(|input| {
                                                input.consume_key(egui::Modifiers::NONE, egui::Key::Escape)
                                            });
                                            let enter = ui.input_mut(|input| {
                                                input.consume_key(egui::Modifiers::NONE, egui::Key::Enter)
                                            });
                                            let clicked_outside = ui.input(|input| {
                                                input.pointer.primary_clicked()
                                                    && input.pointer.latest_pos().is_some_and(|pos| {
                                                        !inner.response.rect.contains(pos)
                                                    })
                                            });
                                            if !just_opened
                                                && (esc || enter || clicked_outside || response.lost_focus())
                                            {
                                                ui.data_mut(|data| {
                                                    data.remove::<QueryCellReadOnlyEditState>(readonly_edit_key);
                                                });
                                            } else {
                                                ui.data_mut(|data| {
                                                    data.insert_temp(readonly_edit_key, state);
                                                });
                                            }
                                            return;
                                        }
                                        let (response, _, _) = render_table_body_interactive_cell(
                                            ui,
                                            &palette,
                                            fill,
                                            cell_value,
                                            false,
                                            false,
                                            column_selected,
                                            search_highlight,
                                            is_current_match,
                                            &search.committed_keyword,
                                            true,
                                            in_selection,
                                            false,
                                            false,
                                            "",
                                            false,
                                            None,
                                        );
                                        // 单击单元格：进入内联编辑态（只读，可选中复制）
                                        if response.clicked() && !cell_value.is_binary() {
                                            ui.data_mut(|data| {
                                                data.insert_temp(
                                                    readonly_edit_key,
                                                    QueryCellReadOnlyEditState {
                                                        column: column.clone(),
                                                        row_index: index,
                                                        result_serial,
                                                        input: cell_value
                                                            .as_text()
                                                            .map(|text| text.to_string())
                                                            .unwrap_or_default(),
                                                        focus_requested: true,
                                                    },
                                                );
                                            });
                                        }
                                        // 矩形选区交互
                                        let pointer_pressed = ui.input(|i| i.pointer.primary_pressed());
                                        let pointer_down = ui.input(|i| i.pointer.primary_down());
                                        let pointer_just_released = ui.input(|i| i.pointer.primary_released());
                                        let cell_contains_pointer = response.contains_pointer();

                                        if response.is_pointer_button_down_on()
                                            && pointer_pressed
                                            && !*cell_selection_drag_started
                                            && result_column_resize_drag.is_none()
                                            && (cell_selection_anchor.is_none()
                                                || cell_selection_anchor.is_some_and(|a| a != (index, col_idx)))
                                        {
                                            *cell_selection_anchor = Some((index, col_idx));
                                            *cell_selection_current = Some((index, col_idx));
                                            *cell_selection_drag_started = true;
                                            // 行/列选中不在按下时清除，拖拽跨越单元格时才清除（避免单击闪烁）
                                            let editor_id = egui::Id::from(format!("query-editor-{}", tab_id));
                                            ui.ctx().memory_mut(|mem| mem.surrender_focus(editor_id));
                                        }
                                        if *cell_selection_drag_started
                                            && pointer_down
                                            && cell_contains_pointer
                                            && cell_selection_anchor.is_some()
                                            && result_column_resize_drag.is_none()
                                        {
                                            // 拖拽跨越到不同单元格：清除行选中和列选中，进入矩形选区模式
                                            if *cell_selection_current != Some((index, col_idx)) {
                                                *cell_selection_current = Some((index, col_idx));
                                                *selected_row = None;
                                                selected_rows.clear();
                                                *selection_anchor = None;
                                                selected_columns.clear();
                                                *column_selection_anchor = None;
                                            }
                                        }
                                        if pointer_just_released && cell_selection_anchor.is_some() {
                                            *cell_selection_drag_started = false;
                                            // 仅当前单元格触发，避免同帧重复处理
                                            if *cell_selection_current == Some((index, col_idx)) {
                                                if let (Some((ar, ac)), Some((cr, cc))) = (*cell_selection_anchor, *cell_selection_current) {
                                                    if ar == cr && ac == cc {
                                                        if response.clicked() {
                                                            // 真正的单击（按下后几乎未移动）：选中整行，行为与行号列一致
                                                            let modifiers = ui.ctx().input(|input| input.modifiers);
                                                            if modifiers.shift {
                                                                extend_query_selection(selected_rows, selected_row, selection_anchor, index);
                                                            } else if modifiers.ctrl || modifiers.command {
                                                                toggle_query_selection(selected_rows, selected_row, selection_anchor, index);
                                                            } else {
                                                                set_single_query_selection(selected_rows, selected_row, selection_anchor, index);
                                                            }
                                                            selected_columns.clear();
                                                            *column_selection_anchor = None;
                                                            *cell_selection_anchor = None;
                                                            *cell_selection_current = None;
                                                            ui.ctx().request_repaint();
                                                        } else {
                                                            // 按下后明显移动但未离开锚点格（同格拖拽 / 拖出又收回）：
                                                            // 视为拖拽框选 → 保留 1×1 矩形选区，清除行/列选中
                                                            *selected_row = None;
                                                            selected_rows.clear();
                                                            *selection_anchor = None;
                                                            selected_columns.clear();
                                                            *column_selection_anchor = None;
                                                            ui.ctx().request_repaint();
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    });
                                }
                                row_ui.col(|ui| {
                                    table_filler_body_cell(ui, &palette, fill, row_selected);
                                });
                            });
                            let _body_elapsed_1 = _body_start_1.elapsed();
                            if _body_elapsed_1.as_millis() > 5 {
                            }
                        });
                    // 拖拽中更新 target_index + 边缘自动滚动
                    if let Some(drag) = column_drag.as_mut() {
                        if let Some(pointer) = ctx.input(|i| i.pointer.hover_pos()) {
                            let mut new_target = drag.source_index;
                            for (i, rect) in header_cell_rects.iter().enumerate() {
                                if pointer.x < rect.left() && i == 0 {
                                    new_target = 0;
                                    break;
                                }
                                let mid_x = rect.center().x;
                                if pointer.x >= rect.left() && pointer.x < mid_x {
                                    new_target = i;
                                    break;
                                }
                                if pointer.x >= mid_x && pointer.x <= rect.right() {
                                    new_target = (i + 1).min(header_cell_rects.len());
                                    break;
                                }
                                if i == header_cell_rects.len() - 1 && pointer.x > rect.right() {
                                    new_target = header_cell_rects.len();
                                }
                            }
                            drag.target_index = new_target;
                            // 插入线目标 X
                            drag.line_x_target = if new_target < header_cell_rects.len() {
                                header_cell_rects[new_target].left()
                            } else {
                                header_cell_rects.last().map(|r| r.right()).unwrap_or(0.0)
                            };
                            // 幽灵列目标偏移
                            if drag.source_index < header_cell_rects.len() {
                                let src_center = header_cell_rects[drag.source_index].center().x;
                                drag.ghost_x_target = pointer.x - src_center;
                            }
                            // 边缘自动滚动：指针接近左右边缘时产生滚动速度
                            let edge_width = 80.0;
                            let speed_max = 1600.0; // px/s
                            let left_edge = scroll_clip_rect.left() + edge_width;
                            let right_edge = (scroll_clip_rect.right() - edge_width).max(left_edge);
                            if pointer.x < left_edge {
                                let t = ((left_edge - pointer.x) / edge_width).clamp(0.0, 1.0);
                                drag.scroll_speed_x = -t * speed_max;
                            } else if pointer.x > right_edge {
                                let t = ((pointer.x - right_edge) / edge_width).clamp(0.0, 1.0);
                                drag.scroll_speed_x = t * speed_max;
                            } else {
                                drag.scroll_speed_x = 0.0;
                            }
                            ctx.request_repaint();
                        } else {
                            drag.scroll_speed_x = 0.0;
                        }
                    }
                    // 列拖拽释放、ESC 取消、绘制插入线
                    let esc_pressed = ui.ctx().input(|input| input.key_pressed(egui::Key::Escape));
                    if esc_pressed {
                        *column_drag = None;
                        if !selected_rows.is_empty() {
                            selected_rows.clear();
                            *selected_row = None;
                            *selection_anchor = None;
                        }
                    }
                    let column_drag_released = ui.input(|input| {
                        input.pointer.button_released(egui::PointerButton::Primary)
                    });
                    if column_drag_released {
                        if let Some(drag) = column_drag.take() {
                            if drag.source_index != drag.target_index {
                                let col_name = &display_columns[drag.source_index];
                                let mut new_display = display_columns.clone();
                                new_display.remove(drag.source_index);
                                let insert_at = if drag.target_index > drag.source_index {
                                    (drag.target_index - 1).min(new_display.len())
                                } else {
                                    drag.target_index.min(new_display.len())
                                };
                                new_display.insert(insert_at, col_name.clone());
                                *column_order = new_display
                                    .into_iter()
                                    .filter(|c| result.columns.contains(c))
                                    .collect();
                            }
                        }
                    }
                    // 绘制拖拽插入线 + 幽灵列 + 原位置挖空（带动效）
                    if let Some(drag) = column_drag.as_mut() {
                        let lerp: f32 = 0.45;
                        if drag.just_started {
                            drag.line_x = drag.line_x_target;
                            drag.ghost_x = drag.ghost_x_target;
                            drag.just_started = false;
                        } else {
                            drag.line_x += (drag.line_x_target - drag.line_x) * lerp;
                            drag.ghost_x += (drag.ghost_x_target - drag.ghost_x) * lerp;
                            ctx.request_repaint();
                        }

                        let hb = header_cell_rects.first().map(|r| r.bottom()).unwrap_or(0.0);
                        let ht = header_cell_rects.first().map(|r| r.top()).unwrap_or(0.0);

                        // 插入线
                        ui.painter().line_segment(
                            [egui::pos2(drag.line_x, ht), egui::pos2(drag.line_x, hb)],
                            egui::Stroke::new(2.0, palette.selection_bg),
                        );

                        if drag.source_index < header_cell_rects.len() {
                            let sr = header_cell_rects[drag.source_index];
                            let left = sr.left() + drag.ghost_x;
                            let w = sr.width();
                            let row_h = 28.0;
                            let bb = hb + row_h * (result.rows.len() as f32).max(1.0);

                            // 原位置挖空（表头+数据区）
                            let orig_b = egui::Rect::from_min_max(egui::pos2(sr.left(), hb), egui::pos2(sr.right(), bb));
                            let orig_h = egui::Rect::from_min_max(egui::pos2(sr.left(), ht), egui::pos2(sr.right(), hb));
                            ui.painter().rect_filled(orig_b, 0.0, palette.card_bg.gamma_multiply(0.85));
                            ui.painter().rect_filled(orig_h, 0.0, palette.card_bg.gamma_multiply(0.85));
                            let ss = egui::Stroke::new(1.0, palette.weak_text.gamma_multiply(0.5));
                            for r in &[orig_b, orig_h] {
                                let d = egui::vec2(10.0, 0.0);
                                ui.painter().line_segment([r.left_top(), r.left_top() + d], ss);
                                ui.painter().line_segment([r.right_top() - d, r.right_top()], ss);
                                ui.painter().line_segment([r.left_bottom(), r.left_bottom() + d], ss);
                                ui.painter().line_segment([r.right_bottom() - d, r.right_bottom()], ss);
                            }

                            // 幽灵列（表头+数据区）+ 数据文本（带裁剪）
                            let clip = egui::Rect::from_min_max(
                                egui::pos2(left, ht),
                                egui::pos2(left + w, ui.clip_rect().bottom()),
                            );
                            ui.painter().rect_filled(clip, 0.0, palette.selection_bg.gamma_multiply(0.12));
                            // 幽灵列表头名称（放在表头行顶部）
                            let header_text_color = palette.selection_text;
                            let text_w = (w - 16.0).max(0.0);
                            paint_text_truncated(
                                ui,
                                egui::pos2(left + 8.0, ht + 8.0),
                                &display_columns[drag.source_index],
                                egui::FontId::proportional(12.5),
                                header_text_color,
                                text_w,
                            );
                            // 数据文本
                            let fid = egui::FontId::monospace(12.0);
                            let tc = palette.text;
                            let cn = &display_columns[drag.source_index];
                            let data_w = (w - 8.0).max(0.0);
                            for (i, row) in result.rows.iter().enumerate() {
                                let y = hb + row_h * (i as f32) + 8.0;
                                if y > bb { break; }
                                if let Some(cell) = row.get(cn) {
                                    paint_text_truncated(
                                        ui,
                                        egui::pos2(left + 4.0, y),
                                        &query_cell_display_text(cell, false, None).text,
                                        fid.clone(),
                                        tc,
                                        data_w,
                                    );
                                }
                            }
                        }
                    }
                    if let Some(sort_request) = selected_sort {
                        sort_click_result = Some(sort_request);
                    }
                });
            // 边缘自动滚动：show() 结束后直接修改 ScrollArea 的内存 state
            // scroll_with_delta 不可用——会被 TableBuilder 内部 ScrollArea::new([false,false]) 吞掉
            {
                let scroll_speed = column_drag.as_ref().map_or(0.0, |d| d.scroll_speed_x);
                if scroll_speed != 0.0 {
                    let dt = ui.input(|i| i.unstable_dt).min(1.0 / 30.0);
                    ui.ctx().request_repaint();
                    sa_result.state.offset[0] += scroll_speed * dt;
                    sa_result.state.store(ui.ctx(), sa_result.id);
                }
            }
            // 列宽调整后写回
            *result_column_widths = Some(column_widths);
            // 指针释放时清除列宽调整状态
            if result_column_resize_drag.is_some() && !ctx.input(|i| i.pointer.primary_down()) {
                *result_column_resize_drag = None;
            }
            if row_num_resize_drag.is_some() && !ctx.input(|i| i.pointer.primary_down()) {
                *row_num_resize_drag = None;
            }
            sort_click_result
        });
    let action = if let Some(row_act) = pending_row_action.into_inner() {
        row_act
    } else if let Some((copy_act, col_name, col_type)) = pending_header_copy.into_inner() {
        // 延迟计算：只在用户复制列时才遍历
        let non_null_values: Vec<String> = result.rows.iter()
            .filter_map(|r| r.get(&col_name))
            .filter(|v| !v.is_null())
            .map(|v| v.as_text().unwrap_or_default().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        match copy_act {
            TableHeaderCopyAction::CopyData => TabUiAction::CopyColumnData(non_null_values),
            TableHeaderCopyAction::CopyAsInCondition => TabUiAction::CopyColumnAsInCondition(non_null_values, col_type),
        }
    } else {
        TabUiAction::None
    };
    if let Some((column, choice)) = sort_click_result {
        match choice {
            TableHeaderSortChoice::Clear => {
                clear_table_sort_state(sort_state);
                return ResultTableActionResult { sort_click: None, action };
            }
            TableHeaderSortChoice::Ascending | TableHeaderSortChoice::Descending => {
                if sql_driven_sort {
                    return ResultTableActionResult {
                        sort_click: Some((column, matches!(choice, TableHeaderSortChoice::Descending))),
                        action,
                    };
                }
                apply_table_sort_choice(
                    result,
                    sort_state,
                    &column,
                    matches!(choice, TableHeaderSortChoice::Descending),
                    false,
                );
            }
        }
    }
    ResultTableActionResult { sort_click: None, action }
}

/// 渲染可编辑的查询结果表格（简单单表 SELECT 时使用）
pub(super) fn render_editable_result_table(
    ui: &mut egui::Ui,
    tab_id: &str,
    result: &mut QueryResult,
    edit: &mut QueryEditContext,
    sort_state: &mut TableSortState,
    selected_columns: &mut BTreeSet<usize>,
    column_selection_anchor: &mut Option<usize>,
    selected_rows: &mut BTreeSet<usize>,
    selected_row: &mut Option<usize>,
    selection_anchor: &mut Option<usize>,
    search: &mut TableSearchState,
    column_order: &mut Vec<String>,
    column_drag: &mut Option<TableColumnDragState>,
    cell_selection_anchor: &mut Option<(usize, usize)>,
    cell_selection_current: &mut Option<(usize, usize)>,
    cell_selection_typing: &mut bool,
    cell_selection_input: &mut String,
    cell_selection_focus_requested: &mut bool,
    cell_selection_is_null: &mut bool,
    cell_selection_auto_scroll_y: &mut f32,
    cell_selection_drag_started: &mut bool,
    result_column_widths: &mut Option<Vec<f32>>,
    result_column_resize_drag: &mut Option<(usize, f32)>,
    row_number_width: &mut f32,
    row_num_resize_drag: &mut Option<f32>,
) -> ResultTableActionResult {
    let palette = mac_ui_palette_from_ui(ui);
    if result.columns.is_empty() {
        return ResultTableActionResult { sort_click: None, action: TabUiAction::None };
    }
    // MongoDB 用 _id 定位文档，不依赖表定义里的主键。
    let has_primary_key = edit.database_kind == DatabaseKind::MongoDb
        || definition_has_primary_key(edit.definition.as_ref());

    // 搜索匹配重算
    if search.open && search.needs_recompute {
        search.needs_recompute = false;
        search.matches = compute_search_matches(&search.committed_keyword, &result.columns, &result.rows, search.use_regex);
        search.match_set = search.matches.iter().copied().collect();
        if !search.matches.is_empty() {
            search.scroll_to_row = Some(search.matches[0].0);
        }
    }
    let current_match_pos = search.matches.get(search.current_index).copied();

    let viewport_width = ui.available_width().max(0.0);
    let viewport_height = ui.available_height().max(220.0);

    // 列顺序
    let display_columns: Vec<String> = if column_order.is_empty() {
        result.columns.clone()
    } else {
        let all_set: BTreeSet<&String> = result.columns.iter().collect();
        let mut ordered: Vec<String> = column_order
            .iter()
            .filter(|c| all_set.contains(c))
            .cloned()
            .collect();
        for col in &result.columns {
            if !column_order.contains(col) {
                ordered.push(col.clone());
            }
        }
        ordered
    };

    // 列类型映射（用于按类型决定对齐方式）
    let col_type_map: std::collections::HashMap<String, String> = edit.definition.as_ref()
        .map(|def| def.columns.iter().map(|c| (c.name.clone(), c.data_type.clone())).collect())
        .unwrap_or_default();

    let action: Cell<Option<TabUiAction>> = Cell::new(None);
    let selected_sort: Cell<Option<(String, bool)>> = Cell::new(None);
    let pending_header_copy: Cell<Option<(TableHeaderCopyAction, String, Option<String>)>> = Cell::new(None);

    egui::Frame::new()
        .fill(palette.card_bg)
        .stroke(Stroke::NONE)
        .show(ui, |ui| {
            ui.set_width(viewport_width);
            ui.set_min_height(viewport_height);
            if search.open {
                let match_count = search.matches.len();
                render_table_search_bar(ui, &palette, search, match_count);
                ui.add_space(2.0);
            }
            let scroll_target_row = search.scroll_to_row.take();
            let ctx = ui.ctx().clone();
            let modifiers = ctx.input(|input| input.modifiers);
            let ctrl_held = modifiers.ctrl || modifiers.command;
            let mut column_widths = if let Some(w) = result_column_widths {
                if w.len() == display_columns.len() { w.clone() } else { estimate_query_column_widths(&display_columns, &result.rows) }
            } else {
                estimate_query_column_widths(&display_columns, &result.rows)
            };
            // 行号列宽度自适应
            let auto_rn_width = estimate_row_number_width(result.rows.len()).max(42.0);
            if (*row_number_width - 42.0).abs() < 0.1 || (*row_number_width - auto_rn_width).abs() < 0.1 {
                *row_number_width = auto_rn_width;
            }
            let mut header_cell_rects: Vec<egui::Rect> = Vec::with_capacity(display_columns.len());
            let sort_click_result = None;
            let frame_dt = ui.input(|i| i.unstable_dt).min(1.0 / 30.0);
            // 预计算水平自动滚动速度（在 closure 外计算，在 closure 内应用到滚动状态，使 clamp 同帧生效）
            let column_drag_scroll_x = column_drag.as_ref().map_or(0.0, |d| d.scroll_speed_x);
            let edge_width = 60.0_f32;
            let speed_max = 1200.0_f32;
            let clip_rect_for_scroll = ui.clip_rect();
            let auto_scroll_x = if *cell_selection_drag_started && cell_selection_anchor.is_some()
                && ui.input(|i| i.pointer.any_down())
                && !*cell_selection_typing
                && result_column_resize_drag.is_none()
            {
                if let Some(pos) = ui.input(|i| i.pointer.latest_pos()) {
                    let right_edge = (clip_rect_for_scroll.right() - edge_width).max(clip_rect_for_scroll.left());
                    let left_edge = (clip_rect_for_scroll.left() + edge_width).min(clip_rect_for_scroll.right());
                    if pos.x > right_edge {
                        ((pos.x - right_edge) / edge_width).clamp(0.0, 1.0) * speed_max
                    } else if pos.x < left_edge {
                        -((left_edge - pos.x) / edge_width).clamp(0.0, 1.0) * speed_max
                    } else { 0.0 }
                } else { 0.0 }
            } else { 0.0 };
            let mut sa_result = egui::ScrollArea::horizontal()
                .id_salt(format!(
                    "editable-result-{}-{}",
                    result.columns.len(),
                    result.rows.len()
                ))
                .auto_shrink([false, false])
                .scroll_source(egui::scroll_area::ScrollSource { drag: false, ..Default::default() })
                .show(ui, |ui| {
                    let scroll_clip_rect = ui.clip_rect();
                    ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
                    let _table_render_start = std::time::Instant::now();
                    let _table_state_id = ui.id().with(format!("editable-result-table-{}", tab_id));
                    let mut table = TableBuilder::new(ui)
                        .vscroll(true)
                        .striped(true)
                        .drag_to_scroll(false)
                        .resizable(false)
                        .id_salt(format!("editable-result-table-{}", tab_id))
                        .cell_layout(egui::Layout::left_to_right(egui::Align::Center));
                    if let Some(row_idx) = scroll_target_row {
                        table = table.scroll_to_row(row_idx, Some(egui::Align::Center));
                    }
                    // 行号列
                    table = table.column(
                        egui_extras::Column::initial(*row_number_width).at_least(42.0).clip(true),
                    );
                    for width in column_widths.iter() {
                        table = table.column(
                            egui_extras::Column::initial(*width).at_least(72.0).clip(true),
                        );
                    }
                    table = table.column(
                        egui_extras::Column::remainder().at_least(0.0).clip(true),
                    );
                    let table = table
                        .header(30.0, |mut header| {
                            header.col(|ui| {
                                let (_, clicked, _, _) = table_header_cell(ui, &palette, "#", false, None, false, false, None, false, false);
                                if clicked {
                                    select_all_query_rows(selected_rows, selected_row, selection_anchor, result.rows.len());
                                    // 全选/取消全选行时清除列选中和矩形选区
                                    selected_columns.clear();
                                    *column_selection_anchor = None;
                                    clear_query_cell_selection(
                                        cell_selection_anchor, cell_selection_current,
                                        cell_selection_typing, cell_selection_input, cell_selection_is_null,
                                        cell_selection_drag_started,
                                    );
                                    ui.ctx().request_repaint();
                                }
                                // Cmd+A → 全选行（无矩形选区时）
                                if should_table_handle_select_all(ui.ctx()) && ui.input(|i| i.modifiers.command && i.key_pressed(egui::Key::A)) {
                                    if cell_selection_anchor.is_none() {
                                        select_all_query_rows(selected_rows, selected_row, selection_anchor, result.rows.len());
                                        selected_columns.clear();
                                        *column_selection_anchor = None;
                                    }
                                }
                                let cell_rect = ui.max_rect();
                                let resize_handle_x = cell_rect.right() - 3.0;
                                let resize_handle_rect = egui::Rect::from_min_max(
                                    egui::pos2(resize_handle_x, cell_rect.top()),
                                    cell_rect.right_bottom(),
                                );
                                let pointer_pos = ui.input(|i| i.pointer.latest_pos());
                                let on_resize_handle = pointer_pos.map_or(false, |p| resize_handle_rect.contains(p));
                                let pointer_down = ui.input(|i| i.pointer.primary_down());
                                let just_pressed = ui.input(|i| i.pointer.primary_pressed());
                                let is_resizing_row_num = row_num_resize_drag.is_some();
                                if on_resize_handle || is_resizing_row_num {
                                    ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeColumn);
                                }
                                if on_resize_handle && just_pressed {
                                    *row_num_resize_drag = Some(pointer_pos.unwrap().x);
                                }
                                if let Some(start_x) = *row_num_resize_drag {
                                    if pointer_down {
                                        if let Some(pos) = pointer_pos {
                                            let delta = pos.x - start_x;
                                            *row_number_width = (*row_number_width + delta).max(42.0);
                                            *row_num_resize_drag = Some(pos.x);
                                            ctx.request_repaint();
                                        }
                                    }
                                }
                            });
                            for (col_idx, column) in display_columns.iter().enumerate() {
                                header.col(|ui| {
                                    let cell_rect = ui.max_rect();
                                    let is_dragged = column_drag.as_ref().map_or(false, |d| d.source_index == col_idx);
                                    let col_data_type = edit.definition.as_ref()
                                        .and_then(|d| d.columns.iter().find(|c| c.name == *column))
                                        .map(|c| c.data_type.clone());
                                    let has_column_values = !result.rows.is_empty();
                                    let (sort_choice, clicked, cell_dragged, copy_action) = table_header_cell(
                                        ui,
                                        &palette,
                                        column,
                                        true,
                                        sort_indicator(sort_state, column),
                                        false,
                                        is_dragged,
                                        col_data_type.as_deref(),
                                        has_column_values,
                                        false,
                                    );
                                    if let Some(choice) = sort_choice {
                                        selected_sort.set(Some((column.clone(), matches!(choice, TableHeaderSortChoice::Descending))));
                                    }
                                    if let Some(act) = copy_action {
                                        pending_header_copy.set(Some((act, column.clone(), col_data_type)));
                                    }
                                    if clicked {
                                        if modifiers.shift {
                                            extend_column_selection(selected_columns, column_selection_anchor, col_idx);
                                        } else if ctrl_held {
                                            toggle_column_selection(selected_columns, column_selection_anchor, col_idx);
                                        } else {
                                            set_single_column_selection(selected_columns, column_selection_anchor, col_idx);
                                        }
                                        // 选列时清除行选中和矩形选区
                                        *selected_row = None;
                                        selected_rows.clear();
                                        *selection_anchor = None;
                                        *cell_selection_anchor = None;
                                        *cell_selection_current = None;
                                        *cell_selection_typing = false;
                                        cell_selection_input.clear();
                                        *cell_selection_is_null = false;
                                        edit.editing_cell = None;
                                        ui.ctx().request_repaint();
                                    }
                                    // 列宽调整手柄（表头右侧拖拽）
                                    let resize_handle_x = cell_rect.right() - 3.0;
                                    let resize_handle_rect = egui::Rect::from_min_max(
                                        egui::pos2(resize_handle_x, cell_rect.top()),
                                        cell_rect.right_bottom(),
                                    );
                                    let pointer_pos = ui.input(|i| i.pointer.latest_pos());
                                    let on_resize_handle = pointer_pos.map_or(false, |p| resize_handle_rect.contains(p));
                                    let pointer_down = ui.input(|i| i.pointer.primary_down());
                                    let just_pressed = ui.input(|i| i.pointer.primary_pressed());
                                    let is_resizing_this = result_column_resize_drag
                                        .as_ref()
                                        .map_or(false, |(rc, _)| *rc == col_idx);
                                    if on_resize_handle || is_resizing_this {
                                        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeColumn);
                                    }
                                    if on_resize_handle && just_pressed {
                                        *result_column_resize_drag = Some((col_idx, pointer_pos.unwrap().x));
                                    }
                                    if let Some((resize_col, start_x)) = *result_column_resize_drag {
                                        if resize_col == col_idx && pointer_down {
                                            if let Some(pos) = pointer_pos {
                                                let delta = pos.x - start_x;
                                                if col_idx < column_widths.len() {
                                                    column_widths[col_idx] = (column_widths[col_idx] + delta).max(40.0);
                                                    *result_column_resize_drag = Some((col_idx, pos.x));
                                                    ctx.request_repaint();
                                                }
                                            }
                                        }
                                    }
                                    // 拖拽开始（列宽调整时不触发）
                                    if cell_dragged && column_drag.is_none() && result_column_resize_drag.is_none() {
                                        *column_drag = Some(TableColumnDragState::new(col_idx, col_idx, cell_rect.left()));
                                    }
                                    header_cell_rects.push(cell_rect);
                                });
                            }
                            header.col(|ui| {
                                table_filler_header_cell(ui, &palette);
                            });
                        });
                        let mut body_output_e = table
                        .body(|body| {
                            let _body_start = std::time::Instant::now();
                            let mut _row_count = 0usize;
                            body.rows(28.0, result.rows.len(), |mut row_ui| {
                                _row_count += 1;
                                let row_index = row_ui.index();
                                let row_selected = query_row_is_selected(selected_rows, selected_row, row_index);
                                let fill = table_row_fill(&palette, row_index, row_selected, false);
                                // 行号
                                row_ui.col(|ui| {
                                    let row_num_value = QueryCellValue::Text(format!("{}", row_index + 1));
                                    let (response, _, _) = render_table_body_interactive_cell(
                                        ui,
                                        &palette,
                                        fill,
                                        &row_num_value,
                                        false,
                                        row_selected,
                                        false,
                                        false,
                                        false,
                                        "",
                                        false, false, false, false, "", false,
                                        None,
                                    );
                                    let modifiers = ui.ctx().input(|input| input.modifiers);
                                    if response.clicked() {
                                        if modifiers.shift {
                                            extend_query_selection(selected_rows, selected_row, selection_anchor, row_index);
                                        } else if modifiers.ctrl || modifiers.command {
                                            toggle_query_selection(selected_rows, selected_row, selection_anchor, row_index);
                                        } else if query_row_is_selected(selected_rows, selected_row, row_index) {
                                            toggle_query_selection(selected_rows, selected_row, selection_anchor, row_index);
                                        } else {
                                            set_single_query_selection(selected_rows, selected_row, selection_anchor, row_index);
                                        }
                                        // 选行时清除列选中和矩形选区
                                        selected_columns.clear();
                                        *column_selection_anchor = None;
                                        *cell_selection_anchor = None;
                                        *cell_selection_current = None;
                                        *cell_selection_typing = false;
                                        cell_selection_input.clear();
                                        *cell_selection_is_null = false;
                                        edit.editing_cell = None;
                                        ui.ctx().request_repaint();
                                    }
                                    response.context_menu(|ui| {
                                        ctx_menu_style(ui);
                                        let selected_indices = query_selected_row_indices(selected_rows, selected_row, row_index);
                                        let copy_label = if selected_indices.len() > 1 {
                                            tr!("复制选中 {} 条数据", selected_indices.len())
                                        } else {
                                            tr!("复制数据").into()
                                        };
                                        ctx_menu_button(ui, copy_label, |ui| {
                                            if ui.button(tr!("带表头复制")).clicked() {
                                                action.set(Some(TabUiAction::CopyQueryRowsAsTsv(selected_indices.clone(), display_columns.clone(), true)));
                                                ui.close();
                                            }
                                            if ui.button(tr!("不带表头复制")).clicked() {
                                                action.set(Some(TabUiAction::CopyQueryRowsAsTsv(selected_indices.clone(), display_columns.clone(), false)));
                                                ui.close();
                                            }
                                        });
                                        if ui.button(tr!("复制为 JSON")).clicked() {
                                            action.set(Some(TabUiAction::CopyQueryRowsAsJson(selected_indices, display_columns.clone())));
                                            ui.close();
                                        }
                                    });
                                });
                                // 数据单元格
                                for (col_idx, column) in display_columns.iter().enumerate() {
                                    row_ui.col(|ui| {
                                        // 从原始结果获取值，如有待保存变更则覆盖
                                        let mut cell_value = result
                                            .rows
                                            .get(row_index)
                                            .and_then(|row| row.get(column))
                                            .cloned()
                                            .unwrap_or_default();
                                        // 只在有待处理变更时才查找，避免每帧克隆 String
                                        if !edit.pending_cell_changes.is_empty() {
                                            if let Some(change) = edit.pending_cell_changes.get(&(row_index, column.clone())) {
                                                cell_value = if change.new_is_null {
                                                    QueryCellValue::Null
                                                } else {
                                                    QueryCellValue::Text(change.new_value.clone())
                                                };
                                            }
                                        }
                                        let is_editing = matches!(
                                            edit.editing_cell.as_ref(),
                                            Some(e)
                                                if e.target == TableEditTarget::ExistingRow(row_index)
                                                    && e.column == *column
                                        );
                                        let column_selected = selected_columns.contains(&col_idx);
                                        let search_highlight = search.open && search.match_set.contains(&(row_index, col_idx));
                                        let is_current_match = current_match_pos == Some((row_index, col_idx));
                                        let in_selection = query_cell_in_selection(*cell_selection_anchor, *cell_selection_current, row_index, col_idx);
                                        let is_endpoint = matches!(cell_selection_current, Some((r, c)) if *r == row_index && *c == col_idx);

                                        // 终点单元格输入框（矩形选区正在输入时）
                                        if is_endpoint && *cell_selection_typing {
                                            let editor_fill = table_active_cell_fill(&palette, fill, false, false);
                                            ui.painter().rect_filled(
                                                table_cell_fill_rect(ui.max_rect(), false),
                                                0.0,
                                                editor_fill,
                                            );
                                            let mut inner = egui::Frame::new()
                                                .fill(Color32::TRANSPARENT)
                                                .stroke(Stroke::new(1.0, palette.selection_stroke))
                                                .inner_margin(egui::Margin::ZERO)
                                                .show(ui, |ui| {
                                                    ui.set_min_height(28.0);
                                                    TextEdit::singleline(cell_selection_input)
                                                        .frame(false)
                                                        .margin(egui::Margin::symmetric(4, 1))
                                                        .desired_width(ui.available_width().max(24.0))
                                                        .show(ui)
                                                });
                                            if *cell_selection_focus_requested {
                                                inner.inner.response.request_focus();
                                                let cursor = egui::text::CCursor::new(cell_selection_input.chars().count());
                                                inner.inner.state.cursor.set_char_range(Some(egui::text::CCursorRange::one(cursor)));
                                                inner.inner.state.store(ui.ctx(), inner.inner.response.id);
                                                *cell_selection_focus_requested = false;
                                            }
                                            sync_query_cell_selection_to_pending(
                                                *cell_selection_anchor, *cell_selection_current,
                                                cell_selection_input, *cell_selection_is_null,
                                                result, &display_columns, &mut edit.pending_cell_changes,
                                            );
                                            let (v_grid, h_grid) = table_grid_colors(&palette, editor_fill, false);
                                            paint_table_grid_lines(ui, inner.response.rect, v_grid, h_grid);

                                            if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                                                revert_query_cell_selection_pending(
                                                    *cell_selection_anchor, *cell_selection_current,
                                                    &display_columns, &mut edit.pending_cell_changes,
                                                );
                                                clear_query_cell_selection(
                                                    cell_selection_anchor, cell_selection_current,
                                                    cell_selection_typing, cell_selection_input, cell_selection_is_null,
                                                    cell_selection_drag_started,
                                                );
                                            } else {
                                                let enter_pressed = ui.ctx().input(|input| input.key_pressed(egui::Key::Enter));
                                                let lost = inner.inner.response.lost_focus();
                                                if enter_pressed || lost {
                                                    commit_query_cell_selection(
                                                        cell_selection_anchor, cell_selection_current,
                                                        cell_selection_typing, cell_selection_input, cell_selection_is_null,
                                                        cell_selection_drag_started,
                                                        result, &display_columns, &mut edit.pending_cell_changes,
                                                    );
                                                    edit.committed_edit_this_frame = true;
                                                }
                                                if ui.input(|i| i.key_pressed(egui::Key::S) && (i.modifiers.ctrl || i.modifiers.command)) {
                                                    commit_query_cell_selection(
                                                        cell_selection_anchor, cell_selection_current,
                                                        cell_selection_typing, cell_selection_input, cell_selection_is_null,
                                                        cell_selection_drag_started,
                                                        result, &display_columns, &mut edit.pending_cell_changes,
                                                    );
                                                    edit.committed_edit_this_frame = true;
                                                }
                                            }
                                            return;
                                        }

                                        let (response, _, _cell_rect) = if is_editing {
                                            let editor = edit.editing_cell.as_mut().expect("edit state");
                                            let r = render_table_editor_cell(
                                                ui,
                                                &palette,
                                                fill,
                                                editor,
                                                false,
                                                false,
                                            );
                                            (r, false, ui.max_rect())
                                        } else {
                                            render_table_body_interactive_cell(
                                                ui,
                                                &palette,
                                                fill,
                                                &cell_value,
                                                false,
                                                false,
                                                column_selected,
                                                search_highlight,
                                                is_current_match,
                                                &search.committed_keyword,
                                                true,
                                                in_selection,
                                                is_endpoint,
                                                *cell_selection_typing,
                                                cell_selection_input,
                                                *cell_selection_is_null,
                                                col_type_map.get(column).map(|s| s.as_str()),
                                            )
                                        };
                                        // ── 矩形选区交互 ──
                                        {
                                            let _pointer_pressed = ui.input(|i| i.pointer.primary_pressed());
                                            let pointer_down = ui.input(|i| i.pointer.primary_down());
                                            let pointer_just_released = ui.input(|i| i.pointer.primary_released());
                                            let cell_contains_pointer = response.contains_pointer();

                                            // 拖拽开始：指针按下且在当前单元格内，无已有选区或点击了不同单元格
                                            if response.is_pointer_button_down_on()
                                                && ui.input(|i| i.pointer.primary_pressed())
                                                && !is_editing
                                                && !*cell_selection_typing
                                                && !*cell_selection_drag_started
                                                && result_column_resize_drag.is_none()
                                                && (cell_selection_anchor.is_none()
                                                    || cell_selection_anchor.is_some_and(|a| a != (row_index, col_idx)))
                                            {
                                                *cell_selection_anchor = Some((row_index, col_idx));
                                                *cell_selection_current = Some((row_index, col_idx));
                                                *cell_selection_typing = false;
                                                cell_selection_input.clear();
                                                *cell_selection_is_null = false;
                                                *cell_selection_drag_started = true;
                                                edit.editing_cell = None;
                                                // 行/列选中不在按下时清除，拖拽跨越单元格时才清除（避免单击选中整行时闪烁）
                                                // 让 SQL 编辑器失去焦点
                                                let editor_id = egui::Id::from(format!("query-editor-{}", tab_id));
                                                ui.ctx().memory_mut(|mem| mem.surrender_focus(editor_id));
                                            }
                                            if *cell_selection_drag_started
                                                && pointer_down
                                                && cell_contains_pointer
                                                && cell_selection_anchor.is_some()
                                                && !*cell_selection_typing
                                                && result_column_resize_drag.is_none()
                                            {
                                                // 拖拽跨越到不同单元格：清除行选中和列选中，进入矩形选区模式
                                                if *cell_selection_current != Some((row_index, col_idx)) {
                                                    *cell_selection_current = Some((row_index, col_idx));
                                                    *selected_row = None;
                                                    selected_rows.clear();
                                                    *selection_anchor = None;
                                                    selected_columns.clear();
                                                    *column_selection_anchor = None;
                                                }
                                            }
                                            if pointer_just_released && cell_selection_anchor.is_some() && !*cell_selection_typing {
                                                *cell_selection_drag_started = false;
                                                if let (Some((ar, ac)), Some((cr, cc))) = (*cell_selection_anchor, *cell_selection_current) {
                                                    if ar == cr && ac == cc {
                                                        if response.clicked() {
                                                            // 真正的单击（按下后几乎未移动）：清除选区，由 click 逻辑处理选行/编辑
                                                            clear_query_cell_selection(
                                                                cell_selection_anchor, cell_selection_current,
                                                                cell_selection_typing, cell_selection_input, cell_selection_is_null,
                                                                cell_selection_drag_started,
                                                            );
                                                        } else {
                                                            // 按下后明显移动但未离开锚点格（同格拖拽 / 拖出又收回）：
                                                            // 视为拖拽框选 → 保留 1×1 矩形选区，清除行/列选中
                                                            *selected_row = None;
                                                            selected_rows.clear();
                                                            *selection_anchor = None;
                                                            selected_columns.clear();
                                                            *column_selection_anchor = None;
                                                            ui.ctx().request_repaint();
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                        // ── 矩形选区键盘输入 ──
                                        if cell_selection_anchor.is_some() {
                                            if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                                                clear_query_cell_selection(
                                                    cell_selection_anchor, cell_selection_current,
                                                    cell_selection_typing, cell_selection_input, cell_selection_is_null,
                                                    cell_selection_drag_started,
                                                );
                                            }
                                            if should_table_handle_select_all(ui.ctx()) && ui.input(|i| i.modifiers.command && i.key_pressed(egui::Key::A)) {
                                                let max_row = result.rows.len().saturating_sub(1);
                                                let max_col = display_columns.len().saturating_sub(1);
                                                *cell_selection_anchor = Some((0, 0));
                                                *cell_selection_current = Some((max_row, max_col));
                                            }
                                        }
                                        if cell_selection_anchor.is_some() && !*cell_selection_typing {
                                            let cmd_v = ui.input(|i| {
                                                let has_paste_event = i.events.iter().any(|e| matches!(e, egui::Event::Paste(_)));
                                                let cmd_v_pressed = i.modifiers.command && i.key_pressed(egui::Key::V);
                                                has_paste_event || cmd_v_pressed
                                            });
                                            if cmd_v {
                                                let clipboard_text = arboard::Clipboard::new()
                                                    .ok()
                                                    .and_then(|mut cb| cb.get_text().ok())
                                                    .unwrap_or_default();
                                                *cell_selection_input = clipboard_text;
                                                *cell_selection_is_null = false;
                                                commit_query_cell_selection(
                                                    cell_selection_anchor, cell_selection_current,
                                                    cell_selection_typing, cell_selection_input, cell_selection_is_null,
                                                    cell_selection_drag_started,
                                                    result, &display_columns, &mut edit.pending_cell_changes,
                                                );
                                            }
                                            let text_input: Option<String> = ui.input(|i| {
                                                for event in &i.events {
                                                    if let egui::Event::Text(text) = event {
                                                        return Some(text.clone());
                                                    }
                                                }
                                                None
                                            });
                                            if let Some(text) = text_input {
                                                *cell_selection_typing = true;
                                                *cell_selection_input = text;
                                                *cell_selection_is_null = false;
                                                *cell_selection_focus_requested = true;
                                                sync_query_cell_selection_to_pending(
                                                    *cell_selection_anchor, *cell_selection_current,
                                                    cell_selection_input, *cell_selection_is_null,
                                                    result, &display_columns, &mut edit.pending_cell_changes,
                                                );
                                                ui.ctx().request_repaint();
                                            }
                                            let backspace = ui.input(|i| {
                                                i.key_pressed(egui::Key::Backspace) || i.key_pressed(egui::Key::Delete)
                                            });
                                            if backspace {
                                                *cell_selection_typing = true;
                                                cell_selection_input.clear();
                                                *cell_selection_is_null = true;
                                                sync_query_cell_selection_to_pending(
                                                    *cell_selection_anchor, *cell_selection_current,
                                                    cell_selection_input, *cell_selection_is_null,
                                                    result, &display_columns, &mut edit.pending_cell_changes,
                                                );
                                            }
                                            if ui.input(|i| i.modifiers.command && i.key_pressed(egui::Key::Delete)) {
                                                *cell_selection_typing = true;
                                                cell_selection_input.clear();
                                                *cell_selection_is_null = false;
                                                sync_query_cell_selection_to_pending(
                                                    *cell_selection_anchor, *cell_selection_current,
                                                    cell_selection_input, *cell_selection_is_null,
                                                    result, &display_columns, &mut edit.pending_cell_changes,
                                                );
                                            }
                                        }
                                        // 点击进入编辑（有选区时先清除选区）
                                        if !is_editing && response.clicked() {
                                            let had_cell_selection = cell_selection_anchor.is_some();
                                            if had_cell_selection {
                                                clear_query_cell_selection(
                                                    cell_selection_anchor, cell_selection_current,
                                                    cell_selection_typing, cell_selection_input, cell_selection_is_null,
                                                    cell_selection_drag_started,
                                                );
                                            }
                                            // 单击单元格：选中整行（行为与行号列一致）
                                            let modifiers = ui.ctx().input(|input| input.modifiers);
                                            let toggle_select = modifiers.ctrl || modifiers.command;
                                            let range_select = modifiers.shift;
                                            selected_columns.clear();
                                            *column_selection_anchor = None;
                                            if range_select {
                                                extend_query_selection(selected_rows, selected_row, selection_anchor, row_index);
                                            } else if toggle_select {
                                                toggle_query_selection(selected_rows, selected_row, selection_anchor, row_index);
                                            } else {
                                                set_single_query_selection(selected_rows, selected_row, selection_anchor, row_index);
                                                if !has_primary_key && !had_cell_selection {
                                                    action.set(Some(TabUiAction::ShowStatusError(
                                                        tr!("该表没有主键，无法安全定位行，已禁止保存").into(),
                                                    )));
                                                }
                                                if !had_cell_selection && !cell_value.is_binary() {
                                                    // 普通单击且无矩形选区残留：选中整行并进入编辑模式
                                                    commit_query_edit_to_pending(edit);
                                                    edit.editing_cell = Some(TableCellEditState {
                                                        target: TableEditTarget::ExistingRow(row_index),
                                                        column: column.clone(),
                                                        value: cell_value.as_text().unwrap_or_default().to_string(),
                                                        is_null: cell_value.is_null(),
                                                        original_value: cell_value.as_text().unwrap_or_default().to_string(),
                                                        original_is_null: cell_value.is_null(),
                                                        focus_requested: true,
                                                    });
                                                }
                                            }
                                            ui.ctx().request_repaint();
                                        }
                                        // Enter/失焦/ESC提交或取消编辑
                                        if is_editing {
                                            let multiline_esc = ui.data_mut(|d| d.remove_temp::<bool>(egui::Id::new("multiline_esc_cancel")).unwrap_or(false));
                                            if multiline_esc {
                                                if let Some(cell) = edit.editing_cell.take() {
                                                    if let TableEditTarget::ExistingRow(row_index) = cell.target {
                                                        edit.pending_cell_changes.remove(&(row_index, cell.column));
                                                    }
                                                }
                                            }
                                            let multiline_confirm = ui.data_mut(|d| {
                                                let v = d.get_persisted::<bool>(egui::Id::new("multiline_confirm")).unwrap_or(false);
                                                if v { d.insert_persisted(egui::Id::new("multiline_confirm"), false); }
                                                v
                                            });
                                            let multiline_cell = edit.editing_cell.as_ref().map_or(false, |e| e.value.contains('\n'));
                                            let enter_pressed = !multiline_cell && ui.ctx().input(|input| input.key_pressed(egui::Key::Enter));
                                            let old_value = cell_value.as_text().unwrap_or_default().to_string();
                                            let old_is_null = cell_value.is_null();
                                            if enter_pressed || multiline_confirm || response.lost_focus() {
                                                let target = TableEditTarget::ExistingRow(row_index);
                                                let still_mine = edit.editing_cell.as_ref()
                                                    .map_or(false, |e| e.target == target && e.column == *column);
                                                if still_mine || enter_pressed || multiline_confirm {
                                                    if let Some(cell) = edit.editing_cell.take() {
                                                        edit.committed_edit_this_frame = true;
                                                        if enter_pressed || (!multiline_confirm && response.lost_focus()) {
                                                            edit.deferred_save_action = true;
                                                        }
                                                        if cell.is_null != old_is_null || cell.value != old_value {
                                                            edit.pending_cell_changes.insert(
                                                                (row_index, cell.column.clone()),
                                                                PendingCellChange {
                                                                    column: cell.column,
                                                                    old_value,
                                                                    old_is_null,
                                                                    new_value: cell.value,
                                                                    new_is_null: cell.is_null,
                                                                },
                                                            );
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                        // 右键菜单
                                        response.context_menu(|ui| {
                                            ctx_menu_style(ui);
                                            let has_cell_selection = cell_selection_anchor.is_some();
                                            if has_cell_selection {
                                                let (ar, ac) = cell_selection_anchor.unwrap();
                                                let (cr, cc) = cell_selection_current.unwrap();
                                                let (min_r, max_r) = (ar.min(cr), ar.max(cr));
                                                let (min_c, max_c) = (ac.min(cc), ac.max(cc));
                                                let sel_columns: Vec<String> = (min_c..=max_c)
                                                    .filter_map(|ci| display_columns.get(ci).cloned())
                                                    .collect();
                                                let cell_count = (max_r - min_r + 1) * sel_columns.len();
                                                if ui.button(tr!("设置为空白字符串 ({})", cell_count)).clicked() {
                                                    for row_idx in min_r..=max_r {
                                                        for col_name in &sel_columns {
                                                            let old = result.rows.get(row_idx)
                                                                .and_then(|r| r.get(col_name));
                                                            edit.pending_cell_changes.insert(
                                                                (row_idx, col_name.clone()),
                                                                PendingCellChange {
                                                                    column: col_name.clone(),
                                                                    old_value: old.map(|v| v.as_text().unwrap_or_default().to_string()).unwrap_or_default(),
                                                                    old_is_null: old.map(|v| v.is_null()).unwrap_or(true),
                                                                    new_value: String::new(),
                                                                    new_is_null: false,
                                                                },
                                                            );
                                                        }
                                                    }
                                                    clear_query_cell_selection(
                                                        cell_selection_anchor, cell_selection_current,
                                                        cell_selection_typing, cell_selection_input, cell_selection_is_null,
                                                        cell_selection_drag_started,
                                                    );
                                                    ui.close();
                                                }
                                                if ui.button(tr!("设置为 NULL ({})", cell_count)).clicked() {
                                                    for row_idx in min_r..=max_r {
                                                        for col_name in &sel_columns {
                                                            let old = result.rows.get(row_idx)
                                                                .and_then(|r| r.get(col_name));
                                                            edit.pending_cell_changes.insert(
                                                                (row_idx, col_name.clone()),
                                                                PendingCellChange {
                                                                    column: col_name.clone(),
                                                                    old_value: old.map(|v| v.as_text().unwrap_or_default().to_string()).unwrap_or_default(),
                                                                    old_is_null: old.map(|v| v.is_null()).unwrap_or(true),
                                                                    new_value: String::new(),
                                                                    new_is_null: true,
                                                                },
                                                            );
                                                        }
                                                    }
                                                    clear_query_cell_selection(
                                                        cell_selection_anchor, cell_selection_current,
                                                        cell_selection_typing, cell_selection_input, cell_selection_is_null,
                                                        cell_selection_drag_started,
                                                    );
                                                    ui.close();
                                                }
                                            } else {
                                                if ui.button(tr!("设置为空白字符串")).clicked() {
                                                    edit.pending_cell_changes.insert(
                                                        (row_index, column.clone()),
                                                        PendingCellChange {
                                                            column: column.clone(),
                                                            old_value: cell_value.as_text().unwrap_or_default().to_string(),
                                                            old_is_null: cell_value.is_null(),
                                                            new_value: String::new(),
                                                            new_is_null: false,
                                                        },
                                                    );
                                                    ui.close();
                                                }
                                                if ui.button(tr!("设置为 NULL")).clicked() {
                                                    edit.pending_cell_changes.insert(
                                                        (row_index, column.clone()),
                                                        PendingCellChange {
                                                            column: column.clone(),
                                                            old_value: cell_value.as_text().unwrap_or_default().to_string(),
                                                            old_is_null: cell_value.is_null(),
                                                            new_value: String::new(),
                                                            new_is_null: true,
                                                        },
                                                    );
                                                    ui.close();
                                                }
                                            }
                                        });
                                    });
                                }
                                row_ui.col(|ui| {
                                    table_filler_body_cell(ui, &palette, fill, row_selected);
                                });
                            });
                            let _body_elapsed = _body_start.elapsed();
                            if _body_elapsed.as_millis() > 5 {
                            }
                        });
                    // 拖拽中更新 target_index + 边缘自动滚动
                    if let Some(drag) = column_drag.as_mut() {
                        if let Some(pointer) = ctx.input(|i| i.pointer.hover_pos()) {
                            let mut new_target = drag.source_index;
                            for (i, rect) in header_cell_rects.iter().enumerate() {
                                if pointer.x < rect.left() && i == 0 {
                                    new_target = 0;
                                    break;
                                }
                                let mid_x = rect.center().x;
                                if pointer.x >= rect.left() && pointer.x < mid_x {
                                    new_target = i;
                                    break;
                                }
                                if pointer.x >= mid_x && pointer.x <= rect.right() {
                                    new_target = (i + 1).min(header_cell_rects.len());
                                    break;
                                }
                                if i == header_cell_rects.len() - 1 && pointer.x > rect.right() {
                                    new_target = header_cell_rects.len();
                                }
                            }
                            drag.target_index = new_target;
                            drag.line_x_target = if new_target < header_cell_rects.len() {
                                header_cell_rects[new_target].left()
                            } else {
                                header_cell_rects.last().map(|r| r.right()).unwrap_or(0.0)
                            };
                            if drag.source_index < header_cell_rects.len() {
                                let src_center = header_cell_rects[drag.source_index].center().x;
                                drag.ghost_x_target = pointer.x - src_center;
                            }
                            let edge_width = 80.0;
                            let speed_max = 1600.0;
                            let left_edge = scroll_clip_rect.left() + edge_width;
                            let right_edge = (scroll_clip_rect.right() - edge_width).max(left_edge);
                            if pointer.x < left_edge {
                                let t = ((left_edge - pointer.x) / edge_width).clamp(0.0, 1.0);
                                drag.scroll_speed_x = -t * speed_max;
                            } else if pointer.x > right_edge {
                                let t = ((pointer.x - right_edge) / edge_width).clamp(0.0, 1.0);
                                drag.scroll_speed_x = t * speed_max;
                            } else {
                                drag.scroll_speed_x = 0.0;
                            }
                            ctx.request_repaint();
                        } else {
                            drag.scroll_speed_x = 0.0;
                        }
                    }
                    // 列拖拽释放、ESC 取消、绘制插入线
                    let esc_pressed = ui.ctx().input(|input| input.key_pressed(egui::Key::Escape));
                    if esc_pressed {
                        *column_drag = None;
                        if cell_selection_anchor.is_none() && !selected_rows.is_empty() {
                            selected_rows.clear();
                            *selected_row = None;
                            *selection_anchor = None;
                        }
                    }
                    let column_drag_released = ui.input(|input| {
                        input.pointer.button_released(egui::PointerButton::Primary)
                    });
                    if column_drag_released {
                        if let Some(drag) = column_drag.take() {
                            if drag.source_index != drag.target_index {
                                let col_name = &display_columns[drag.source_index];
                                let mut new_display = display_columns.clone();
                                new_display.remove(drag.source_index);
                                let insert_at = if drag.target_index > drag.source_index {
                                    (drag.target_index - 1).min(new_display.len())
                                } else {
                                    drag.target_index.min(new_display.len())
                                };
                                new_display.insert(insert_at, col_name.clone());
                                *column_order = new_display
                                    .into_iter()
                                    .filter(|c| result.columns.contains(c))
                                    .collect();
                            }
                        }
                    }
                    // 绘制拖拽插入线 + 幽灵列 + 原位置挖空（带动效）
                    if let Some(drag) = column_drag.as_mut() {
                        let lerp: f32 = 0.45;
                        if drag.just_started {
                            drag.line_x = drag.line_x_target;
                            drag.ghost_x = drag.ghost_x_target;
                            drag.just_started = false;
                        } else {
                            drag.line_x += (drag.line_x_target - drag.line_x) * lerp;
                            drag.ghost_x += (drag.ghost_x_target - drag.ghost_x) * lerp;
                            ctx.request_repaint();
                        }

                        let hb = header_cell_rects.first().map(|r| r.bottom()).unwrap_or(0.0);
                        let ht = header_cell_rects.first().map(|r| r.top()).unwrap_or(0.0);

                        // 插入线
                        ui.painter().line_segment(
                            [egui::pos2(drag.line_x, ht), egui::pos2(drag.line_x, hb)],
                            egui::Stroke::new(2.0, palette.selection_bg),
                        );

                        if drag.source_index < header_cell_rects.len() {
                            let sr = header_cell_rects[drag.source_index];
                            let left = sr.left() + drag.ghost_x;
                            let w = sr.width();
                            let row_h = 28.0;
                            let bb = hb + row_h * (result.rows.len() as f32).max(1.0);

                            // 原位置挖空（表头+数据区）
                            let orig_b = egui::Rect::from_min_max(egui::pos2(sr.left(), hb), egui::pos2(sr.right(), bb));
                            let orig_h = egui::Rect::from_min_max(egui::pos2(sr.left(), ht), egui::pos2(sr.right(), hb));
                            ui.painter().rect_filled(orig_b, 0.0, palette.card_bg.gamma_multiply(0.85));
                            ui.painter().rect_filled(orig_h, 0.0, palette.card_bg.gamma_multiply(0.85));
                            let ss = egui::Stroke::new(1.0, palette.weak_text.gamma_multiply(0.5));
                            for r in &[orig_b, orig_h] {
                                let d = egui::vec2(10.0, 0.0);
                                ui.painter().line_segment([r.left_top(), r.left_top() + d], ss);
                                ui.painter().line_segment([r.right_top() - d, r.right_top()], ss);
                                ui.painter().line_segment([r.left_bottom(), r.left_bottom() + d], ss);
                                ui.painter().line_segment([r.right_bottom() - d, r.right_bottom()], ss);
                            }

                            // 幽灵列（表头+数据区）+ 数据文本（带裁剪）
                            let clip = egui::Rect::from_min_max(
                                egui::pos2(left, ht),
                                egui::pos2(left + w, ui.clip_rect().bottom()),
                            );
                            ui.painter().rect_filled(clip, 0.0, palette.selection_bg.gamma_multiply(0.12));
                            let header_text_color = palette.selection_text;
                            let text_w = (w - 16.0).max(0.0);
                            paint_text_truncated(
                                ui,
                                egui::pos2(left + 8.0, ht + 8.0),
                                &display_columns[drag.source_index],
                                egui::FontId::proportional(12.5),
                                header_text_color,
                                text_w,
                            );
                            let fid = egui::FontId::monospace(12.0);
                            let tc = palette.text;
                            let cn = &display_columns[drag.source_index];
                            let data_w = (w - 8.0).max(0.0);
                            for (i, row) in result.rows.iter().enumerate() {
                                let y = hb + row_h * (i as f32) + 8.0;
                                if y > bb { break; }
                                if let Some(cell) = row.get(cn) {
                                    paint_text_truncated(
                                        ui,
                                        egui::pos2(left + 4.0, y),
                                        &query_cell_display_text(cell, false, None).text,
                                        fid.clone(),
                                        tc,
                                        data_w,
                                    );
                                }
                            }
                        }
                    }
                    if let Some(sort_request) = sort_click_result {
                        selected_sort.set(Some(sort_request));
                    }
                    // 垂直自动滚动：直接修改内部 ScrollArea state
                    if *cell_selection_auto_scroll_y != 0.0 {
                        let v_frame_dt = ctx.input(|i| i.stable_dt).max(0.001);
                        let scroll_delta_y = *cell_selection_auto_scroll_y * v_frame_dt;
                        let max_y = (body_output_e.content_size.y - body_output_e.inner_rect.height()).max(0.0);
                        body_output_e.state.offset.y = (body_output_e.state.offset.y + scroll_delta_y).clamp(0.0, max_y);
                        body_output_e.state.store(ui.ctx(), body_output_e.id);
                        ui.ctx().request_repaint();
                    }
                    let _table_render_elapsed = _table_render_start.elapsed();
                    if _table_render_elapsed.as_millis() > 5 {
                    }
                });
            // 水平自动滚动（post-show + clamp 防抖动）
            if auto_scroll_x != 0.0 || column_drag_scroll_x != 0.0 {
                let max_x = (sa_result.content_size.x - sa_result.inner_rect.width()).max(0.0);
                sa_result.state.offset.x = (sa_result.state.offset.x + (auto_scroll_x + column_drag_scroll_x) * frame_dt).min(max_x).max(0.0);
                sa_result.state.store(ui.ctx(), sa_result.id);
                ui.ctx().request_repaint();
            }
            // 矩形选区拖拽自动滚动速度计算 (查询结果页)
            {
                let scroll_visible_rect = sa_result.inner_rect;
                let pointer_down = ui.input(|i| i.pointer.any_down());
                let pointer_pos = ui.input(|i| i.pointer.latest_pos());
                if *cell_selection_drag_started && cell_selection_anchor.is_some() && pointer_down && !*cell_selection_typing && result_column_resize_drag.is_none() {
                    if let Some(pos) = pointer_pos {
                        let bottom_edge = (scroll_visible_rect.bottom() - edge_width).max(scroll_visible_rect.top());
                        let top_edge = (scroll_visible_rect.top() + edge_width).min(scroll_visible_rect.bottom());
                        let pos_y = pos.y;
                        if pos_y > bottom_edge {
                            let t = ((pos_y - bottom_edge) / edge_width).clamp(0.0, 1.0);
                            *cell_selection_auto_scroll_y = t * speed_max;
                        } else if pos_y < top_edge {
                            let t = ((top_edge - pos_y) / edge_width).clamp(0.0, 1.0);
                            *cell_selection_auto_scroll_y = -t * speed_max;
                        } else {
                            *cell_selection_auto_scroll_y = 0.0;
                        }
                    } else {
                        *cell_selection_auto_scroll_y = 0.0;
                    }
                } else {
                    *cell_selection_auto_scroll_y = 0.0;
                }
            }
            // 处理复制整列动作
            if let Some((copy_act, col_name, col_type)) = pending_header_copy.take() {
                // 延迟计算：只在用户复制列时才遍历
                let non_null_values: Vec<String> = result.rows.iter()
                    .filter_map(|r| r.get(&col_name))
                    .filter(|v| !v.is_null())
                    .map(|v| v.as_text().unwrap_or_default().to_string())
                    .filter(|s| !s.is_empty())
                    .collect();
                action.set(Some(match copy_act {
                    TableHeaderCopyAction::CopyData => TabUiAction::CopyColumnData(non_null_values),
                    TableHeaderCopyAction::CopyAsInCondition => TabUiAction::CopyColumnAsInCondition(non_null_values, col_type),
                }));
            }
            // 处理排序：有未保存的单元格修改时必须拦截。
            // 待保存修改以 (行号, 列名) 为键，而排序会原地重排行序，
            // 保存时 rows.get(row_index) 会取到另一条记录，导致 UPDATE 写错行。
            if let Some((column, descending)) = selected_sort.take() {
                let blocked = !apply_table_sort_choice(
                    result,
                    sort_state,
                    &column,
                    descending,
                    edit.has_unsaved_changes(),
                );
                if blocked {
                    action.set(Some(TabUiAction::ShowStatusError(
                        tr!("有未保存的修改，请先保存或取消后再排序").into(),
                    )));
                }
            }
            // 列宽调整后写回
            *result_column_widths = Some(column_widths);
            // 指针释放时清除列宽调整状态
            if result_column_resize_drag.is_some() && !ctx.input(|i| i.pointer.primary_down()) {
                *result_column_resize_drag = None;
            }
            if row_num_resize_drag.is_some() && !ctx.input(|i| i.pointer.primary_down()) {
                *row_num_resize_drag = None;
            }
        });
    ResultTableActionResult { sort_click: None, action: action.take().unwrap_or(TabUiAction::None) }
}

pub(super) fn render_editable_table(ui: &mut egui::Ui, tab: &mut TableTabState) -> TabUiAction {
    let palette = mac_ui_palette_from_ui(ui);
    // MongoDB 用 _id 定位文档，不依赖表定义里的主键。
    let has_primary_key = tab.database_kind == DatabaseKind::MongoDb
        || definition_has_primary_key(tab.definition.as_ref());
    let Some(preview) = tab.preview.as_ref() else {
        ui.label(tr!("暂无预览数据"));
        return TabUiAction::None;
    };

    // Recompute search matches when needed
    if tab.search.open && tab.search.needs_recompute {
        tab.search.needs_recompute = false;
        let columns: Vec<String> = preview.columns.clone();
        tab.search.matches = compute_search_matches(&tab.search.committed_keyword, &columns, &preview.rows, tab.search.use_regex);
        tab.search.match_set = tab.search.matches.iter().copied().collect();
        tab.search.current_index = clamp_search_index(tab.search.current_index, tab.search.matches.len());
        if !tab.search.matches.is_empty() {
            tab.search.scroll_to_row = Some(tab.search.matches[0].0);
        }
    }
    let current_match_pos = tab.search.matches.get(tab.search.current_index).copied();

    let viewport_width = ui.available_width().max(0.0);
    let viewport_height = ui.available_height().max(220.0);
    // 表格所占区域（屏幕坐标，从当前光标铺满剩余可视区），
    // 用于判定“点击表格区域外 → 清除选中”
    let table_region = egui::Rect::from_min_size(
        ui.cursor().min,
        egui::vec2(viewport_width, viewport_height),
    );
    let columns = table_visible_columns(tab);
    if columns.is_empty() {
        return TabUiAction::None;
    }
    let row_count = preview.rows.len();
    let mut column_widths = if tab.preview_column_widths.len() == columns.len() {
        tab.preview_column_widths.clone()
    } else {
        let widths = estimate_query_column_widths(&columns, &preview.rows);
        tab.preview_column_widths = widths.clone();
        widths
    };
    // 行号列宽度自适应
    let auto_rn_width = estimate_row_number_width(preview.rows.len()).max(42.0);
    if (tab.preview_row_number_width - 42.0).abs() < 0.1 || (tab.preview_row_number_width - auto_rn_width).abs() < 0.1 {
        tab.preview_row_number_width = auto_rn_width;
    }
    let editable_columns = table_editable_columns(tab);
    // 列类型映射（用于按类型决定对齐方式）
    let col_type_map: std::collections::HashMap<String, String> = tab.definition.as_ref()
        .map(|def| def.columns.iter().map(|c| (c.name.clone(), c.data_type.clone())).collect())
        .unwrap_or_default();
    let mut action = TabUiAction::None;
    let mut selected_sort = None;
    let mut pending_header_copy: Option<(TableHeaderCopyAction, String, Option<String>)> = None;
    let mut should_cancel_pending_insert = false;

    egui::Frame::new()
        .fill(palette.card_bg)
        .stroke(Stroke::NONE)
        .show(ui, |ui| {
            ui.set_width(viewport_width);
            ui.set_min_height(viewport_height);
            if tab.search.open {
                let match_count = tab.search.matches.len();
                render_table_search_bar(ui, &palette, &mut tab.search, match_count);
                ui.add_space(2.0);
            }
            let mut scroll_target_row = tab.search.scroll_to_row.take();
            if tab.scroll_to_insert_row {
                scroll_target_row = Some(row_count);
                tab.scroll_to_insert_row = false;
            }
            let ctx = ui.ctx().clone();
            let modifiers = ctx.input(|input| input.modifiers);
            let ctrl_held = modifiers.ctrl || modifiers.command;
            let mut header_cell_rects: Vec<egui::Rect> = Vec::with_capacity(columns.len());
            let frame_dt = ui.input(|i| i.unstable_dt).min(1.0 / 30.0);
            // 预计算水平自动滚动速度
            let column_drag_scroll_x = tab.column_drag.as_ref().map_or(0.0, |d| d.scroll_speed_x);
            let edge_width = 60.0_f32;
            let speed_max = 1200.0_f32;
            let clip_rect_for_scroll = ui.clip_rect();
            let auto_scroll_x = if tab.cell_selection_drag_started && tab.cell_selection_anchor.is_some()
                && ui.input(|i| i.pointer.any_down())
                && !tab.cell_selection_typing
                && tab.column_resize_drag.is_none()
            {
                if let Some(pos) = ui.input(|i| i.pointer.latest_pos()) {
                    let right_edge = (clip_rect_for_scroll.right() - edge_width).max(clip_rect_for_scroll.left());
                    let left_edge = (clip_rect_for_scroll.left() + edge_width).min(clip_rect_for_scroll.right());
                    if pos.x > right_edge {
                        ((pos.x - right_edge) / edge_width).clamp(0.0, 1.0) * speed_max
                    } else if pos.x < left_edge {
                        -((left_edge - pos.x) / edge_width).clamp(0.0, 1.0) * speed_max
                    } else { 0.0 }
                } else { 0.0 }
            } else { 0.0 };
            let mut sa_editable = egui::ScrollArea::horizontal()
                .id_salt(format!("editable-table-grid-{}", tab.title))
                .auto_shrink([false, false])
                .scroll_source(egui::scroll_area::ScrollSource { drag: false, ..Default::default() })
                .show(ui, |ui| {
                    let scroll_clip_rect = ui.clip_rect();
                    ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
                    let _table_state_id = ui.id().with(format!("editable-table-body-{}", tab.title));
                    let header_y_start = ui.cursor().top();
                    let painter = ui.painter().clone();
                    let mut column_right_edges: Vec<f32> = vec![];
                    let mut is_hovering_header = false;
                    let mut hovered_header_col_idx: Option<usize> = None;
                    let mut table = TableBuilder::new(ui)
                        .vscroll(true)
                        .striped(true)
                        .resizable(false)
                        .drag_to_scroll(false)
                        .id_salt(format!("editable-table-body-{}", tab.title))
                        .cell_layout(egui::Layout::left_to_right(egui::Align::Center).with_cross_align(egui::Align::Center))
                        .cell_layout(egui::Layout::left_to_right(egui::Align::Center));
                    if let Some(row_idx) = scroll_target_row {
                        table = table.scroll_to_row(row_idx, Some(egui::Align::Center));
                    }
                    // Row number column (hidden during pending insert)
                    let show_row_number = tab.pending_insert_row.is_none();
                    if show_row_number {
                        table = table.column(
                            egui_extras::Column::initial(tab.preview_row_number_width)
                                .at_least(42.0)
                                .clip(true),
                        );
                    }
                    for &width in column_widths.iter() {
                        table = table.column(
                            egui_extras::Column::initial(width)
                                .at_least(72.0)
                                .clip(true),
                        );
                    }
                    table = table.column(
                        egui_extras::Column::remainder()
                            .at_least(0.0)
                            .clip(true),
                    );
                    let table_header = table
                        .header(30.0, |mut header| {
                            // Row number header
                            if show_row_number {
                                header.col(|ui| {
                                    let (_, clicked, _, _) = table_header_cell(ui, &palette, "#", false, None, false, false, None, false, false);
                                    if clicked {
                                        if let Some(preview) = tab.preview.as_ref() {
                                            select_all_preview_rows(tab, preview.rows.len());
                                        }
                                        // 全选/取消全选行时清除列选中和矩形选区
                                        tab.selected_columns.clear();
                                        tab.column_selection_anchor = None;
                                        clear_table_cell_selection(tab);
                                        ui.ctx().request_repaint();
                                    }
                                    // Cmd+A → 全选行（无矩形选区时；pending insert 模式行号列隐藏，此处不执行）
                                    if should_table_handle_select_all(ui.ctx()) && ui.input(|i| i.modifiers.command && i.key_pressed(egui::Key::A)) {
                                        if tab.cell_selection_anchor.is_none() {
                                            if let Some(preview) = tab.preview.as_ref() {
                                                select_all_preview_rows(tab, preview.rows.len());
                                            }
                                            tab.selected_columns.clear();
                                            tab.column_selection_anchor = None;
                                            clear_table_cell_selection(tab);
                                        }
                                    }
                                    let cell_rect = ui.max_rect();
                                    column_right_edges.push(cell_rect.right() - 1.0);
                                    let resize_handle_x = cell_rect.right() - 3.0;
                                    let resize_handle_rect = egui::Rect::from_min_max(
                                        egui::pos2(resize_handle_x, cell_rect.top()),
                                        cell_rect.right_bottom(),
                                    );
                                    let pointer_pos = ui.input(|i| i.pointer.latest_pos());
                                    let on_resize_handle = pointer_pos.map_or(false, |p| resize_handle_rect.contains(p));
                                    if ui.input(|i| i.pointer.hover_pos()).map_or(false, |p| cell_rect.contains(p)) { is_hovering_header = true; hovered_header_col_idx = Some(0); }
                                    let pointer_down = ui.input(|i| i.pointer.primary_down());
                                    let just_pressed = ui.input(|i| i.pointer.primary_pressed());
                                    let is_resizing_row_num = tab.row_num_resize_drag.is_some();
                                    if on_resize_handle || is_resizing_row_num {
                                        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeColumn);
                                    }
                                    if on_resize_handle && just_pressed {
                                        tab.row_num_resize_drag = Some(pointer_pos.unwrap().x);
                                    }
                                    if let Some(start_x) = tab.row_num_resize_drag {
                                        if pointer_down {
                                            if let Some(pos) = pointer_pos {
                                                let delta = pos.x - start_x;
                                                tab.preview_row_number_width = (tab.preview_row_number_width + delta).max(42.0);
                                                tab.row_num_resize_drag = Some(pos.x);
                                                ctx.request_repaint();
                                            }
                                        }
                                    }
                                });
                            }
                            for (col_idx, column) in columns.iter().enumerate() {
                                header.col(|ui| {
                                    let cell_rect = ui.max_rect();
                                    column_right_edges.push(cell_rect.right() - 1.0);
                                    let is_dragged = tab.column_drag.as_ref().map_or(false, |d| d.source_index == col_idx);
                                    let col_data_type = tab.definition.as_ref()
                                        .and_then(|d| d.columns.iter().find(|c| c.name == *column))
                                        .map(|c| c.data_type.clone());
                                    let has_column_values = tab.preview.as_ref()
                                        .map_or(false, |p| !p.rows.is_empty());
                                    let (sort_choice, clicked, cell_dragged, copy_action) = table_header_cell(
                                        ui,
                                        &palette,
                                        column,
                                        true,
                                        sort_indicator(&tab.preview_sort, column),
                                        false,
                                        is_dragged,
                                        col_data_type.as_deref(),
                                        has_column_values,
                                        false,
                                    );
                                    if let Some(choice) = sort_choice {
                                        selected_sort = Some((column.clone(), choice));
                                    }
                                    if clicked {
                                        if modifiers.shift {
                                            extend_column_selection(&mut tab.selected_columns, &tab.column_selection_anchor, col_idx);
                                        } else if ctrl_held {
                                            toggle_column_selection(&mut tab.selected_columns, &mut tab.column_selection_anchor, col_idx);
                                        } else {
                                            set_single_column_selection(&mut tab.selected_columns, &mut tab.column_selection_anchor, col_idx);
                                        }
                                        // 选列时清除行选中和矩形选区
                                        tab.selected_preview_row = None;
                                        tab.selected_preview_rows.clear();
                                        tab.selection_anchor_row = None;
                                        clear_table_cell_selection(tab);
                                        tab.editing_cell = None;
                                        ctx.request_repaint();
                                    }
                                    if copy_action.is_some() {
                                        pending_header_copy = copy_action.map(|a| (a, column.clone(), col_data_type));
                                    }
                                    // 列宽调整手柄（表头右侧拖拽）
                                    let resize_handle_x = cell_rect.right() - 3.0;
                                    let resize_handle_rect = egui::Rect::from_min_max(
                                        egui::pos2(resize_handle_x, cell_rect.top()),
                                        cell_rect.right_bottom(),
                                    );
                                    let pointer_pos = ui.input(|i| i.pointer.latest_pos());
                                    let on_resize_handle = pointer_pos.map_or(false, |p| resize_handle_rect.contains(p));
                                    if ui.input(|i| i.pointer.hover_pos()).map_or(false, |p| cell_rect.contains(p)) { is_hovering_header = true; hovered_header_col_idx = Some(col_idx + 1); }
                                    let pointer_down = ui.input(|i| i.pointer.primary_down());
                                    let just_pressed = ui.input(|i| i.pointer.primary_pressed());
                                    let is_resizing_this = tab.column_resize_drag
                                        .as_ref()
                                        .map_or(false, |(rc, _)| *rc == col_idx);
                                    if on_resize_handle || is_resizing_this {
                                        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeColumn);
                                    }
                                    if on_resize_handle && just_pressed {
                                        tab.column_resize_drag = Some((col_idx, pointer_pos.unwrap().x));
                                    }
                                    if let Some((resize_col, start_x)) = tab.column_resize_drag {
                                        if resize_col == col_idx && pointer_down {
                                            if let Some(pos) = pointer_pos {
                                                let delta = pos.x - start_x;
                                                if col_idx < column_widths.len() {
                                                    column_widths[col_idx] = (column_widths[col_idx] + delta).max(40.0);
                                                    tab.column_resize_drag = Some((col_idx, pos.x));
                                                    ctx.request_repaint();
                                                }
                                            }
                                        }
                                    }
                                    // 拖拽开始：记录原始列位置（列宽调整时不触发）
                                    if cell_dragged && tab.column_drag.is_none() && tab.column_resize_drag.is_none() {
                                        let initial_x = cell_rect.left();
                                        tab.column_drag = Some(TableColumnDragState::new(col_idx, col_idx, initial_x));
                                    }
                                    header_cell_rects.push(cell_rect);
                                });
                            }
                            header.col(|ui| {
                                table_filler_header_cell(ui, &palette);
                            });
                        });
                    // 指针释放时清除列宽调整状态
                    if tab.column_resize_drag.is_some() && !ctx.input(|i| i.pointer.primary_down()) {
                        tab.column_resize_drag = None;
                    }
                    if tab.row_num_resize_drag.is_some() && !ctx.input(|i| i.pointer.primary_down()) {
                        tab.row_num_resize_drag = None;
                    }
                    // 列宽调整后写回
                    tab.preview_column_widths = column_widths;
                    // 拖拽中更新 target_index（不在此处绘制，等 body 完成后绘制）
                    if let Some(drag) = tab.column_drag.as_mut() {
                        if let Some(pointer) = ctx.input(|i| i.pointer.hover_pos()) {
                            let mut new_target = drag.source_index;
                            for (i, rect) in header_cell_rects.iter().enumerate() {
                                if pointer.x < rect.left() && i == 0 {
                                    new_target = 0;
                                    break;
                                }
                                let mid_x = rect.center().x;
                                if pointer.x >= rect.left() && pointer.x < mid_x {
                                    new_target = i;
                                    break;
                                }
                                if pointer.x >= mid_x && pointer.x <= rect.right() {
                                    new_target = (i + 1).min(header_cell_rects.len());
                                    break;
                                }
                                if i == header_cell_rects.len() - 1 && pointer.x > rect.right() {
                                    new_target = header_cell_rects.len();
                                }
                            }
                            drag.target_index = new_target;
                            // 插入线目标 X
                            drag.line_x_target = if new_target < header_cell_rects.len() {
                                header_cell_rects[new_target].left()
                            } else {
                                header_cell_rects.last().map(|r| r.right()).unwrap_or(0.0)
                            };
                            // 幽灵列目标偏移
                            if drag.source_index < header_cell_rects.len() {
                                let src_center = header_cell_rects[drag.source_index].center().x;
                                drag.ghost_x_target = pointer.x - src_center;
                            }
                            // 边缘自动滚动：指针接近左右边缘时产生滚动速度
                            let edge_width = 80.0;
                            let speed_max = 1600.0; // px/s
                            let left_edge = scroll_clip_rect.left() + edge_width;
                            let right_edge = (scroll_clip_rect.right() - edge_width).max(left_edge);
                            if pointer.x < left_edge {
                                let t = ((left_edge - pointer.x) / edge_width).clamp(0.0, 1.0);
                                drag.scroll_speed_x = -t * speed_max;
                            } else if pointer.x > right_edge {
                                let t = ((pointer.x - right_edge) / edge_width).clamp(0.0, 1.0);
                                drag.scroll_speed_x = t * speed_max;
                            } else {
                                drag.scroll_speed_x = 0.0;
                            }
                            ctx.request_repaint();
                        } else {
                            drag.scroll_speed_x = 0.0;
                        }
                    }
                    if let Some((copy_act, col_name, col_type)) = pending_header_copy.take() {
                        let non_null_values: Vec<String> = tab.preview.as_ref()
                            .map(|p| p.rows.iter()
                                .filter_map(|r| r.get(&col_name))
                                .filter(|v| !v.is_null())
                                .map(|v| v.as_text().unwrap_or_default().to_string())
                                .filter(|s| !s.is_empty())
                                .collect())
                            .unwrap_or_default();
                        action = match copy_act {
                            TableHeaderCopyAction::CopyData => TabUiAction::CopyColumnData(non_null_values),
                            TableHeaderCopyAction::CopyAsInCondition => TabUiAction::CopyColumnAsInCondition(non_null_values, col_type),
                        };
                    }
                    // 在表头悬停时绘制悬浮列的左右边界线
                    if is_hovering_header && !column_right_edges.is_empty() {
                        let header_y_range = egui::Rangef::new(header_y_start, header_y_start + 30.0);
                        if let Some(idx) = hovered_header_col_idx {
                            if idx < column_right_edges.len() {
                                painter.vline(column_right_edges[idx], header_y_range, Stroke::new(1.0, palette.accent_button_stroke));
                            }
                            if idx > 0 && idx - 1 < column_right_edges.len() {
                                painter.vline(column_right_edges[idx - 1], header_y_range, Stroke::new(1.0, palette.accent_button_stroke));
                            }
                        }
                    }
                    let mut body_output = table_header.body(|body| {
                                // Sync PendingInsert editing cell value to pending_row each frame
                                if let Some(edit) = tab.editing_cell.as_ref() {
                                    if matches!(edit.target, TableEditTarget::PendingInsert) {
                                        if let Some(pending_row) = tab.pending_insert_row.as_mut() {
                                            if edit.is_null {
                                                pending_row.insert(edit.column.clone(), QueryCellValue::Null);
                                            } else {
                                                pending_row.insert(edit.column.clone(), QueryCellValue::Text(edit.value.clone()));
                                            }
                                        }
                                    }
                                }

                            // Use a flag to defer commit (avoids double mutable borrow)
                            let mut pending_insert_switch = false;
                            body.rows(28.0, row_count + if tab.pending_insert_row.is_some() { 1 } else { 0 }, |mut row_ui| {
                                let row_index = row_ui.index();
                                if row_index < row_count {
                                        let row_selected = table_row_is_selected(tab, row_index);
                                        let fill = table_row_fill(
                                            &palette,
                                            row_index,
                                            row_selected,
                                            false,
                                        );
                                    // Row number cell (hidden during pending insert)
                                    if show_row_number {
                                        row_ui.col(|ui| {
                                        let row_num_value = QueryCellValue::Text(format!("{}", row_index + 1));
                                        let (response, _, _) = render_table_body_interactive_cell(
                                            ui,
                                            &palette,
                                            fill,
                                            &row_num_value,
                                            false,
                                            row_selected,
                                            false,
                                            false,
                                            false,
                                            "",
                                            false, false, false, false, "", false,
                                            None,
                                        );
                                        let modifiers = ui.ctx().input(|input| input.modifiers);
                                        let toggle_select = modifiers.ctrl || modifiers.command;
                                        let range_select = modifiers.shift;
                                        if response.clicked() {
                                            if range_select {
                                                extend_preview_selection(tab, row_index);
                                                tab.editing_cell = None;
                                            } else if toggle_select {
                                                toggle_preview_selection(tab, row_index);
                                                tab.editing_cell = None;
                                            } else {
                                                set_single_preview_selection(tab, row_index);
                                                tab.editing_cell = None;
                                            }
                                            // 选行时清除列选中和矩形选区
                                            tab.selected_columns.clear();
                                            tab.column_selection_anchor = None;
                                            clear_table_cell_selection(tab);
                                            ui.ctx().request_repaint();
                                        }
                                        response.context_menu(|ui| {
                                            ctx_menu_style(ui);
                                            let selected_row_indices =
                                                preview_selected_row_indices(tab, row_index);
                                            let selected_count = selected_row_indices.len();
                                            if ui.button(tr!("添加记录")).clicked() {
                                                tab.pending_insert_row =
                                                    Some(create_empty_insert_row(&editable_columns));
                                                tab.scroll_to_insert_row = true;
                                                tab.editing_cell = editable_columns.first().map(|first| {
                                                    TableCellEditState {
                                                        target: TableEditTarget::PendingInsert,
                                                        column: first.clone(),
                                                        value: String::new(),
                                                        is_null: false,
                                                        original_value: String::new(),
                                                        original_is_null: false,
                                                        focus_requested: true,
                                                    }
                                                });
                                                ui.close();
                                            }
                                            if ui
                                                .add_enabled(
                                                    !tab.table.is_view && has_primary_key,
                                                    egui::Button::new(if selected_count > 1 {
                                                        tr!("删除选中 {} 条记录", selected_count)
                                                    } else {
                                                        tr!("删除记录").into()
                                                    }),
                                                )
                                                .clicked()
                                            {
                                                action = TabUiAction::DeleteActiveTableRows(
                                                    selected_row_indices.clone(),
                                                );
                                                ui.close();
                                            }
                                            ui.separator();
                                            let copy_tsv_label = if selected_count > 1 {
                                                tr!("复制选中 {} 条数据", selected_count)
                                            } else {
                                                tr!("复制数据").into()
                                            };
                                            ctx_menu_button(ui, copy_tsv_label, |ui| {
                                                if ui.button(tr!("带表头复制")).clicked() {
                                                    action = TabUiAction::CopyActiveTableRowsAsTsv(selected_row_indices.clone(), true);
                                                    ui.close();
                                                }
                                                if ui.button(tr!("不带表头复制")).clicked() {
                                                    action = TabUiAction::CopyActiveTableRowsAsTsv(selected_row_indices.clone(), false);
                                                    ui.close();
                                                }
                                            });
                                            let copy_label = if tab.database_kind == DatabaseKind::MongoDb {
                                                tr!("复制为 insertMany 命令")
                                            } else {
                                                tr!("复制为 INSERT 语句")
                                            };
                                            ctx_menu_button(ui, copy_label, |ui| {
                                                if ui.button(tr!("完整复制")).clicked() {
                                                    action =
                                                        TabUiAction::CopyActiveTableRowsAsInsert(
                                                            selected_row_indices.clone(),
                                                        );
                                                    ui.close();
                                                }
                                                if ui.button(tr!("忽略主键复制")).clicked() {
                                                    action =
                                                        TabUiAction::CopyActiveTableRowsAsInsertWithoutPk(
                                                            selected_row_indices.clone(),
                                                        );
                                                    ui.close();
                                                }
                                            });
                                            let has_pk = tab.definition.as_ref().is_some_and(|def| {
                                                def.columns.iter().any(|c| c.primary_key)
                                            });
                                            let update_label = if tab.database_kind == DatabaseKind::MongoDb {
                                                tr!("复制为 updateOne 命令")
                                            } else {
                                                tr!("复制为 UPDATE 语句")
                                            };
                                            if ui.add_enabled(has_pk, egui::Button::new(update_label)).clicked() {
                                                action =
                                                    TabUiAction::CopyActiveTableRowsAsUpdate(
                                                        selected_row_indices.clone(),
                                                    );
                                                ui.close();
                                            }
                                            if ui.button(tr!("复制为 JSON")).clicked() {
                                                action =
                                                    TabUiAction::CopyActiveTableRowsAsJson(
                                                        selected_row_indices.clone(),
                                                    );
                                                ui.close();
                                            }
                                        });
                                        });
                                    }
                                    for (col_idx, column) in columns.iter().enumerate() {
                                        row_ui.col(|ui| {
                                            let mut cell_value = tab
                                                .preview
                                                .as_ref()
                                                .and_then(|preview| preview.rows.get(row_index))
                                                .and_then(|row| row.get(column))
                                                .cloned()
                                                .unwrap_or_default();
                                            // 只在有待处理变更时才查找，避免每帧克隆 String
                                            if !tab.pending_cell_changes.is_empty() {
                                                if let Some(change) = tab.pending_cell_changes.get(&(row_index, column.clone())) {
                                                    cell_value = if change.new_is_null {
                                                        QueryCellValue::Null
                                                    } else {
                                                        QueryCellValue::Text(change.new_value.clone())
                                                    };
                                                }
                                            }
                                            let is_editing = matches!(
                                                tab.editing_cell.as_ref(),
                                                Some(edit)
                                                    if edit.target == TableEditTarget::ExistingRow(row_index)
                                                        && edit.column == *column
                                            );
                                            let column_selected = tab.selected_columns.contains(&col_idx);
                                            let search_highlight = tab.search.open && tab.search.match_set.contains(&(row_index, col_idx));
                                            let is_current_match = current_match_pos == Some((row_index, col_idx));

                                            // 终点单元格输入框（矩形选区正在输入时）
                                            let is_endpoint = matches!(tab.cell_selection_current, Some((r, c)) if r == row_index && c == col_idx);
                                            if is_endpoint && tab.cell_selection_typing {
                                                let editor_fill = table_active_cell_fill(&palette, fill, false, false);
                                                ui.painter().rect_filled(
                                                    table_cell_fill_rect(ui.max_rect(), false),
                                                    0.0,
                                                    editor_fill,
                                                );
                                                let mut inner = egui::Frame::new()
                                                    .fill(Color32::TRANSPARENT)
                                                    .stroke(Stroke::new(1.0, palette.selection_stroke))
                                                    .inner_margin(egui::Margin::ZERO)
                                                    .show(ui, |ui| {
                                                        ui.set_min_height(28.0);
                                                        TextEdit::singleline(&mut tab.cell_selection_input)
                                                            .frame(false)
                                                            .margin(egui::Margin::symmetric(4, 1))
                                                            .desired_width(ui.available_width().max(24.0))
                                                            .show(ui)
                                                    });
                                                if tab.cell_selection_focus_requested {
                                                    inner.inner.response.request_focus();
                                                    let cursor = egui::text::CCursor::new(tab.cell_selection_input.chars().count());
                                                    inner.inner.state.cursor.set_char_range(Some(egui::text::CCursorRange::one(cursor)));
                                                    inner.inner.state.store(ui.ctx(), inner.inner.response.id);
                                                    tab.cell_selection_focus_requested = false;
                                                }
                                                // 每帧同步到 pending_cell_changes（实时显示保存按钮）
                                                sync_cell_selection_to_pending(tab, &columns);
                                                let (v_grid, h_grid) = table_grid_colors(&palette, editor_fill, false);
                                                paint_table_grid_lines(ui, inner.response.rect, v_grid, h_grid);

                                                // Esc → 撤销已同步的变更并清除选区
                                                let esc_pressed = ui.input(|i| i.key_pressed(egui::Key::Escape));
                                                if esc_pressed {
                                                    revert_cell_selection_pending(tab, &columns);
                                                    clear_table_cell_selection(tab);
                                                } else {
                                                    // Enter 或失焦 → 批量提交
                                                    let enter_pressed = ui.ctx().input(|input| {
                                                        input.key_pressed(egui::Key::Enter)
                                                    });
                                                    if enter_pressed || inner.inner.response.lost_focus() {
                                                        commit_cell_selection(tab, &columns);
                                                    }
                                                    // Ctrl+S → 自动确认再保存
                                                    if ui.input(|i| i.key_pressed(egui::Key::S) && (i.modifiers.ctrl || i.modifiers.command)) {
                                                        commit_cell_selection(tab, &columns);
                                                        tab.deferred_save_action = true;
                                                    }
                                                }
                                                return; // 闭包内提前返回
                                            }

                                            let (response, _pointer_over, _cell_rect) = if is_editing {
                                                let edit = tab.editing_cell.as_mut().expect("edit state");
                                                let r = render_table_editor_cell(
                                                    ui,
                                                    &palette,
                                                    fill,
                                                    edit,
                                                    false,
                                                    row_selected,
                                                );
                                                (r, false, ui.max_rect())
                                            } else {
                                                render_table_body_interactive_cell(
                                                    ui,
                                                    &palette,
                                                    fill,
                                                    &cell_value,
                                                    false,
                                                    row_selected,
                                                    column_selected,
                                                    search_highlight,
                                                    is_current_match,
                                                    &tab.search.committed_keyword,
                                                    true,  // selectable
                                                    cell_in_selection(tab, row_index, col_idx),
                                                    matches!(tab.cell_selection_current, Some((r, c)) if r == row_index && c == col_idx),
                                                    tab.cell_selection_typing,
                                                    &tab.cell_selection_input,
                                                    tab.cell_selection_is_null,
                                                    col_type_map.get(column).map(|s| s.as_str()),
                                                )
                                            };
                                            let modifiers = ui.ctx().input(|input| input.modifiers);
                                            let _toggle_select = modifiers.ctrl || modifiers.command;
                                            let _range_select = modifiers.shift;
                                            // ── 矩形选区交互 ──
                                            {
                                                // 全局指针状态（response.drag_* 只在拖拽起始单元格触发，
                                                // 跨单元格拖拽需要用 ui.input() 跟踪指针位置）
                                                let _pointer_pressed = ui.input(|i| i.pointer.primary_pressed());
                                                let pointer_down = ui.input(|i| i.pointer.primary_down());
                                                let pointer_just_released = ui.input(|i| i.pointer.primary_released());
                                                let cell_contains_pointer = response.contains_pointer();
                                                // 拖拽开始：指针按下且在当前单元格内，无已有选区或点击了不同单元格
                                                if response.is_pointer_button_down_on()
                                                    && ui.input(|i| i.pointer.primary_pressed())
                                                    && !is_editing
                                                    && !tab.cell_selection_typing
                                                    && !tab.cell_selection_drag_started
                                                    && tab.column_resize_drag.is_none()
                                                    && (tab.cell_selection_anchor.is_none()
                                                        || tab.cell_selection_anchor.is_some_and(|a| a != (row_index, col_idx)))
                                                {
                                                    tab.cell_selection_anchor = Some((row_index, col_idx));
                                                    tab.cell_selection_current = Some((row_index, col_idx));
                                                    tab.cell_selection_typing = false;
                                                    tab.cell_selection_input.clear();
                                                    tab.cell_selection_is_null = false;
                                                    tab.cell_selection_drag_started = true;
                                                    tab.editing_cell = None;
                                                    // 行/列选中不在按下时清除，拖拽跨越单元格时才清除（避免单击选中整行时闪烁）
                                                }
                                                // 拖拽中：指针持续按下且移动到当前单元格
                                                if tab.cell_selection_drag_started
                                                    && pointer_down
                                                    && cell_contains_pointer
                                                    && tab.cell_selection_anchor.is_some()
                                                    && !tab.cell_selection_typing
                                                    && tab.column_resize_drag.is_none()
                                                {
                                                    // 拖拽跨越到不同单元格：清除行选中和列选中，进入矩形选区模式
                                                    if tab.cell_selection_current != Some((row_index, col_idx)) {
                                                        tab.cell_selection_current = Some((row_index, col_idx));
                                                        tab.selected_preview_row = None;
                                                        tab.selected_preview_rows.clear();
                                                        tab.selection_anchor_row = None;
                                                        tab.selected_columns.clear();
                                                        tab.column_selection_anchor = None;
                                                    }
                                                }
                                                // 拖拽结束：指针松开
                                                if pointer_just_released && tab.cell_selection_anchor.is_some() && !tab.cell_selection_typing {
                                                    tab.cell_selection_drag_started = false;
                                                    if let (Some((ar, ac)), Some((cr, cc))) = (tab.cell_selection_anchor, tab.cell_selection_current) {
                                                        if ar == cr && ac == cc {
                                                            if response.clicked() {
                                                                // 真正的单击（按下后几乎未移动）：清除选区，由 click 逻辑处理选行/编辑
                                                                tab.cell_selection_anchor = None;
                                                                tab.cell_selection_current = None;
                                                                tab.cell_selection_drag_started = false;
                                                            } else {
                                                                // 按下后明显移动但未离开锚点格（同格拖拽 / 拖出又收回）：
                                                                // 视为拖拽框选 → 保留 1×1 矩形选区，清除行/列选中
                                                                tab.selected_preview_row = None;
                                                                tab.selected_preview_rows.clear();
                                                                tab.selection_anchor_row = None;
                                                                tab.selected_columns.clear();
                                                                tab.column_selection_anchor = None;
                                                                ui.ctx().request_repaint();
                                                            }
                                                        }
                                                    }
                                                }
                                            }
                                            // ── 矩形选区键盘输入 ──
                                            if tab.cell_selection_anchor.is_some() {
                                                // Esc → 清除选区（任何模式下都生效）
                                                if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                                                    tab.cell_selection_anchor = None;
                                                    tab.cell_selection_current = None;
                                                    tab.cell_selection_typing = false;
                                                    tab.cell_selection_input.clear();
                                                    tab.cell_selection_drag_started = false;
                                                }
                                                // Cmd+A → 全选
                                                if should_table_handle_select_all(ui.ctx()) && ui.input(|i| i.modifiers.command && i.key_pressed(egui::Key::A)) {
                                                    let max_row = tab.preview.as_ref().map(|p| p.rows.len().saturating_sub(1)).unwrap_or(0);
                                                    let max_col = columns.len().saturating_sub(1);
                                                    tab.cell_selection_anchor = Some((0, 0));
                                                    tab.cell_selection_current = Some((max_row, max_col));
                                                }
                                            }
                                            if tab.cell_selection_anchor.is_some() && !tab.cell_selection_typing {
                                                // Cmd+V 粘贴：检测 Paste 事件或 Cmd+V 按键
                                                let cmd_v = ui.input(|i| {
                                                    let has_paste_event = i.events.iter().any(|e| matches!(e, egui::Event::Paste(_)));
                                                    let cmd_v_pressed = i.modifiers.command && i.key_pressed(egui::Key::V);
                                                    has_paste_event || cmd_v_pressed
                                                });
                                                if cmd_v {
                                                    let clipboard_text = arboard::Clipboard::new()
                                                        .ok()
                                                        .and_then(|mut cb| cb.get_text().ok())
                                                        .unwrap_or_default();
                                                    // 直接提交到 pending_cell_changes，不需要 Enter
                                                    tab.cell_selection_input = clipboard_text;
                                                    tab.cell_selection_is_null = false;
                                                    commit_cell_selection(tab, &columns);
                                                }
                                                // 字符输入 → 非 NULL
                                                let text_input: Option<String> = ui.input(|i| {
                                                    for event in &i.events {
                                                        if let egui::Event::Text(text) = event {
                                                            return Some(text.clone());
                                                        }
                                                    }
                                                    None
                                                });
                                                if let Some(text) = text_input {
                                                    tab.cell_selection_typing = true;
                                                    tab.cell_selection_input = text;
                                                    tab.cell_selection_is_null = false;
                                                    tab.cell_selection_focus_requested = true;
                                                    sync_cell_selection_to_pending(tab, &columns);
                                                    ui.ctx().request_repaint();
                                                }
                                                // Backspace/Delete → NULL
                                                let backspace = ui.input(|i| {
                                                    i.key_pressed(egui::Key::Backspace) || i.key_pressed(egui::Key::Delete)
                                                });
                                                if backspace {
                                                    tab.cell_selection_typing = true;
                                                    tab.cell_selection_input.clear();
                                                    tab.cell_selection_is_null = true;
                                                    sync_cell_selection_to_pending(tab, &columns);
                                                }
                                                // Cmd+Delete → 空字符串（非 NULL）
                                                if ui.input(|i| i.modifiers.command && i.key_pressed(egui::Key::Delete)) {
                                                    tab.cell_selection_typing = true;
                                                    tab.cell_selection_input.clear();
                                                    tab.cell_selection_is_null = false;
                                                    sync_cell_selection_to_pending(tab, &columns);
                                                }
                                            }
                                            if !is_editing && response.clicked() {
                                                let had_cell_selection = tab.cell_selection_anchor.is_some();
                                                if had_cell_selection {
                                                    // 有选区时的点击处理（输入模式下也生效）
                                                    clear_table_cell_selection(tab);
                                                }
                                                // 单击单元格：选中整行（行为与行号列一致）
                                                let modifiers = ui.ctx().input(|input| input.modifiers);
                                                let toggle_select = modifiers.ctrl || modifiers.command;
                                                let range_select = modifiers.shift;
                                                tab.selected_columns.clear();
                                                tab.column_selection_anchor = None;
                                                if range_select {
                                                    extend_preview_selection(tab, row_index);
                                                } else if toggle_select {
                                                    toggle_preview_selection(tab, row_index);
                                                } else {
                                                    set_single_preview_selection(tab, row_index);
                                                    if !has_primary_key && !had_cell_selection {
                                                        action = TabUiAction::ShowStatusError(
                                                            tr!("该表没有主键，无法安全定位行，已禁止保存").into(),
                                                        );
                                                    }
                                                    if !had_cell_selection
                                                        && tab.pending_insert_row.is_none()
                                                        && !cell_value.is_binary()
                                                    {
                                                        // 普通单击且无矩形选区残留：选中整行并进入编辑模式
                                                        commit_current_edit_to_pending(tab);
                                                        tab.editing_cell = Some(TableCellEditState {
                                                            target: TableEditTarget::ExistingRow(row_index),
                                                            column: column.clone(),
                                                            value: cell_value
                                                                .as_text()
                                                                .unwrap_or_default()
                                                                .to_string(),
                                                            is_null: cell_value.is_null(),
                                                            original_value: cell_value
                                                                .as_text()
                                                                .unwrap_or_default()
                                                                .to_string(),
                                                            original_is_null: cell_value.is_null(),
                                                            focus_requested: true,
                                                        });
                                                    }
                                                }
                                                ui.ctx().request_repaint();
                                            }
                                            if is_editing {
                                                let multiline_esc = ui.data_mut(|d| d.remove_temp::<bool>(egui::Id::new("multiline_esc_cancel")).unwrap_or(false));
                                                if multiline_esc {
                                                    if let Some(edit) = tab.editing_cell.take() {
                                                        if let TableEditTarget::ExistingRow(row_index) = edit.target {
                                                            tab.pending_cell_changes.remove(&(row_index, edit.column));
                                                        }
                                                    }
                                                }
                                                let multiline_confirm = ui.data_mut(|d| {
                                                let v = d.get_persisted::<bool>(egui::Id::new("multiline_confirm")).unwrap_or(false);
                                                if v { d.insert_persisted(egui::Id::new("multiline_confirm"), false); }
                                                v
                                            });
                                                let multiline_cell = tab.editing_cell.as_ref().map_or(false, |e| e.value.contains('\n'));
                                                let enter_pressed = !multiline_cell && ui.ctx().input(|input| {
                                                    input.key_pressed(egui::Key::Enter)
                                                });
                                                let old_value = cell_value.as_text().unwrap_or_default().to_string();
                                                let old_is_null = cell_value.is_null();
                                                if enter_pressed || multiline_confirm || response.lost_focus() {
                                                    let target = TableEditTarget::ExistingRow(row_index);
                                                    let still_mine = tab.editing_cell.as_ref()
                                                        .map_or(false, |e| e.target == target && e.column == *column);
                                                    if still_mine || enter_pressed || multiline_confirm {
                                                        if let Some(edit) = tab.editing_cell.take() {
                                                        tab.committed_edit_this_frame = true;
                                                        if enter_pressed || (!multiline_confirm && response.lost_focus()) {
                                                            tab.deferred_save_action = true;
                                                        }
                                                        if edit.target == TableEditTarget::ExistingRow(row_index) {
                                                            if edit.is_null != old_is_null || edit.value != old_value {
                                                                tab.pending_cell_changes.insert(
                                                                    (row_index, edit.column.clone()),
                                                                    PendingCellChange {
                                                                        column: edit.column,
                                                                        old_value: old_value.clone(),
                                                                        old_is_null,
                                                                        new_value: edit.value,
                                                                        new_is_null: edit.is_null,
                                                                    },
                                                                );
                                                            }
                                                        } else if let Some(ref mut inserts) = tab.pending_insert_row {
                                                            if edit.is_null {
                                                                inserts.insert(edit.column.clone(), QueryCellValue::Null);
                                                            } else {
                                                                inserts.insert(edit.column.clone(), QueryCellValue::Text(edit.value));
                                                            }
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                        response.context_menu(|ui| {
                                            ctx_menu_style(ui);
                                            let selected_row_indices =
                                                preview_selected_row_indices(tab, row_index);
                                            let selected_count = selected_row_indices.len();
                                            if ui.button(tr!("添加记录")).clicked() {
                                                tab.pending_insert_row =
                                                    Some(create_empty_insert_row(&editable_columns));
                                                tab.scroll_to_insert_row = true;
                                                tab.editing_cell = editable_columns.first().map(|first| {
                                                    TableCellEditState {
                                                        target: TableEditTarget::PendingInsert,
                                                        column: first.clone(),
                                                        value: String::new(),
                                                        is_null: false,
                                                        original_value: String::new(),
                                                        original_is_null: false,
                                                        focus_requested: true,
                                                    }
                                                });
                                                ui.close();
                                            }
                                            let has_cell_selection = tab.cell_selection_anchor.is_some();
                                            if has_cell_selection {
                                                // 矩形选区模式：菜单项对所有选中单元格生效
                                                let (ar, ac) = tab.cell_selection_anchor.unwrap();
                                                let (cr, cc) = tab.cell_selection_current.unwrap();
                                                let (min_r, max_r) = (ar.min(cr), ar.max(cr));
                                                let (min_c, max_c) = (ac.min(cc), ac.max(cc));
                                                let sel_columns: Vec<String> = (min_c..=max_c)
                                                    .filter_map(|ci| columns.get(ci).cloned())
                                                    .collect();
                                                let cell_count = (max_r - min_r + 1) * sel_columns.len();
                                                if ui.button(tr!("设置为空白字符串 ({})", cell_count)).clicked() {
                                                    if let Some(preview) = tab.preview.as_ref() {
                                                        for row_idx in min_r..=max_r {
                                                            for col_name in &sel_columns {
                                                                let old = preview.rows.get(row_idx)
                                                                    .and_then(|r| r.get(col_name));
                                                                tab.pending_cell_changes.insert(
                                                                    (row_idx, col_name.clone()),
                                                                    PendingCellChange {
                                                                        column: col_name.clone(),
                                                                        old_value: old.map(|v| v.as_text().unwrap_or_default().to_string()).unwrap_or_default(),
                                                                        old_is_null: old.map(|v| v.is_null()).unwrap_or(true),
                                                                        new_value: String::new(),
                                                                        new_is_null: false,
                                                                    },
                                                                );
                                                            }
                                                        }
                                                    }
                                                    clear_table_cell_selection(tab);
                                                    ui.close();
                                                }
                                                if ui.button(tr!("设置为 NULL ({})", cell_count)).clicked() {
                                                    if let Some(preview) = tab.preview.as_ref() {
                                                        for row_idx in min_r..=max_r {
                                                            for col_name in &sel_columns {
                                                                let old = preview.rows.get(row_idx)
                                                                    .and_then(|r| r.get(col_name));
                                                                tab.pending_cell_changes.insert(
                                                                    (row_idx, col_name.clone()),
                                                                    PendingCellChange {
                                                                        column: col_name.clone(),
                                                                        old_value: old.map(|v| v.as_text().unwrap_or_default().to_string()).unwrap_or_default(),
                                                                        old_is_null: old.map(|v| v.is_null()).unwrap_or(true),
                                                                        new_value: String::new(),
                                                                        new_is_null: true,
                                                                    },
                                                                );
                                                            }
                                                        }
                                                    }
                                                    clear_table_cell_selection(tab);
                                                    ui.close();
                                                }
                                            } else {
                                                // 单元格模式：对当前单元格生效
                                                if ui.button(tr!("设置为空白字符串")).clicked() {
                                                    tab.pending_cell_changes.insert(
                                                        (row_index, column.clone()),
                                                        PendingCellChange {
                                                            column: column.clone(),
                                                            old_value: cell_value.as_text().unwrap_or_default().to_string(),
                                                            old_is_null: cell_value.is_null(),
                                                            new_value: String::new(),
                                                            new_is_null: false,
                                                        },
                                                    );
                                                    ui.close();
                                                }
                                                if ui.button(tr!("设置为 NULL")).clicked() {
                                                    tab.pending_cell_changes.insert(
                                                        (row_index, column.clone()),
                                                        PendingCellChange {
                                                            column: column.clone(),
                                                            old_value: cell_value.as_text().unwrap_or_default().to_string(),
                                                            old_is_null: cell_value.is_null(),
                                                            new_value: String::new(),
                                                            new_is_null: true,
                                                        },
                                                    );
                                                    ui.close();
                                                }
                                            }
                                            ui.separator();
                                                if ui
                                                    .add_enabled(
                                                        !tab.table.is_view && has_primary_key,
                                                        egui::Button::new(if selected_count > 1 {
                                                            tr!("删除选中 {} 条记录", selected_count)
                                                        } else {
                                                            tr!("删除记录").into()
                                                        }),
                                                    )
                                                    .clicked()
                                                {
                                                    action = TabUiAction::DeleteActiveTableRows(
                                                        selected_row_indices.clone(),
                                                    );
                                                    ui.close();
                                                }
                                                ui.separator();
                                                let copy_tsv_label = if selected_count > 1 {
                                                    tr!("复制选中 {} 条数据", selected_count)
                                                } else {
                                                    tr!("复制数据").into()
                                                };
                                                ctx_menu_button(ui, copy_tsv_label, |ui| {
                                                    if ui.button(tr!("带表头复制")).clicked() {
                                                        action = TabUiAction::CopyActiveTableRowsAsTsv(selected_row_indices.clone(), true);
                                                        ui.close();
                                                    }
                                                    if ui.button(tr!("不带表头复制")).clicked() {
                                                        action = TabUiAction::CopyActiveTableRowsAsTsv(selected_row_indices.clone(), false);
                                                        ui.close();
                                                    }
                                                });
                                                let copy_label = if tab.database_kind == DatabaseKind::MongoDb {
                                                    tr!("复制为 insertMany 命令")
                                                } else {
                                                    tr!("复制为 INSERT 语句")
                                                };
                                                ctx_menu_button(ui, copy_label, |ui| {
                                                    if ui.button(tr!("完整复制")).clicked() {
                                                        action =
                                                            TabUiAction::CopyActiveTableRowsAsInsert(
                                                                selected_row_indices.clone(),
                                                            );
                                                        ui.close();
                                                    }
                                                    if ui.button(tr!("忽略主键复制")).clicked() {
                                                        action =
                                                            TabUiAction::CopyActiveTableRowsAsInsertWithoutPk(
                                                                selected_row_indices.clone(),
                                                            );
                                                        ui.close();
                                                    }
                                                });
                                                let has_pk = tab.definition.as_ref().is_some_and(|def| {
                                                    def.columns.iter().any(|c| c.primary_key)
                                                });
                                                let update_label = if tab.database_kind == DatabaseKind::MongoDb {
                                                    tr!("复制为 updateOne 命令")
                                                } else {
                                                    tr!("复制为 UPDATE 语句")
                                                };
                                                if ui.add_enabled(has_pk, egui::Button::new(update_label)).clicked() {
                                                    action =
                                                        TabUiAction::CopyActiveTableRowsAsUpdate(
                                                            selected_row_indices.clone(),
                                                        );
                                                    ui.close();
                                                }
                                                if ui.button(tr!("复制为 JSON")).clicked() {
                                                    action =
                                                        TabUiAction::CopyActiveTableRowsAsJson(
                                                            selected_row_indices.clone(),
                                                        );
                                                    ui.close();
                                                }
                                            });
                                        });
                                    }
                                    row_ui.col(|ui| {
                                        table_filler_body_cell(ui, &palette, fill, row_selected);
                                    });
                                } else {
                                    if let Some(pending_row) = tab.pending_insert_row.as_mut() {
                                        let fill =
                                            table_row_fill(&palette, row_count, false, true);
                                        for (col_idx, column) in columns.iter().enumerate() {
                                            row_ui.col(|ui| {
                                                let is_editing = matches!(
                                                    tab.editing_cell.as_ref(),
                                                    Some(edit)
                                                        if edit.target == TableEditTarget::PendingInsert
                                                            && edit.column == *column
                                                );
                                                let (response, _pointer_over, _cell_rect) = if is_editing {
                                                    let edit =
                                                        tab.editing_cell.as_mut().expect("edit state");
                                                    let r = render_table_editor_cell(
                                                        ui, &palette, fill, edit, true, false,
                                                    );
                                                    (r, false, ui.max_rect())
                                                } else {
                                                    render_table_body_interactive_cell(
                                                        ui,
                                                        &palette,
                                                        fill,
                                                        pending_row
                                                            .get(column)
                                                            .unwrap_or(&QueryCellValue::Null),
                                                        false,
                                                        false,
                                                        false,
                                                        false,
                                                        false,
                                                        "",
                                                        false, false, false, false, "", false,
                                                        col_type_map.get(column).map(|s| s.as_str()),
                                                    )
                                                };
                                                let cell_clicked = if !is_editing {
                                                    let r = ui.interact(
                                                        ui.max_rect(),
                                                        egui::Id::new(("pending_insert_cell", col_idx)),
                                                        egui::Sense::click(),
                                                    );
                                                    response.clicked() || r.clicked()
                                                } else {
                                                    response.clicked()
                                                };
                                                if !is_editing && cell_clicked {
                                                    pending_insert_switch = true;
                                                    let cell_value = pending_row
                                                        .get(column)
                                                        .cloned()
                                                        .unwrap_or(QueryCellValue::Null);
                                                    tab.editing_cell = Some(TableCellEditState {
                                                        target: TableEditTarget::PendingInsert,
                                                        column: column.clone(),
                                                        value: cell_value
                                                            .as_text()
                                                            .unwrap_or_default()
                                                            .to_string(),
                                                        is_null: cell_value.is_null(),
                                                        original_value: cell_value
                                                            .as_text()
                                                            .unwrap_or_default()
                                                            .to_string(),
                                                        original_is_null: cell_value.is_null(),
                                                        focus_requested: true,
                                                    });
                                                    ui.ctx().request_repaint();
                                                }
                                                if is_editing && response.changed() {
                                                    let edit =
                                                        tab.editing_cell.as_ref().expect("edit state");
                                                    pending_row.insert(
                                                        column.clone(),
                                                        if edit.is_null {
                                                            QueryCellValue::Null
                                                        } else {
                                                            QueryCellValue::Text(edit.value.clone())
                                                        },
                                                    );
                                                }
                                                if is_editing {
                                                    let multiline_esc = ui.data_mut(|d| d.remove_temp::<bool>(egui::Id::new("multiline_esc_cancel")).unwrap_or(false));
                                                    if multiline_esc {
                                                        tab.editing_cell = None;
                                                    }
                                                    let multiline_confirm = ui.data_mut(|d| {
                                                        let v = d.get_persisted::<bool>(egui::Id::new("multiline_confirm")).unwrap_or(false);
                                                        if v { d.insert_persisted(egui::Id::new("multiline_confirm"), false); }
                                                        v
                                                    });
                                                    let multiline_cell = tab.editing_cell.as_ref().map_or(false, |e| e.value.contains('\n'));
                                                    let enter_pressed = !multiline_cell && ui.ctx().input(|input| {
                                                        input.key_pressed(egui::Key::Enter)
                                                    });
                                                    if enter_pressed || multiline_confirm {
                                                        if let Some(edit) = tab.editing_cell.take() {
                                                            tab.committed_edit_this_frame = true;
                                                            pending_row.insert(
                                                                column.clone(),
                                                                if edit.is_null {
                                                                    QueryCellValue::Null
                                                                } else {
                                                                    QueryCellValue::Text(edit.value)
                                                                },
                                                            );
                                                        }
                                                    } else if response.lost_focus() {
                                                        let target = TableEditTarget::PendingInsert;
                                                        let still_mine = tab.editing_cell.as_ref()
                                                            .map_or(false, |e| e.target == target && e.column == *column);
                                                        if still_mine {
                                                            if let Some(edit) = tab.editing_cell.take() {
                                                                pending_row.insert(
                                                                    column.clone(),
                                                                    if edit.is_null {
                                                                        QueryCellValue::Null
                                                                    } else {
                                                                        QueryCellValue::Text(edit.value)
                                                                    },
                                                                );
                                                            }
                                                        }
                                                    }
                                                }
                                                response.context_menu(|ui| {
                                                    ctx_menu_style(ui);
                                                    if ui.button(tr!("保存新增")).clicked() {
                                                        action = TabUiAction::SavePendingInsertRow;
                                                        ui.close();
                                                    }
                                                    if ui.button(tr!("设置为空白字符串")).clicked() {
                                                        pending_row.insert(
                                                            column.clone(),
                                                            QueryCellValue::Text(String::new()),
                                                        );
                                                        if let Some(edit) = tab.editing_cell.as_mut() {
                                                            if edit.target
                                                                == TableEditTarget::PendingInsert
                                                                && edit.column == *column
                                                            {
                                                                edit.value.clear();
                                                                edit.is_null = false;
                                                                edit.focus_requested = true;
                                                            }
                                                        }
                                                        ui.close();
                                                    }
                                                    if ui.button(tr!("设置为 NULL")).clicked() {
                                                        pending_row.insert(
                                                            column.clone(),
                                                            QueryCellValue::Null,
                                                        );
                                                        if let Some(edit) = tab.editing_cell.as_mut() {
                                                            if edit.target
                                                                == TableEditTarget::PendingInsert
                                                                && edit.column == *column
                                                            {
                                                                edit.value.clear();
                                                                edit.is_null = true;
                                                                edit.focus_requested = true;
                                                            }
                                                        }
                                                        ui.close();
                                                    }
                                                    ui.separator();
                                                    if ui.button(tr!("取消新增")).clicked() {
                                                        should_cancel_pending_insert = true;
                                                        ui.close();
                                                    }
                                                });
                                            });
                                        }
                                        row_ui.col(|ui| {
                                            table_filler_body_cell(ui, &palette, fill, false);
                                        });
                                    }
                                }
                            });
                            if pending_insert_switch {
                                commit_current_edit_to_pending(tab);
                            }
                        });
                // 列拖拽释放、ESC 取消、绘制插入线
                    let esc_pressed = ctx.input(|input| input.key_pressed(egui::Key::Escape));
                    if esc_pressed {
                        tab.column_drag = None;
                    }
                    let column_drag_released = ctx.input(|input| {
                        input.pointer.button_released(egui::PointerButton::Primary)
                    });
                    if column_drag_released {
                        if let Some(drag) = tab.column_drag.take() {
                            if drag.source_index != drag.target_index {
                                // 直接基于 columns (display order) 计算最终顺序，
                                // 避免 target_index (columns 空间) 与
                                // column_order (可能缺 hidden 列) 索引不匹配
                                let col_name = &columns[drag.source_index];
                                let mut new_order = columns.clone();
                                new_order.remove(drag.source_index);
                                let insert_at = if drag.target_index > drag.source_index {
                                    (drag.target_index - 1).min(new_order.len())
                                } else {
                                    drag.target_index.min(new_order.len())
                                };
                                new_order.insert(insert_at, col_name.clone());
                                // 保留已在 column_order 中但当前 hidden 的列
                                for c in &tab.column_order {
                                    if !new_order.contains(c) {
                                        new_order.push(c.clone());
                                    }
                                }
                                tab.column_order = new_order;
                                tab.preview_column_widths.clear();
                            }
                        }
                    }
                    // 绘制拖拽插入线 + 幽灵列 + 原位置挖空（带动效）
                    if let Some(drag) = tab.column_drag.as_mut() {
                        let lerp: f32 = 0.45;
                        if drag.just_started {
                            drag.line_x = drag.line_x_target;
                            drag.ghost_x = drag.ghost_x_target;
                            drag.just_started = false;
                        } else {
                            drag.line_x += (drag.line_x_target - drag.line_x) * lerp;
                            drag.ghost_x += (drag.ghost_x_target - drag.ghost_x) * lerp;
                            ctx.request_repaint();
                        }

                        let hb = header_cell_rects.first().map(|r| r.bottom()).unwrap_or(0.0);
                        let ht = header_cell_rects.first().map(|r| r.top()).unwrap_or(0.0);

                        // 插入线
                        ui.painter().line_segment(
                            [egui::pos2(drag.line_x, ht), egui::pos2(drag.line_x, hb)],
                            egui::Stroke::new(2.0, palette.selection_bg),
                        );

                        if drag.source_index < header_cell_rects.len() {
                            let sr = header_cell_rects[drag.source_index];
                            let left = sr.left() + drag.ghost_x;
                            let w = sr.width();
                            let row_h = 28.0;
                            let row_count = tab.preview.as_ref().map(|p| p.rows.len()).unwrap_or(0);
                            let bb = hb + row_h * (row_count as f32).max(1.0);

                            // 原位置挖空（表头+数据区）
                            let orig_b = egui::Rect::from_min_max(egui::pos2(sr.left(), hb), egui::pos2(sr.right(), bb));
                            let orig_h = egui::Rect::from_min_max(egui::pos2(sr.left(), ht), egui::pos2(sr.right(), hb));
                            ui.painter().rect_filled(orig_b, 0.0, palette.card_bg.gamma_multiply(0.85));
                            ui.painter().rect_filled(orig_h, 0.0, palette.card_bg.gamma_multiply(0.85));
                            let ss = egui::Stroke::new(1.0, palette.weak_text.gamma_multiply(0.5));
                            for r in &[orig_b, orig_h] {
                                let d = egui::vec2(10.0, 0.0);
                                ui.painter().line_segment([r.left_top(), r.left_top() + d], ss);
                                ui.painter().line_segment([r.right_top() - d, r.right_top()], ss);
                                ui.painter().line_segment([r.left_bottom(), r.left_bottom() + d], ss);
                                ui.painter().line_segment([r.right_bottom() - d, r.right_bottom()], ss);
                            }

                            // 幽灵列（表头+数据区）+ 数据文本（带裁剪）
                            let clip = egui::Rect::from_min_max(
                                egui::pos2(left, ht),
                                egui::pos2(left + w, ui.clip_rect().bottom()),
                            );
                            ui.painter().rect_filled(clip, 0.0, palette.selection_bg.gamma_multiply(0.12));
                            // 幽灵列表头名称（放在表头行顶部）
                            let header_text_color = palette.selection_text;
                            let text_w = (w - 16.0).max(0.0);
                            paint_text_truncated(
                                ui,
                                egui::pos2(left + 8.0, ht + 8.0),
                                &columns[drag.source_index],
                                egui::FontId::proportional(12.5),
                                header_text_color,
                                text_w,
                            );
                            // 数据文本
                            let cn = &columns[drag.source_index];
                            let fid = egui::FontId::monospace(12.0);
                            let tc = palette.text;
                            let data_w = (w - 8.0).max(0.0);
                            if let Some(preview) = tab.preview.as_ref() {
                                for (i, row) in preview.rows.iter().enumerate() {
                                    let y = hb + row_h * (i as f32) + 8.0;
                                    if y > bb { break; }
                                    if let Some(cell) = row.get(cn) {
                                        paint_text_truncated(
                                            ui,
                                            egui::pos2(left + 4.0, y),
                                            &query_cell_display_text(cell, false, None).text,
                                            fid.clone(),
                                            tc,
                                            data_w,
                                        );
                                    }
                                }
                            }
                        }
                    }
                    // 垂直自动滚动：直接修改内部 ScrollArea state
                    if tab.cell_selection_auto_scroll_y != 0.0 {
                        let frame_dt = ctx.input(|i| i.stable_dt).max(0.001);
                        let scroll_delta_y = tab.cell_selection_auto_scroll_y * frame_dt;
                        let max_y = (body_output.content_size.y - body_output.inner_rect.height()).max(0.0);
                        body_output.state.offset.y = (body_output.state.offset.y + scroll_delta_y).clamp(0.0, max_y);
                        body_output.state.store(ui.ctx(), body_output.id);
                        ctx.request_repaint();
                    }
                });
            // 水平自动滚动（post-show + clamp 防抖动）
            if auto_scroll_x != 0.0 || column_drag_scroll_x != 0.0 {
                let max_x = (sa_editable.content_size.x - sa_editable.inner_rect.width()).max(0.0);
                sa_editable.state.offset.x = (sa_editable.state.offset.x + (auto_scroll_x + column_drag_scroll_x) * frame_dt).min(max_x).max(0.0);
                sa_editable.state.store(ui.ctx(), sa_editable.id);
                ui.ctx().request_repaint();
            }
            // 矩形选区拖拽自动滚动速度计算 (数据页)
            {
                let scroll_visible_rect = sa_editable.inner_rect;
                let pointer_down = ui.input(|i| i.pointer.any_down());
                let pointer_pos = ui.input(|i| i.pointer.latest_pos());
                if tab.cell_selection_drag_started && tab.cell_selection_anchor.is_some() && pointer_down && !tab.cell_selection_typing && tab.column_resize_drag.is_none() {
                    if let Some(pos) = pointer_pos {
                        let bottom_edge = (scroll_visible_rect.bottom() - edge_width).max(scroll_visible_rect.top());
                        let top_edge = (scroll_visible_rect.top() + edge_width).min(scroll_visible_rect.bottom());
                        let pos_y = pos.y;
                        if pos_y > bottom_edge {
                            let t = ((pos_y - bottom_edge) / edge_width).clamp(0.0, 1.0);
                            tab.cell_selection_auto_scroll_y = t * speed_max;
                        } else if pos_y < top_edge {
                            let t = ((top_edge - pos_y) / edge_width).clamp(0.0, 1.0);
                            tab.cell_selection_auto_scroll_y = -t * speed_max;
                        } else {
                            tab.cell_selection_auto_scroll_y = 0.0;
                        }
                    } else {
                        tab.cell_selection_auto_scroll_y = 0.0;
                    }
                } else {
                    tab.cell_selection_auto_scroll_y = 0.0;
                }
            }
        });

    if let Some((column, choice)) = selected_sort {
        match choice {
            TableHeaderSortChoice::Clear => {
                clear_table_sort_state(&mut tab.preview_sort);
            }
            TableHeaderSortChoice::Ascending | TableHeaderSortChoice::Descending => {
                set_table_sort_state(
                    &mut tab.preview_sort,
                    &column,
                    matches!(choice, TableHeaderSortChoice::Descending),
                );
            }
        }
        tab.current_page = 0;
        tab.mongo_page_cursors.clear();
        return TabUiAction::RefreshActiveTable {
            reload_definition: false,
        };
    }
    if should_cancel_pending_insert {
        tab.pending_insert_row = None;
        tab.editing_cell = None;
    }
    // 点击表格区域外（工具栏/筛选排序面板/编辑器等）→ 清除该表选中
    //（选中行/列/矩形选区；编辑中的单元格与未保存改动不属于“选中”，保留）
    let click_outside_table = ui.input(|i| {
        i.pointer.button_clicked(egui::PointerButton::Primary)
            && i.pointer
                .latest_pos()
                .is_some_and(|p| !table_region.contains(p))
    });
    if click_outside_table {
        tab.selected_preview_row = None;
        tab.selected_preview_rows.clear();
        tab.selection_anchor_row = None;
        tab.selected_columns.clear();
        tab.column_selection_anchor = None;
        clear_table_cell_selection(tab);
    }
    action
}

pub(super) fn render_table_body_interactive_cell(
    ui: &mut egui::Ui,
    palette: &MacUiPalette,
    fill: Color32,
    value: &QueryCellValue,
    weak: bool,
    selected: bool,
    column_selected: bool,
    search_highlight: bool,
    is_current_match: bool,
    keyword: &str,
    selectable: bool,
    in_selection: bool,
    is_endpoint: bool,
    selection_typing: bool,
    selection_input: &str,
    selection_is_null: bool,
    column_type: Option<&str>,
) -> (egui::Response, bool, egui::Rect) {
    let display = query_cell_display_text(value, weak, column_type);
    let display_color = display.color(palette);
    let rect = ui.max_rect();
    // 选区高亮（优先级高于列选中）
    let fill = if in_selection && selection_typing {
        blend_color(fill, palette.selection_bg, 0.35)
    } else if in_selection {
        blend_color(palette.selection_bg, fill, 0.18)
    } else if column_selected {
        blend_color(palette.selection_bg, fill, 0.18)
    } else if search_highlight {
        blend_color(fill, palette.selection_bg, 0.18)
    } else {
        fill
    };
    let sense = if selectable { egui::Sense::click_and_drag() } else { egui::Sense::click() };
    let response = ui.allocate_rect(rect, sense);
    ui.painter()
        .rect_filled(table_cell_fill_rect(rect, selected), 0.0, fill);
    if is_current_match {
        ui.painter().rect_stroke(
            rect,
            0.0,
            Stroke::new(2.0, palette.selection_text),
            egui::StrokeKind::Inside,
        );
    }
    let (vertical_grid, horizontal_grid) = table_grid_colors(palette, fill, selected);
    paint_table_grid_lines(
        ui,
        rect,
        vertical_grid,
        horizontal_grid,
    );
    let clipped_rect = table_cell_content_rect(rect);
    let font_id = FontId::new(
        if display.monospace { palette.fonts.mono } else { palette.fonts.base },
        if display.monospace { FontFamily::Monospace } else { FontFamily::Proportional },
    );
    let _text_is_truncated = false; // 预览功能已禁用
    if !keyword.is_empty() && search_highlight {
        let halign = match display.align {
            TableCellAlign::Left => egui::Align::LEFT,
            TableCellAlign::Center => egui::Align::Center,
            TableCellAlign::Right => egui::Align::RIGHT,
        };
        let job = highlight_search_text(
            &display.text,
            keyword,
            font_id,
            display_color,
            clipped_rect.width(),
            halign,
            palette.sidebar_search_match_fg,
        );
        let galley = ui.painter().layout_job(job);
        let pos = match display.align {
            TableCellAlign::Left => egui::pos2(clipped_rect.left(), rect.center().y - galley.size().y * 0.5),
            TableCellAlign::Center => egui::pos2(clipped_rect.center().x - galley.size().x * 0.5, rect.center().y - galley.size().y * 0.5),
            TableCellAlign::Right => egui::pos2(clipped_rect.right() - galley.size().x, rect.center().y - galley.size().y * 0.5),
        };
        ui.painter().with_clip_rect(clipped_rect).galley(pos, galley, Color32::TRANSPARENT);
    } else if !(in_selection && selection_typing) {
        ui.painter().with_clip_rect(clipped_rect).text(
            match display.align {
                TableCellAlign::Left => egui::pos2(clipped_rect.left(), rect.center().y),
                TableCellAlign::Center => clipped_rect.center(),
                TableCellAlign::Right => egui::pos2(clipped_rect.right(), rect.center().y),
            },
            match display.align {
                TableCellAlign::Left => Align2::LEFT_CENTER,
                TableCellAlign::Center => Align2::CENTER_CENTER,
                TableCellAlign::Right => Align2::RIGHT_CENTER,
            },
            &display.text,
            font_id,
            display_color,
        );
    }
    // 选区预览文本（非终点单元格，正在输入时）
    if in_selection && selection_typing && !is_endpoint {
        let preview_text = if selection_is_null {
            "(NULL)"
        } else if !selection_input.is_empty() {
            selection_input
        } else {
            ""
        };
        if !preview_text.is_empty() {
            let font_id = FontId::new(palette.fonts.base, FontFamily::Proportional);
            let color = if selection_is_null {
                palette.null_preview
            } else {
                display_color
            };
            ui.painter().with_clip_rect(clipped_rect).text(
                egui::pos2(clipped_rect.left(), rect.center().y),
                Align2::LEFT_CENTER,
                preview_text,
                font_id,
                color,
            );
        }
    }
    /* 预览功能已禁用
    // hover 弹出完整内容浮层（鼠标移入浮层后保持显示）
    let hover_text = if text_is_truncated {
        match value {
            QueryCellValue::Null => "(NULL)".to_string(),
            QueryCellValue::Text(text) => text.clone(),
            _ => String::new(),
        }
    } else {
        String::new()
    };
    let preview_data_key = egui::Id::new(("active_preview", response.id));
    let was_preview_active = text_is_truncated
        && ui.data_mut(|d| d.get_temp::<bool>(preview_data_key).unwrap_or(false));
    let cell_hovered = response.hovered();
    // 浮层覆盖的区域（单元格下方紧贴）
    let preview_rect = egui::Rect::from_min_size(
        egui::pos2(rect.left(), rect.bottom()),
        egui::vec2(rect.width().max(200.0), 150.0),
    );
    let pointer_pos = ui.ctx().pointer_latest_pos().unwrap_or(egui::Pos2::ZERO);
    let pointer_in_preview_area = rect.contains(pointer_pos) || preview_rect.contains(pointer_pos);
    let show_preview = text_is_truncated && (cell_hovered || (was_preview_active && pointer_in_preview_area));
    if show_preview {
        egui::Area::new(egui::Id::new(("cell_hover_preview", response.id)))
            .fixed_pos(egui::pos2(rect.left(), rect.bottom()))
            .order(egui::Order::Foreground)
            .show(ui.ctx(), |ui| {
                let width = rect.width().max(200.0);
                ui.set_min_width(width);
                ui.set_max_height(150.0);
                egui::Frame::new()
                    .fill(palette.workspace_bg)
                    .stroke(Stroke::new(1.0, palette.selection_stroke))
                    .inner_margin(egui::Margin::symmetric(6, 4))
                    .corner_radius(4.0)
                    .show(ui, |ui| {
                        ui.set_min_width(width);
                        egui::ScrollArea::vertical()
                            .max_height(150.0)
                            .show(ui, |ui| {
                                ui.label(
                                    RichText::new(&hover_text)
                                        .size(palette.fonts.base)
                                        .color(palette.text),
                                );
                            });
                    });
            });
        ui.data_mut(|d| d.insert_temp(preview_data_key, true));
    } else if was_preview_active {
        ui.data_mut(|d| d.remove_temp::<bool>(preview_data_key));
    }
    */
    let cell_hovered = false; // 预览功能已禁用
    // 数据单元格默认不显示 I 型文本光标（拖拽是框选，不是选字）
    (response, cell_hovered, rect)
}

pub(super) fn render_table_editor_cell(
    ui: &mut egui::Ui,
    palette: &MacUiPalette,
    fill: Color32,
    edit: &mut TableCellEditState,
    pending_insert: bool,
    selected: bool,
) -> egui::Response {
    let editor_fill = table_active_cell_fill(palette, fill, pending_insert, selected);
    ui.painter()
        .rect_filled(table_cell_fill_rect(ui.max_rect(), selected), 0.0, editor_fill);
    let outer_rect = ui.max_rect();

    if edit.value.contains('\n') || edit.value.len() > MAX_DISPLAY_TEXT_LEN {
        // 多行或长文本：单元格内显示首行预览，下方浮层显示完整编辑器（带 ScrollArea 防卡顿）
        let first_line = edit.value.split('\n').next().unwrap_or("");
        let preview_text = if first_line.len() > MAX_DISPLAY_TEXT_LEN {
            &first_line[..first_line.char_indices().nth(MAX_DISPLAY_TEXT_LEN).map_or(first_line.len(), |(i, _)| i)]
        } else {
            first_line
        };
        let preview_response = ui.put(
            outer_rect,
            egui::Label::new(RichText::new(preview_text).size(palette.fonts.base).color(palette.weak_text)),
        );
        let pos = egui::pos2(outer_rect.left(), outer_rect.bottom());
        let width = outer_rect.width().max(200.0);
        let area_resp = egui::Area::new(egui::Id::new("multiline_editor"))
            .fixed_pos(pos)
            .order(egui::Order::Foreground)
            .show(ui.ctx(), |ui| {
                // 在 TextEdit 处理之前消费 ESC，通过 data 标记通知外层取消编辑
                if ui.ctx().input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
                    ui.data_mut(|d| d.insert_temp(egui::Id::new("multiline_esc_cancel"), true));
                }
                ui.set_min_width(width);
                ui.set_max_height(150.0);
                egui::Frame::new()
                    .fill(palette.workspace_bg)
                    .stroke(Stroke::new(1.0, palette.selection_stroke))
                    .inner_margin(egui::Margin::symmetric(4, 1))
                    .corner_radius(4.0)
                    .show(ui, |ui| {
                        ui.set_min_width(width);
                        egui::ScrollArea::vertical()
                            .max_height(150.0)
                            .show(ui, |ui| {
                                let text_edit_id = ui.make_persistent_id("multiline_editor_text");
                                let te = TextEdit::multiline(&mut edit.value)
                                    .frame(false)
                                    .margin(egui::Margin::symmetric(4, 1))
                                    .desired_width(ui.available_width().max(24.0))
                                    .id(text_edit_id);
                                let mut resp = te.show(ui);
                                if edit.focus_requested {
                                    ui.ctx().memory_mut(|m| m.request_focus(text_edit_id));
                                    let c = egui::text::CCursor::new(edit.value.chars().count());
                                    resp.state.cursor.set_char_range(Some(egui::text::CCursorRange::one(c)));
                                    resp.state.store(ui.ctx(), text_edit_id);
                                    edit.focus_requested = false;
                                }
                                if resp.response.changed() {
                                    edit.is_null = false;
                                }
                            });
                        ui.horizontal(|ui| {
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                let confirm_style = ButtonStyle {
                                    fill: palette.primary_button_bg,
                                    text: palette.primary_button_text,
                                    stroke: Stroke::new(1.0, palette.primary_button_stroke),
                                    font_size: palette.fonts.sm,
                                    min_width: 0.0,
                                    min_height: 22.0,
                                    corner_radius: palette.radius_sm,
                                };
                                let cancel_style = ButtonStyle {
                                    fill: Color32::TRANSPARENT,
                                    text: palette.weak_text,
                                    stroke: Stroke::new(1.0, palette.soft_border),
                                    font_size: palette.fonts.sm,
                                    min_width: 0.0,
                                    min_height: 22.0,
                                    corner_radius: palette.radius_sm,
                                };
                                if mini_button(ui, tr!("确认"), confirm_style).clicked() {
                                    ui.data_mut(|d| d.insert_persisted(egui::Id::new("multiline_confirm"), true));
                                }
                                if mini_button(ui, tr!("取消"), cancel_style).clicked() {
                                    ui.data_mut(|d| d.insert_temp(egui::Id::new("multiline_esc_cancel"), true));
                                }
                            });
                        });
                    });
            });
        // 点击浮层外部区域时取消多行编辑
        let editor_rect = area_resp.response.rect;
        let clicked_outside = ui.ctx().input(|i| {
            i.pointer.any_click()
                && i.pointer
                    .interact_pos()
                    .map_or(false, |pos| !editor_rect.contains(pos))
        });
        if clicked_outside {
            ui.data_mut(|d| d.insert_temp(egui::Id::new("multiline_esc_cancel"), true));
        }
        return preview_response.on_hover_cursor(egui::CursorIcon::Text);
    }

    let mut inner = egui::Frame::new()
        .fill(Color32::TRANSPARENT)
        .stroke(Stroke::new(1.0, palette.selection_stroke))
        .inner_margin(egui::Margin::ZERO)
        .show(ui, |ui| {
            ui.set_min_height(28.0);
            TextEdit::singleline(&mut edit.value)
                .frame(false)
                .margin(egui::Margin::symmetric(4, 1))
                .desired_width(ui.available_width().max(24.0))
                .show(ui)
        });
    if inner.inner.response.changed() {
        edit.is_null = false;
    }
    if edit.focus_requested {
        inner.inner.response.request_focus();
        let cursor = egui::text::CCursor::new(edit.value.chars().count());
        inner
            .inner
            .state
            .cursor
            .set_char_range(Some(egui::text::CCursorRange::one(cursor)));
        inner.inner.state.store(ui.ctx(), inner.inner.response.id);
        if matches!(edit.target, TableEditTarget::PendingInsert) {
            ui.scroll_to_rect(outer_rect, Some(egui::Align::Center));
        }
        edit.focus_requested = false;
    }
    let (vertical_grid, horizontal_grid) = if pending_insert {
        (
            subtle_grid_color(blend_color(palette.selection_stroke, fill, 0.54), 56),
            subtle_grid_color(blend_color(palette.selection_stroke, fill, 0.44), 78),
        )
    } else {
        table_grid_colors(palette, editor_fill, selected)
    };
    paint_table_grid_lines(ui, inner.response.rect, vertical_grid, horizontal_grid);
    inner.inner.response.on_hover_cursor(egui::CursorIcon::Text)
}

pub(super) fn table_row_fill(
    palette: &MacUiPalette,
    _row_index: usize,
    selected: bool,
    pending_insert: bool,
) -> Color32 {
    let base_fill = palette.card_bg;
    if pending_insert {
        return Color32::from_rgba_premultiplied(
            palette.search_bg.r(),
            palette.search_bg.g(),
            palette.search_bg.b(),
            250,
        );
    }
    if selected {
        return blend_color(palette.selection_bg, base_fill, 0.18);
    }
    base_fill
}

pub(super) fn table_row_is_selected(tab: &TableTabState, row_index: usize) -> bool {
    tab.selected_preview_rows.contains(&row_index)
        || tab.selected_preview_row == Some(row_index)
}

pub(super) fn normalize_preview_selection(tab: &mut TableTabState) {
    if let Some(row_index) = tab.selected_preview_row {
        tab.selected_preview_rows.insert(row_index);
    }
    if tab.selected_preview_rows.is_empty() {
        tab.selected_preview_row = None;
        tab.selection_anchor_row = None;
        return;
    }
    if tab
        .selected_preview_row
        .is_none_or(|row_index| !tab.selected_preview_rows.contains(&row_index))
    {
        tab.selected_preview_row = tab.selected_preview_rows.iter().next_back().copied();
    }
    if tab.selection_anchor_row.is_none() {
        tab.selection_anchor_row = tab.selected_preview_row;
    }
}

pub(super) fn set_single_preview_selection(tab: &mut TableTabState, row_index: usize) {
    tab.selected_preview_rows.clear();
    tab.selected_preview_rows.insert(row_index);
    tab.selected_preview_row = Some(row_index);
    tab.selection_anchor_row = Some(row_index);
}

/// 全选/取消全选数据页所有行（选中行数 == 总行数时视为已全选，切换为清除）
pub(super) fn select_all_preview_rows(tab: &mut TableTabState, row_count: usize) {
    if tab.selected_preview_rows.len() == row_count {
        tab.selected_preview_rows.clear();
        tab.selected_preview_row = None;
        tab.selection_anchor_row = None;
    } else {
        tab.selected_preview_rows.clear();
        for i in 0..row_count {
            tab.selected_preview_rows.insert(i);
        }
        tab.selected_preview_row = row_count.checked_sub(1);
        tab.selection_anchor_row = Some(0);
    }
    normalize_preview_selection(tab);
}

pub(super) fn toggle_preview_selection(tab: &mut TableTabState, row_index: usize) {
    if !tab.selected_preview_rows.remove(&row_index) {
        tab.selected_preview_rows.insert(row_index);
    }
    tab.selected_preview_row = if tab.selected_preview_rows.contains(&row_index) {
        Some(row_index)
    } else {
        tab.selected_preview_rows.iter().next_back().copied()
    };
    tab.selection_anchor_row = Some(row_index);
    normalize_preview_selection(tab);
}

pub(super) fn extend_preview_selection(tab: &mut TableTabState, row_index: usize) {
    let anchor = tab
        .selection_anchor_row
        .or(tab.selected_preview_row)
        .unwrap_or(row_index);
    tab.selected_preview_rows.clear();
    for index in anchor.min(row_index)..=anchor.max(row_index) {
        tab.selected_preview_rows.insert(index);
    }
    tab.selected_preview_row = Some(row_index);
    tab.selection_anchor_row = Some(anchor);
    normalize_preview_selection(tab);
}

pub(super) fn preview_selected_row_indices(tab: &TableTabState, fallback_row_index: usize) -> Vec<usize> {
    if tab.selected_preview_rows.is_empty() {
        vec![tab.selected_preview_row.unwrap_or(fallback_row_index)]
    } else {
        tab.selected_preview_rows.iter().copied().collect()
    }
}

pub(super) fn query_row_is_selected(rows: &BTreeSet<usize>, row: &Option<usize>, row_index: usize) -> bool {
    rows.contains(&row_index) || *row == Some(row_index)
}

pub(super) fn set_single_query_selection(
    selected_rows: &mut BTreeSet<usize>,
    selected_row: &mut Option<usize>,
    anchor: &mut Option<usize>,
    row_index: usize,
) {
    selected_rows.clear();
    selected_rows.insert(row_index);
    *selected_row = Some(row_index);
    *anchor = Some(row_index);
}

pub(super) fn toggle_query_selection(
    selected_rows: &mut BTreeSet<usize>,
    selected_row: &mut Option<usize>,
    anchor: &mut Option<usize>,
    row_index: usize,
) {
    if !selected_rows.remove(&row_index) {
        selected_rows.insert(row_index);
    }
    *selected_row = if selected_rows.contains(&row_index) {
        Some(row_index)
    } else {
        selected_rows.iter().next_back().copied()
    };
    *anchor = Some(row_index);
    normalize_query_selection(selected_rows, selected_row, anchor);
}

pub(super) fn extend_query_selection(
    selected_rows: &mut BTreeSet<usize>,
    selected_row: &mut Option<usize>,
    anchor: &Option<usize>,
    row_index: usize,
) {
    let a = anchor.or(*selected_row).unwrap_or(row_index);
    selected_rows.clear();
    for index in a.min(row_index)..=a.max(row_index) {
        selected_rows.insert(index);
    }
    *selected_row = Some(row_index);
}

pub(super) fn normalize_query_selection(
    selected_rows: &mut BTreeSet<usize>,
    selected_row: &mut Option<usize>,
    anchor: &mut Option<usize>,
) {
    if let Some(row_index) = *selected_row {
        selected_rows.insert(row_index);
    }
    if selected_rows.is_empty() {
        *selected_row = None;
        *anchor = None;
        return;
    }
    if selected_row.is_none_or(|r| !selected_rows.contains(&r)) {
        *selected_row = selected_rows.iter().next_back().copied();
    }
    if anchor.is_none() {
        *anchor = *selected_row;
    }
}

pub(super) fn set_single_column_selection(
    selected_columns: &mut BTreeSet<usize>,
    anchor: &mut Option<usize>,
    col_idx: usize,
) {
    selected_columns.clear();
    selected_columns.insert(col_idx);
    *anchor = Some(col_idx);
}

pub(super) fn toggle_column_selection(
    selected_columns: &mut BTreeSet<usize>,
    anchor: &mut Option<usize>,
    col_idx: usize,
) {
    if !selected_columns.remove(&col_idx) {
        selected_columns.insert(col_idx);
    }
    *anchor = Some(col_idx);
}

pub(super) fn extend_column_selection(
    selected_columns: &mut BTreeSet<usize>,
    anchor: &Option<usize>,
    col_idx: usize,
) {
    let a = anchor.unwrap_or(col_idx);
    selected_columns.clear();
    for index in a.min(col_idx)..=a.max(col_idx) {
        selected_columns.insert(index);
    }
}

/// 全选/取消全选查询结果页所有行（选中行数 == 总行数时视为已全选，切换为清除）
pub(super) fn select_all_query_rows(
    selected_rows: &mut BTreeSet<usize>,
    selected_row: &mut Option<usize>,
    anchor: &mut Option<usize>,
    row_count: usize,
) {
    if selected_rows.len() == row_count {
        selected_rows.clear();
        *selected_row = None;
        *anchor = None;
    } else {
        selected_rows.clear();
        for i in 0..row_count {
            selected_rows.insert(i);
        }
        *selected_row = row_count.checked_sub(1);
        *anchor = Some(0);
    }
    normalize_query_selection(selected_rows, selected_row, anchor);
}

pub(super) fn query_selected_row_indices(
    selected_rows: &BTreeSet<usize>,
    selected_row: &Option<usize>,
    fallback: usize,
) -> Vec<usize> {
    if selected_rows.is_empty() {
        vec![selected_row.unwrap_or(fallback)]
    } else {
        selected_rows.iter().copied().collect()
    }
}

pub(super) fn table_editable_columns(tab: &TableTabState) -> Vec<String> {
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

pub(super) fn table_visible_columns(tab: &TableTabState) -> Vec<String> {
    let all = table_editable_columns(tab);
    if tab.column_order.is_empty() {
        return all.into_iter().filter(|c| !tab.hidden_columns.contains(c)).collect();
    }
    let all_set: BTreeSet<&String> = all.iter().collect();
    let mut result: Vec<String> = tab
        .column_order
        .iter()
        .filter(|c| all_set.contains(c) && !tab.hidden_columns.contains(*c))
        .cloned()
        .collect();
    // Append any new columns not yet in column_order
    for col in &all {
        if !tab.column_order.contains(col) && !tab.hidden_columns.contains(col) {
            result.push(col.clone());
        }
    }
    result
}

pub(super) fn create_empty_insert_row(columns: &[String]) -> BTreeMap<String, QueryCellValue> {
    columns
        .iter()
        .cloned()
        .map(|column| (column, QueryCellValue::Null))
        .collect()
}

pub(super) fn table_active_cell_fill(
    palette: &MacUiPalette,
    base_fill: Color32,
    pending_insert: bool,
    selected: bool,
) -> Color32 {
    if pending_insert {
        Color32::from_rgba_premultiplied(
            palette.selection_bg.r(),
            palette.selection_bg.g(),
            palette.selection_bg.b(),
            110,
        )
    } else if selected {
        blend_color(palette.selection_bg, base_fill, 0.25)
    } else {
        blend_color(palette.selection_bg, base_fill, 0.18)
    }
}

pub(super) fn table_grid_colors(
    palette: &MacUiPalette,
    fill: Color32,
    selected: bool,
) -> (Color32, Color32) {
    if selected {
        (
            Color32::TRANSPARENT,
            subtle_grid_color(blend_color(palette.selection_stroke, fill, 0.84), 72),
        )
    } else {
        (
            Color32::TRANSPARENT,
            subtle_grid_color(palette.table_grid, 30),
        )
    }
}

pub(super) fn table_cell_fill_rect(rect: egui::Rect, selected: bool) -> egui::Rect {
    if selected {
        rect.expand2(Vec2::new(1.0, 0.0))
    } else {
        rect
    }
}

pub(super) fn table_cell_content_rect(rect: egui::Rect) -> egui::Rect {
    rect.shrink2(Vec2::new(4.0, 1.0))
}




pub(super) fn table_header_cell(
    ui: &mut egui::Ui,
    palette: &MacUiPalette,
    text: &str,
    sortable: bool,
    sort_state: Option<bool>,
    selected: bool,
    dragged: bool,
    _column_data_type: Option<&str>,
    has_column_values: bool,
    on_update_current_timestamp: bool,
) -> (Option<TableHeaderSortChoice>, bool, bool, Option<TableHeaderCopyAction>) {
    let mut sort_choice = None;
    let mut copy_action = None;
    let header_bg = if dragged {
        // 被拖拽列：背景降低不透明度，营造"抬起"效果
        let base = if selected {
            blend_color(palette.card_bg, palette.selection_bg, 0.35)
        } else {
            palette.card_bg
        };
        blend_color(base, Color32::TRANSPARENT, 0.5)
    } else if selected {
        blend_color(palette.card_bg, palette.selection_bg, 0.35)
    } else {
        palette.card_bg
    };
    let rect = ui.max_rect();
    ui.painter().rect_filled(rect, 0.0, header_bg);
    let content_rect = rect.shrink2(egui::vec2(8.0, 5.0));
    ui.scope_builder(egui::UiBuilder::new().max_rect(content_rect), |ui| {
        ui.set_min_height(28.0);
        ui.with_layout(
            egui::Layout::top_down(egui::Align::Center)
                .with_cross_align(egui::Align::Min),
            |ui| {
                ui.set_min_size(egui::vec2(content_rect.width().max(20.0), content_rect.height()));
                let label_text = match sort_state {
                    Some(false) => RichText::new(format!("{} ▲", text))
                        .size(palette.fonts.md)
                        .color(palette.selection_text)
                        .strong(),
                    Some(true) => RichText::new(format!("{} ▼", text))
                        .size(palette.fonts.md)
                        .color(palette.selection_text)
                        .strong(),
                    None => RichText::new(text)
                        .size(palette.fonts.md)
                        .color(palette.text)
                        .strong(),
                };
                ui.add(
                    egui::Label::new(label_text)
                        .selectable(false)
                        .truncate(),
                );
                // 更新时刷新标记
                if on_update_current_timestamp {
                    ui.add(
                        egui::Label::new(
                            RichText::new(tr!("ON UPDATE"))
                                .size(palette.fonts.xs)
                                .color(palette.weak_text),
                        )
                        .selectable(false),
                    );
                }
            },
        );
    });
    let mut column_clicked = false;
    let cell_rect = rect;
    let cell_response = ui.interact(
        cell_rect,
        ui.next_auto_id(),
        egui::Sense::click_and_drag(),
    );
    if cell_response.clicked() {
        column_clicked = true;
    }
    cell_response.context_menu(|ui| {
        ctx_menu_style(ui);
        ui.set_min_width(120.0);
        if ui.button(tr!("📋 复制字段名")).clicked() {
            ui.ctx().copy_text(text.to_string());
            ui.close();
        }
        if has_column_values {
            ctx_menu_button(ui, tr!("复制整列为"), |ui| {
                if ui.button(tr!("复制列值")).clicked() {
                    copy_action = Some(TableHeaderCopyAction::CopyData);
                    ui.close();
                }
                if ui.button(tr!("复制为 IN 子句")).clicked() {
                    copy_action = Some(TableHeaderCopyAction::CopyAsInCondition);
                    ui.close();
                }
            });
        }
        if sortable {
            ui.separator();
            if ui
                .selectable_label(sort_state == Some(false), tr!("▲ 升序"))
                .clicked()
            {
                sort_choice = Some(TableHeaderSortChoice::Ascending);
                ui.close();
            }
            if ui
                .selectable_label(sort_state == Some(true), tr!("▼ 降序"))
                .clicked()
            {
                sort_choice = Some(TableHeaderSortChoice::Descending);
                ui.close();
            }
            if sort_state.is_some() {
                ui.separator();
                if ui.selectable_label(false, tr!("清除排序")).clicked() {
                    sort_choice = Some(TableHeaderSortChoice::Clear);
                    ui.close();
                }
            }
        }
    });
    paint_table_grid_lines(
        ui,
        rect,
        Color32::TRANSPARENT,
        subtle_grid_color(palette.table_grid, 30),
    );
    (sort_choice, column_clicked, cell_response.dragged(), copy_action)
}

pub(super) fn table_filler_header_cell(ui: &mut egui::Ui, palette: &MacUiPalette) {
    let rect = ui.max_rect();
    ui.painter().rect_filled(rect, 0.0, palette.card_bg);
    paint_table_grid_lines(
        ui,
        rect,
        Color32::TRANSPARENT,
        subtle_grid_color(palette.table_grid, 30),
    );
    let _ = ui.allocate_rect(rect, egui::Sense::hover());
}

pub(super) fn table_filler_body_cell(
    ui: &mut egui::Ui,
    palette: &MacUiPalette,
    fill: Color32,
    selected: bool,
) {
    let rect = ui.max_rect();
    ui.painter()
        .rect_filled(table_cell_fill_rect(rect, selected), 0.0, fill);
    let (vertical_grid, horizontal_grid) = table_grid_colors(palette, fill, selected);
    paint_table_grid_lines(ui, rect, vertical_grid, horizontal_grid);
    let _ = ui.allocate_rect(rect, egui::Sense::hover());
}

pub(super) fn table_body_cell(
    ui: &mut egui::Ui,
    palette: &MacUiPalette,
    fill: Color32,
    value: &QueryCellValue,
    weak: bool,
    column_selected: bool,
    search_highlight: bool,
    is_current_match: bool,
    keyword: &str,
) {
    let display = query_cell_display_text(value, weak, None);
    let display_color = display.color(palette);
    let rect = ui.max_rect();
    let fill = if column_selected {
        blend_color(fill, palette.selection_bg, 0.12)
    } else if search_highlight {
        blend_color(fill, palette.selection_bg, 0.18)
    } else {
        fill
    };
    ui.painter().rect_filled(rect, 0.0, fill);
    if is_current_match {
        ui.painter().rect_stroke(
            rect,
            0.0,
            Stroke::new(2.0, palette.selection_text),
            egui::StrokeKind::Inside,
        );
    }
    paint_table_grid_lines(
        ui,
        rect,
        Color32::TRANSPARENT,
        subtle_grid_color(palette.table_grid, 30),
    );
    let clipped_rect = table_cell_content_rect(rect);
    let font_id = FontId::new(
        if display.monospace { palette.fonts.mono } else { palette.fonts.base },
        if display.monospace { FontFamily::Monospace } else { FontFamily::Proportional },
    );
    // 提前计算文本是否被截断（font_id 渲染后会被 move）
    let _text_is_truncated = false; // 预览功能已禁用
    if !keyword.is_empty() && search_highlight {
        let halign = match display.align {
            TableCellAlign::Left => egui::Align::LEFT,
            TableCellAlign::Center => egui::Align::Center,
            TableCellAlign::Right => egui::Align::RIGHT,
        };
        let job = highlight_search_text(
            &display.text,
            keyword,
            font_id,
            display_color,
            clipped_rect.width(),
            halign,
            palette.sidebar_search_match_fg,
        );
        let galley = ui.painter().layout_job(job);
        let pos = match display.align {
            TableCellAlign::Left => egui::pos2(clipped_rect.left(), rect.center().y - galley.size().y * 0.5),
            TableCellAlign::Center => egui::pos2(clipped_rect.center().x - galley.size().x * 0.5, rect.center().y - galley.size().y * 0.5),
            TableCellAlign::Right => egui::pos2(clipped_rect.right() - galley.size().x, rect.center().y - galley.size().y * 0.5),
        };
        ui.painter().with_clip_rect(clipped_rect).galley(pos, galley, Color32::TRANSPARENT);
    } else {
        ui.painter().with_clip_rect(clipped_rect).text(
            match display.align {
                TableCellAlign::Left => egui::pos2(clipped_rect.left(), rect.center().y),
                TableCellAlign::Center => clipped_rect.center(),
                TableCellAlign::Right => egui::pos2(clipped_rect.right(), rect.center().y),
            },
            match display.align {
                TableCellAlign::Left => Align2::LEFT_CENTER,
                TableCellAlign::Center => Align2::CENTER_CENTER,
                TableCellAlign::Right => Align2::RIGHT_CENTER,
            },
            &display.text,
            font_id,
            display_color,
        );
    }
    /* 预览功能已禁用
    // hover 弹出完整内容浮层（鼠标移入浮层后保持显示）
    let response = ui.allocate_rect(rect, egui::Sense::hover());
    let hover_text = if text_is_truncated {
        match value {
            QueryCellValue::Null => Some("(NULL)".to_string()),
            QueryCellValue::Text(text) => Some(text.clone()),
            _ => None,
        }
    } else {
        None
    };
    if let Some(hover_text) = hover_text {
        let preview_data_key = egui::Id::new(("active_preview", response.id));
        let was_preview_active =
            ui.data_mut(|d| d.get_temp::<bool>(preview_data_key).unwrap_or(false));
        let cell_hovered = response.hovered();
        let preview_rect = egui::Rect::from_min_size(
            egui::pos2(rect.left(), rect.bottom()),
            egui::vec2(rect.width().max(200.0), 150.0),
        );
        let pointer_pos = ui.ctx().pointer_latest_pos().unwrap_or(egui::Pos2::ZERO);
        let pointer_in_preview_area =
            rect.contains(pointer_pos) || preview_rect.contains(pointer_pos);
        let show_preview = cell_hovered || (was_preview_active && pointer_in_preview_area);
        if show_preview {
            egui::Area::new(egui::Id::new(("cell_hover_preview", response.id)))
                .fixed_pos(egui::pos2(rect.left(), rect.bottom()))
                .order(egui::Order::Foreground)
                .show(ui.ctx(), |ui| {
                    let width = rect.width().max(200.0);
                    ui.set_min_width(width);
                    ui.set_max_height(150.0);
                    egui::Frame::new()
                        .fill(palette.workspace_bg)
                        .stroke(Stroke::new(1.0, palette.selection_stroke))
                        .inner_margin(egui::Margin::symmetric(6, 4))
                        .corner_radius(4.0)
                        .show(ui, |ui| {
                            ui.set_min_width(width);
                            egui::ScrollArea::vertical()
                                .max_height(150.0)
                                .show(ui, |ui| {
                                    ui.label(
                                        RichText::new(&hover_text)
                                            .size(palette.fonts.base)
                                            .color(palette.text),
                                    );
                                });
                        });
                });
            ui.data_mut(|d| d.insert_temp(preview_data_key, true));
        } else if was_preview_active {
            ui.data_mut(|d| d.remove_temp::<bool>(preview_data_key));
        }
    }
    */
}

/// 行号单元格：`base_fill` 传 TRANSPARENT 时不画背景（让整行选中高亮透出），传不透明色则打底遮罩；
/// 无分割线，仅居中显示序号，点击可选中行
pub(super) fn table_index_cell(
    ui: &mut egui::Ui,
    palette: &MacUiPalette,
    base_fill: Color32,
    text: &str,
) -> egui::Response {
    let rect = ui.max_rect();
    let response = ui.allocate_rect(rect, egui::Sense::click());
    if base_fill != Color32::TRANSPARENT {
        ui.painter().rect_filled(rect, 0.0, base_fill);
    }
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        text,
        FontId::new(palette.fonts.mono, FontFamily::Monospace),
        palette.weak_text,
    );
    response
}

pub(super) fn table_text_cell(
    ui: &mut egui::Ui,
    palette: &MacUiPalette,
    fill: Color32,
    text: &str,
    weak: bool,
) -> egui::Response {
    let display = table_display_text(text, weak, Some("text"));
    let display_color = display.color(palette);
    let rect = ui.max_rect();
    let response = ui.allocate_rect(rect, egui::Sense::click());
    ui.painter().rect_filled(rect, 0.0, fill);
    paint_table_grid_lines(
        ui,
        rect,
        Color32::TRANSPARENT,
        subtle_grid_color(palette.table_grid, 30),
    );
    let clipped_rect = table_cell_content_rect(rect);
    ui.painter().with_clip_rect(clipped_rect).text(
        match display.align {
            TableCellAlign::Left => egui::pos2(clipped_rect.left(), rect.center().y),
            TableCellAlign::Center => clipped_rect.center(),
            TableCellAlign::Right => egui::pos2(clipped_rect.right(), rect.center().y),
        },
        match display.align {
            TableCellAlign::Left => Align2::LEFT_CENTER,
            TableCellAlign::Center => Align2::CENTER_CENTER,
            TableCellAlign::Right => Align2::RIGHT_CENTER,
        },
        &display.text,
        FontId::new(
            if display.monospace { palette.fonts.mono } else { palette.fonts.base },
            if display.monospace {
                FontFamily::Monospace
            } else {
                FontFamily::Proportional
            },
        ),
        display_color,
    );
    if response.double_clicked() && !text.is_empty() {
        ui.ctx().copy_text(text.to_string());
        show_copied_tooltip(ui, rect.center());
    }
    let response = response.on_hover_text(if text.is_empty() { tr!("无") } else { text });
    response
}

pub(super) fn table_status_text_cell(
    ui: &mut egui::Ui,
    palette: &MacUiPalette,
    fill: Color32,
    text: &str,
    active: bool,
) {
    let desired_size = Vec2::new(ui.available_width().max(24.0), 28.0);
    let (rect, response) = ui.allocate_exact_size(desired_size, egui::Sense::click());
    ui.painter().rect_filled(rect, 0.0, fill);
    paint_table_grid_lines(
        ui,
        rect,
        Color32::TRANSPARENT,
        subtle_grid_color(palette.table_grid, 30),
    );

    if !text.is_empty() {
        let font_id = FontId::new(palette.fonts.sm, FontFamily::Monospace);
        let clipped_rect = table_cell_content_rect(rect);
        ui.painter().text(
            clipped_rect.left_center(),
            Align2::LEFT_CENTER,
            text,
            font_id,
            if active {
                palette.text
            } else {
                palette.weak_text
            },
        );
    }

    if response.double_clicked() && !text.is_empty() {
        ui.ctx().copy_text(text.to_string());
        show_copied_tooltip(ui, rect.center());
    }
    let _ = response.on_hover_text(if text.is_empty() { tr!("无") } else { text });
}

pub(super) fn show_copied_tooltip(ui: &mut egui::Ui, pos: egui::Pos2) {
    // Store copy timestamp so the tooltip auto-hides
    let now = ui.input(|i| i.time);
    ui.data_mut(|d| d.insert_temp(egui::Id::new("copied-tooltip-time"), now));
    ui.data_mut(|d| d.insert_temp(egui::Id::new("copied-tooltip-pos"), pos));
    ui.ctx().request_repaint_after(std::time::Duration::from_millis(1500));
}

/// Renders the "已复制" tooltip if one was recently triggered; call each frame.
pub(super) fn render_copied_tooltip_if_active(ctx: &egui::Context, colors: &ui_theme::ThemeColors, fonts: &ui_theme::FontSizes) {
    let Some((time, pos)) = ctx.data(|d| {
        let t = d.get_temp::<f64>(egui::Id::new("copied-tooltip-time"))?;
        let p = d.get_temp::<egui::Pos2>(egui::Id::new("copied-tooltip-pos"))?;
        Some((t, p))
    }) else {
        return;
    };
    let now = ctx.input(|i| i.time);
    if now - time > 1.5 {
        ctx.data_mut(|d| {
            d.remove_temp::<f64>(egui::Id::new("copied-tooltip-time"));
            d.remove_temp::<egui::Pos2>(egui::Id::new("copied-tooltip-pos"));
        });
        return;
    }
    egui::Area::new(egui::Id::new("copied-tooltip"))
        .fixed_pos(pos + egui::vec2(0.0, -24.0))
        .interactable(false)
        .show(ctx, |ui| {
            egui::Frame::new()
                .fill(colors.toast_bg)
                .corner_radius(colors.radius_lg)
                .inner_margin(egui::Margin::symmetric(8, 4))
                .show(ui, |ui| {
                    ui.label(
                        RichText::new(tr!("已复制 ✓"))
                            .size(fonts.xs)
                            .color(colors.toast_text),
                    );
                });
        });
}

/// 在指定 rect 上注册双击复制，可选绘制文本
pub(super) fn index_cell_double_click_copy(ui: &mut egui::Ui, rect: egui::Rect, text: &str) {
    if text.is_empty() {
        return;
    }
    let resp = ui.allocate_rect(rect, egui::Sense::click());
    if resp.double_clicked() {
        ui.ctx().copy_text(text.to_string());
        show_copied_tooltip(ui, rect.center());
    }
}

pub(super) fn compute_search_matches(
    keyword: &str,
    columns: &[String],
    rows: &[BTreeMap<String, QueryCellValue>],
    use_regex: bool,
) -> Vec<(usize, usize)> {
    if keyword.is_empty() {
        return Vec::new();
    }
    let re = if use_regex {
        match Regex::new(keyword) {
            Ok(r) => Some(r),
            Err(_) => return Vec::new(),
        }
    } else {
        None
    };
    let lower = keyword.to_lowercase();
    let mut matches = Vec::new();
    for (row_idx, row) in rows.iter().enumerate() {
        for (col_idx, col) in columns.iter().enumerate() {
            let text = match row.get(col) {
                Some(QueryCellValue::Text(s)) => s.clone(),
                Some(QueryCellValue::Null) => "(NULL)".to_string(),
                Some(other) => other.display_text().into_owned(),
                None => continue,
            };
            let matched = if let Some(ref re) = re {
                re.is_match(&text)
            } else {
                text.to_lowercase().contains(&lower)
            };
            if matched {
                matches.push((row_idx, col_idx));
            }
        }
    }
    matches
}

pub(super) fn compute_search_matches_preview(
    keyword: &str,
    columns: &[String],
    rows: &[BTreeMap<String, QueryCellValue>],
    use_regex: bool,
) -> Vec<(usize, usize)> {
    compute_search_matches(keyword, columns, rows, use_regex)
}

/// 创建带搜索高亮的 LayoutJob；无匹配时返回普通格式
pub(super) fn highlight_search_text(
    text: &str,
    keyword: &str,
    font_id: FontId,
    color: Color32,
    _available_width: f32,
    _halign: egui::Align,
    highlight_color: Color32,
) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::default();
    // 不设 max_width / halign，让文本自然布局，由调用方根据 galley 尺寸手动计算位置

    if let Some((before, matched, after, _range)) = split_by_keyword(text, keyword) {
        let highlight_fg = Color32::from_rgb(
            highlight_color.r().saturating_mul(3) / 10,
            highlight_color.g().saturating_mul(3) / 10,
            highlight_color.b().saturating_mul(3) / 10,
        );

        if !before.is_empty() {
            job.append(before, 0.0, TextFormat { font_id: font_id.clone(), color, ..Default::default() });
        }
        job.append(matched, 0.0, TextFormat {
            font_id: font_id.clone(),
            color: highlight_fg,
            background: highlight_color,
            ..Default::default()
        });
        if !after.is_empty() {
            job.append(after, 0.0, TextFormat { font_id, color, ..Default::default() });
        }
    } else {
        job.append(text, 0.0, TextFormat { font_id, color, ..Default::default() });
    }
    job
}

/// 搜索结果在切换正则/更换结果集后会变短，导航前必须夹紧下标。
pub(super) fn clamp_search_index(index: usize, len: usize) -> usize {
    if len == 0 { 0 } else { index.min(len - 1) }
}

pub(super) fn render_table_search_bar(
    ui: &mut egui::Ui,
    palette: &MacUiPalette,
    search: &mut TableSearchState,
    total_matches: usize,
) {
    let frame_response = egui::Frame::new()
        .fill(palette.search_bg)
        .stroke(Stroke::NONE)
        .corner_radius(palette.radius_lg)
        .inner_margin(egui::Margin::symmetric(8, 4))
        .outer_margin(egui::Margin::symmetric(4, 4))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                let te = TextEdit::singleline(&mut search.keyword)
                    .hint_text(RichText::new(tr!("搜索表格内容…")).color(ui.visuals().weak_text_color()))
                    .desired_width(200.0)
                    .frame(false);
                let response = ui.add(te);
                if search.request_focus {
                    response.request_focus();
                    search.request_focus = false;
                }
                // Live search: recompute when text changes
                if response.changed() {
                    search.committed_keyword = search.keyword.clone();
                    search.needs_recompute = true;
                    search.current_index = 0;
                }
                // Enter / Shift+Enter to navigate matches
                let submitted = response.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                if submitted {
                    let shift = ui.input(|i| i.modifiers.shift);
                    if !search.matches.is_empty() {
                        search.current_index = clamp_search_index(search.current_index, search.matches.len());
                        if shift {
                            search.current_index = if search.current_index == 0 {
                                search.matches.len() - 1
                            } else {
                                search.current_index - 1
                            };
                        } else {
                            search.current_index = (search.current_index + 1) % search.matches.len();
                        }
                        search.scroll_to_row = Some(search.matches[search.current_index].0);
                    }
                    response.request_focus();
                }
                ui.add_space(8.0);
                if total_matches > 0 {
                    ui.label(
                        egui::RichText::new(format!(
                            "{}/{}",
                            search.current_index + 1,
                            total_matches
                        ))
                        .size(palette.fonts.base)
                        .color(palette.text),
                    );
                } else if !search.committed_keyword.is_empty() {
                    ui.label(
                        egui::RichText::new(tr!("无匹配"))
                            .size(palette.fonts.base)
                            .color(palette.weak_text),
                    );
                }
                let regex_label = if search.use_regex { ".*" } else { ".*" };
                let regex_btn = egui::Button::new(
                    egui::RichText::new(regex_label).size(palette.fonts.xs),
                )
                .fill(if search.use_regex { palette.selection_bg } else { egui::Color32::TRANSPARENT })
                .min_size(egui::vec2(24.0, 20.0));
                if ui.add(regex_btn).clicked() {
                    search.use_regex = !search.use_regex;
                    search.needs_recompute = true;
                }
                ui.add_space(4.0);
                // Prev button
                if ui
                    .add_enabled(total_matches > 0, egui::Button::new("▲").min_size(egui::vec2(24.0, 20.0)))
                    .clicked()
                    && total_matches > 0
                {
                    search.current_index = clamp_search_index(search.current_index, search.matches.len());
                    search.current_index = if search.current_index == 0 {
                        search.matches.len().saturating_sub(1)
                    } else {
                        search.current_index - 1
                    };
                    search.scroll_to_row = Some(search.matches[search.current_index].0);
                }
                // Next button
                if ui
                    .add_enabled(total_matches > 0, egui::Button::new("▼").min_size(egui::vec2(24.0, 20.0)))
                    .clicked()
                    && total_matches > 0
                {
                    let len = search.matches.len().max(1);
                    search.current_index = (clamp_search_index(search.current_index, len) + 1) % len;
                    search.scroll_to_row = Some(search.matches[search.current_index].0);
                }
                ui.add_space(4.0);
                // Close button
                if mini_button_palette(ui, "✕", &palette, palette.fonts.xs).clicked() {
                    search.open = false;
                    search.keyword.clear();
                    search.committed_keyword.clear();
                    search.matches.clear();
                    search.current_index = 0;
                }
            });
        });
    // Handle submit outside the Frame closure (borrow issue)
    // We re-check: if keyword changed, caller will recompute
    let _ = frame_response;
}

pub(super) fn subtle_grid_color(base: Color32, alpha: u8) -> Color32 {
    Color32::from_rgba_premultiplied(base.r(), base.g(), base.b(), alpha)
}

pub(super) fn paint_table_grid_lines(
    ui: &egui::Ui,
    rect: egui::Rect,
    vertical: Color32,
    horizontal: Color32,
) {
    if vertical != Color32::TRANSPARENT {
        ui.painter().line_segment(
            [
                egui::pos2(rect.right() - 0.5, rect.top()),
                egui::pos2(rect.right() - 0.5, rect.bottom()),
            ],
            Stroke::new(1.0, vertical),
        );
    }
    ui.painter().line_segment(
        [
            egui::pos2(rect.left(), rect.bottom() - 0.5),
            egui::pos2(rect.right(), rect.bottom() - 0.5),
        ],
        Stroke::new(1.0, horizontal),
    );
}

pub(super) fn sort_indicator(sort_state: &TableSortState, column: &str) -> Option<bool> {
    for clause in &sort_state.clauses {
        if clause.enabled && clause.column.as_deref() == Some(column) {
            return Some(clause.descending);
        }
    }
    None
}

pub(super) fn set_table_sort_state(sort_state: &mut TableSortState, column: &str, descending: bool) {
    sort_state.clauses.clear();
    sort_state.clauses.push(TableSortClause {
        column: Some(column.to_string()),
        descending,
        enabled: true,
    });
}

pub(super) fn clear_table_sort_state(sort_state: &mut TableSortState) {
    sort_state.clauses.clear();
}

pub(super) fn table_sort_summary(sort_state: &TableSortState) -> Option<String> {
    let parts: Vec<String> = sort_state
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
    if parts.is_empty() {
        None
    } else {
        Some(parts.join(", "))
    }
}

pub(super) fn ensure_table_sort_column(sort_state: &mut TableSortState, columns: &[String]) {
    sort_state.clauses.retain(|c| {
        c.column.is_none() || c.column.as_ref().is_some_and(|col| columns.contains(col))
    });
}

pub(super) fn has_active_sort(sort_state: &TableSortState) -> bool {
    sort_state
        .clauses
        .iter()
        .any(|c| c.enabled && c.column.is_some())
}

pub(super) fn apply_table_sort_choice(
    result: &mut QueryResult,
    sort_state: &mut TableSortState,
    column: &str,
    descending: bool,
    has_unsaved_changes: bool,
) -> bool {
    // 待保存修改以行号索引，原地排序会让行号与记录错位，保存时会写错行。
    if has_unsaved_changes {
        return false;
    }
    set_table_sort_state(sort_state, column, descending);
    sort_query_result_rows(result, sort_state);
    true
}

pub(super) fn apply_saved_table_sort(result: &mut QueryResult, sort_state: &mut TableSortState) {
    ensure_table_sort_column(sort_state, &result.columns);
    sort_query_result_rows(result, sort_state);
}

pub(super) fn cell_in_selection(tab: &TableTabState, row: usize, col: usize) -> bool {
    if let (Some((ar, ac)), Some((cr, cc))) = (tab.cell_selection_anchor, tab.cell_selection_current) {
        let (min_r, max_r) = (ar.min(cr), ar.max(cr));
        let (min_c, max_c) = (ac.min(cc), ac.max(cc));
        row >= min_r && row <= max_r && col >= min_c && col <= max_c
    } else {
        false
    }
}

pub(super) fn sync_cell_selection_to_pending(
    tab: &mut TableTabState,
    columns: &[String],
) {
    let (Some((ar, ac)), Some((cr, cc))) = (tab.cell_selection_anchor, tab.cell_selection_current) else {
        return;
    };
    let (min_r, max_r) = (ar.min(cr), ar.max(cr));
    let (min_c, max_c) = (ac.min(cc), ac.max(cc));
    let new_value = tab.cell_selection_input.clone();
    let new_is_null = tab.cell_selection_is_null;

    let result = match tab.preview.as_ref() {
        Some(r) => r,
        None => return,
    };
    for row_idx in min_r..=max_r {
        for col_idx in min_c..=max_c {
            let Some(column) = columns.get(col_idx) else { continue };
            let old = result.rows.get(row_idx).and_then(|row| row.get(column));
            let old_value = old.map(|v| v.as_text().unwrap_or_default().to_string()).unwrap_or_default();
            let old_is_null = old.map(|v| v.is_null()).unwrap_or(true);
            if new_value != old_value || new_is_null != old_is_null {
                tab.pending_cell_changes.insert(
                    (row_idx, column.clone()),
                    PendingCellChange {
                        column: column.clone(),
                        old_value,
                        old_is_null,
                        new_value: new_value.clone(),
                        new_is_null,
                    },
                );
            } else {
                tab.pending_cell_changes.remove(&(row_idx, column.clone()));
            }
        }
    }
}

pub(super) fn revert_cell_selection_pending(
    tab: &mut TableTabState,
    columns: &[String],
) {
    let (Some((ar, ac)), Some((cr, cc))) = (tab.cell_selection_anchor, tab.cell_selection_current) else {
        return;
    };
    let (min_r, max_r) = (ar.min(cr), ar.max(cr));
    let (min_c, max_c) = (ac.min(cc), ac.max(cc));
    for row_idx in min_r..=max_r {
        for col_idx in min_c..=max_c {
            if let Some(column) = columns.get(col_idx) {
                tab.pending_cell_changes.remove(&(row_idx, column.clone()));
            }
        }
    }
}

pub(super) fn commit_cell_selection(
    tab: &mut TableTabState,
    columns: &[String],
) {
    let (Some((ar, ac)), Some((cr, cc))) = (tab.cell_selection_anchor, tab.cell_selection_current) else {
        return;
    };
    let (min_r, max_r) = (ar.min(cr), ar.max(cr));
    let (min_c, max_c) = (ac.min(cc), ac.max(cc));
    let new_value = tab.cell_selection_input.clone();
    let new_is_null = tab.cell_selection_is_null;

    // 提取旧值（不可变借用 tab.preview，之后释放再写入 pending_cell_changes）
    let changes: Vec<(usize, String, PendingCellChange)> = {
        let result = match tab.preview.as_ref() {
            Some(r) => r,
            None => return,
        };
        let mut out = Vec::new();
        for row_idx in min_r..=max_r {
            for col_idx in min_c..=max_c {
                let Some(column) = columns.get(col_idx) else { continue };
                let cell = result.rows.get(row_idx).and_then(|row| row.get(column));
                // 二进制列不能用文本批量覆盖
                if cell.is_some_and(|value| value.is_binary()) {
                    continue;
                }
                let old_value = cell
                    .map(|v| v.as_text().unwrap_or_default().to_string())
                    .unwrap_or_default();
                let old_is_null = cell.map(|v| v.is_null()).unwrap_or(true);
                if new_value != old_value || new_is_null != old_is_null {
                    out.push((
                        row_idx,
                        column.clone(),
                        PendingCellChange {
                            column: column.clone(),
                            old_value,
                            old_is_null,
                            new_value: new_value.clone(),
                            new_is_null,
                        },
                    ));
                }
            }
        }
        out
    }; // tab.preview 的不可变借用在此结束

    for (row_idx, col_key, change) in changes {
        tab.pending_cell_changes.insert((row_idx, col_key), change);
    }

    clear_table_cell_selection(tab);
    tab.cell_selection_drag_started = false;
}

pub(super) fn clear_table_cell_selection(tab: &mut TableTabState) {
    tab.cell_selection_anchor = None;
    tab.cell_selection_current = None;
    tab.cell_selection_typing = false;
    tab.cell_selection_input.clear();
    tab.cell_selection_is_null = false;
    tab.cell_selection_drag_started = false;
}

pub(super) fn query_cell_in_selection(anchor: Option<(usize, usize)>, current: Option<(usize, usize)>, row: usize, col: usize) -> bool {
    if let (Some((ar, ac)), Some((cr, cc))) = (anchor, current) {
        let (min_r, max_r) = (ar.min(cr), ar.max(cr));
        let (min_c, max_c) = (ac.min(cc), ac.max(cc));
        row >= min_r && row <= max_r && col >= min_c && col <= max_c
    } else {
        false
    }
}

pub(super) fn clear_query_cell_selection(
    anchor: &mut Option<(usize, usize)>,
    current: &mut Option<(usize, usize)>,
    typing: &mut bool,
    input: &mut String,
    is_null: &mut bool,
    drag_started: &mut bool,
) {
    *anchor = None;
    *current = None;
    *typing = false;
    input.clear();
    *is_null = false;
    *drag_started = false;
}

pub(super) fn sync_query_cell_selection_to_pending(
    anchor: Option<(usize, usize)>,
    current: Option<(usize, usize)>,
    input: &str,
    is_null: bool,
    result: &QueryResult,
    columns: &[String],
    pending: &mut BTreeMap<(usize, String), PendingCellChange>,
) {
    let (Some((ar, ac)), Some((cr, cc))) = (anchor, current) else { return };
    let (min_r, max_r) = (ar.min(cr), ar.max(cr));
    let (min_c, max_c) = (ac.min(cc), ac.max(cc));
    for row_idx in min_r..=max_r {
        for col_idx in min_c..=max_c {
            let Some(column) = columns.get(col_idx) else { continue };
            let old = result.rows.get(row_idx).and_then(|row| row.get(column));
            let old_value = old.map(|v| v.as_text().unwrap_or_default().to_string()).unwrap_or_default();
            let old_is_null = old.map(|v| v.is_null()).unwrap_or(true);
            if input != old_value || is_null != old_is_null {
                pending.insert(
                    (row_idx, column.clone()),
                    PendingCellChange {
                        column: column.clone(),
                        old_value,
                        old_is_null,
                        new_value: input.to_string(),
                        new_is_null: is_null,
                    },
                );
            } else {
                pending.remove(&(row_idx, column.clone()));
            }
        }
    }
}

pub(super) fn revert_query_cell_selection_pending(
    anchor: Option<(usize, usize)>,
    current: Option<(usize, usize)>,
    columns: &[String],
    pending: &mut BTreeMap<(usize, String), PendingCellChange>,
) {
    let (Some((ar, ac)), Some((cr, cc))) = (anchor, current) else { return };
    let (min_r, max_r) = (ar.min(cr), ar.max(cr));
    let (min_c, max_c) = (ac.min(cc), ac.max(cc));
    for row_idx in min_r..=max_r {
        for col_idx in min_c..=max_c {
            if let Some(column) = columns.get(col_idx) {
                pending.remove(&(row_idx, column.clone()));
            }
        }
    }
}

pub(super) fn commit_query_cell_selection(
    anchor: &mut Option<(usize, usize)>,
    current: &mut Option<(usize, usize)>,
    typing: &mut bool,
    input: &mut String,
    is_null: &mut bool,
    drag_started: &mut bool,
    result: &QueryResult,
    columns: &[String],
    pending: &mut BTreeMap<(usize, String), PendingCellChange>,
) {
    let (Some((ar, ac)), Some((cr, cc))) = (*anchor, *current) else { return };
    let (min_r, max_r) = (ar.min(cr), ar.max(cr));
    let (min_c, max_c) = (ac.min(cc), ac.max(cc));
    let new_value = input.clone();
    let new_is_null = *is_null;

    let changes: Vec<(usize, String, PendingCellChange)> = {
        let mut out = Vec::new();
        for row_idx in min_r..=max_r {
            for col_idx in min_c..=max_c {
                let Some(column) = columns.get(col_idx) else { continue };
                let cell = result.rows.get(row_idx).and_then(|row| row.get(column));
                // 二进制列不能用文本批量覆盖
                if cell.is_some_and(|value| value.is_binary()) {
                    continue;
                }
                let old_value = cell
                    .map(|v| v.as_text().unwrap_or_default().to_string())
                    .unwrap_or_default();
                let old_is_null = cell.map(|v| v.is_null()).unwrap_or(true);
                if new_value != old_value || new_is_null != old_is_null {
                    out.push((
                        row_idx,
                        column.clone(),
                        PendingCellChange {
                            column: column.clone(),
                            old_value,
                            old_is_null,
                            new_value: new_value.clone(),
                            new_is_null,
                        },
                    ));
                }
            }
        }
        out
    };

    for (row_idx, col_key, change) in changes {
        pending.insert((row_idx, col_key), change);
    }

    clear_query_cell_selection(anchor, current, typing, input, is_null, drag_started);
}

/// Commit the current editing cell to pending_cell_changes / pending_insert_row if its value changed.
/// Called before switching to edit a different cell.
pub(super) fn commit_current_edit_to_pending(tab: &mut TableTabState) {
    let has_change = tab.editing_cell.as_ref().map_or(false, |e| {
        e.value != e.original_value || e.is_null != e.original_is_null
    });
    if !has_change {
        return;
    }
    if let Some(edit) = tab.editing_cell.take() {
        match edit.target {
            TableEditTarget::ExistingRow(row_index) => {
                tab.pending_cell_changes.insert(
                    (row_index, edit.column.clone()),
                    PendingCellChange {
                        column: edit.column,
                        old_value: edit.original_value,
                        old_is_null: edit.original_is_null,
                        new_value: edit.value,
                        new_is_null: edit.is_null,
                    },
                );
            }
            TableEditTarget::PendingInsert => {
                if let Some(ref mut inserts) = tab.pending_insert_row {
                    if edit.is_null {
                        inserts.insert(edit.column.clone(), QueryCellValue::Null);
                    } else {
                        inserts.insert(edit.column.clone(), QueryCellValue::Text(edit.value));
                    }
                }
            }
        }
    }
}

/// 将当前编辑中的单元格变更提交到待保存队列（查询页版本）
pub(super) fn commit_query_edit_to_pending(edit: &mut QueryEditContext) {
    let has_change = edit.editing_cell.as_ref().map_or(false, |e| {
        e.value != e.original_value || e.is_null != e.original_is_null
    });
    if !has_change {
        return;
    }
    if let Some(cell) = edit.editing_cell.take() {
        if let TableEditTarget::ExistingRow(row_index) = cell.target {
            edit.pending_cell_changes.insert(
                (row_index, cell.column.clone()),
                PendingCellChange {
                    column: cell.column,
                    old_value: cell.original_value,
                    old_is_null: cell.original_is_null,
                    new_value: cell.value,
                    new_is_null: cell.is_null,
                },
            );
        }
    }
}

pub(super) fn should_table_handle_select_all(ctx: &egui::Context) -> bool {
    let focused = ctx.memory(|memory| memory.focused());
    match focused {
        Some(id) => egui::widgets::text_edit::TextEditState::load(ctx, id).is_none(),
        None => true,
    }
}
