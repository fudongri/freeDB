//! 表结构编辑与 DDL：结构网格、索引、DDL 生成与格式化。
//!
//! 从 app/mod.rs 拆出的纯渲染与文本处理函数。

use super::*;
use super::sql_build::*;
use super::style::*;
use super::grid::*;
use i18n::tr;

pub(super) fn render_table_structure_grid(ui: &mut egui::Ui, tab: &mut TableTabState, definition: &TableDefinition, ctx: &egui::Context) {
    let palette = mac_ui_palette_from_ui(ui);
    let viewport_width = ui.available_width().max(0.0);
    let viewport_height = ui.available_height().max(180.0);
    let show_auto_increment = tab.database_kind == DatabaseKind::MySql;
    let show_on_update = tab.database_kind == DatabaseKind::MySql;

    let mut structure_col_widths = if tab.structure_col_widths.len() == 7 {
        tab.structure_col_widths.clone()
    } else {
        tab.structure_resize_drag = None;
        if get_locale() == Locale::En {
            vec![42.0, 200.0, 140.0, 90.0, 150.0, 150.0, 125.0]
        } else {
            vec![42.0, 200.0, 130.0, 85.0, 150.0, 150.0, 115.0]
        }
    };
    if show_auto_increment && structure_col_widths.len() < 8 {
        structure_col_widths.push(110.0);
    }
    if show_on_update && structure_col_widths.len() < 9 {
        structure_col_widths.push(if get_locale() == Locale::En { 150.0 } else { 140.0 });
    }

    egui::Frame::new()
        .fill(palette.card_bg)
        .stroke(Stroke::NONE)
        .show(ui, |ui| {
            ui.set_width(viewport_width);
            ui.set_min_height(viewport_height);
            egui::ScrollArea::both()
                .id_salt(format!("table-structure-grid-{}", definition.columns.len()))
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
                    let header_y_start = ui.cursor().top();
                    let header_painter = ui.painter().clone();
                    let mut column_right_edges: Vec<f32> = vec![];
                    let mut hovered_header_col_idx: Option<usize> = None;
                    let mut table = TableBuilder::new(ui)
                        .vscroll(false)
                        .striped(false)
                        .resizable(false)
                        .cell_layout(egui::Layout::left_to_right(egui::Align::Center).with_cross_align(egui::Align::Center))
                        .column(egui_extras::Column::initial(structure_col_widths[0]).at_least(42.0))
                        .column(egui_extras::Column::initial(structure_col_widths[1]).at_least(120.0))
                        .column(egui_extras::Column::initial(structure_col_widths[2]).at_least(80.0))
                        .column(egui_extras::Column::initial(structure_col_widths[3]).at_least(50.0))
                        .column(egui_extras::Column::initial(structure_col_widths[4]).at_least(80.0))
                        .column(egui_extras::Column::remainder().at_least(100.0))
                        .column(egui_extras::Column::initial(structure_col_widths[6]).at_least(80.0));
                    if show_auto_increment {
                        table = table.column(egui_extras::Column::initial(structure_col_widths[7]).at_least(80.0));
                    }
                    if show_on_update {
                        let idx = if show_auto_increment { 8 } else { 7 };
                        table = table.column(egui_extras::Column::initial(structure_col_widths[idx]).at_least(80.0));
                    }
                    let mut col_idx = 0usize;
                    let table = table
                        .header(30.0, |mut header| {
                            header.col(|ui| {
                                let (_, _, _, _) = table_header_cell(ui, &palette, "#", false, None, false, false, None, false, false);
                                let cell_rect = ui.max_rect();
                                let resize_handle_x = cell_rect.right() - 3.0;
                                let resize_handle_rect = egui::Rect::from_min_max(egui::pos2(resize_handle_x, cell_rect.top()), cell_rect.right_bottom());
                                let pointer_pos = ui.input(|i| i.pointer.latest_pos());
                                let on_resize_handle = pointer_pos.map_or(false, |p| resize_handle_rect.contains(p));
                                let pointer_down = ui.input(|i| i.pointer.primary_down());
                                let just_pressed = ui.input(|i| i.pointer.primary_pressed());
                                let is_resizing_this = tab.structure_resize_drag.as_ref().map_or(false, |(rc, _)| *rc == col_idx);
                                if on_resize_handle || is_resizing_this {
                                    ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeColumn);
                                }
                                if on_resize_handle && just_pressed {
                                    tab.structure_resize_drag = Some((col_idx, pointer_pos.unwrap().x));
                                }
                                if let Some((resize_col, start_x)) = tab.structure_resize_drag {
                                    if resize_col == col_idx && pointer_down {
                                        if let Some(pos) = pointer_pos {
                                            let delta = pos.x - start_x;
                                            if col_idx < structure_col_widths.len() {
                                                structure_col_widths[col_idx] = (structure_col_widths[col_idx] + delta).max(40.0);
                                                tab.structure_resize_drag = Some((col_idx, pos.x));
                                                ctx.request_repaint();
                                            }
                                        }
                                    }
                                }
                                column_right_edges.push(cell_rect.right());
                                if ui.input(|i| i.pointer.hover_pos()).map_or(false, |p| cell_rect.contains(p)) {
                                    hovered_header_col_idx = Some(col_idx);
                                }
                                if col_idx == hovered_header_col_idx.unwrap_or(usize::MAX) {
                                    let y_range = egui::Rangef::new(header_y_start, header_y_start + 30.0);
                                    header_painter.vline(cell_rect.right(), y_range, Stroke::new(1.0, palette.accent_button_stroke));
                                }
                                col_idx += 1;
                            });
                            for title in [tr!("字段名"), tr!("类型"), tr!("非空"), tr!("默认值"), tr!("注释"), tr!("主键")] {
                                header.col(|ui| {
                                    let (_, _, _, _) = table_header_cell(ui, &palette, title, false, None, false, false, None, false, false);
                                    let cell_rect = ui.max_rect();
                                    let resize_handle_x = cell_rect.right() - 3.0;
                                    let resize_handle_rect = egui::Rect::from_min_max(egui::pos2(resize_handle_x, cell_rect.top()), cell_rect.right_bottom());
                                    let pointer_pos = ui.input(|i| i.pointer.latest_pos());
                                    let on_resize_handle = pointer_pos.map_or(false, |p| resize_handle_rect.contains(p));
                                    let pointer_down = ui.input(|i| i.pointer.primary_down());
                                    let just_pressed = ui.input(|i| i.pointer.primary_pressed());
                                    let is_resizing_this = tab.structure_resize_drag.as_ref().map_or(false, |(rc, _)| *rc == col_idx);
                                    if on_resize_handle || is_resizing_this {
                                        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeColumn);
                                    }
                                    if on_resize_handle && just_pressed {
                                        tab.structure_resize_drag = Some((col_idx, pointer_pos.unwrap().x));
                                    }
                                    if let Some((resize_col, start_x)) = tab.structure_resize_drag {
                                        if resize_col == col_idx && pointer_down {
                                            if let Some(pos) = pointer_pos {
                                                let delta = pos.x - start_x;
                                                if col_idx < structure_col_widths.len() {
                                                    structure_col_widths[col_idx] = (structure_col_widths[col_idx] + delta).max(40.0);
                                                    tab.structure_resize_drag = Some((col_idx, pos.x));
                                                    ctx.request_repaint();
                                                }
                                            }
                                        }
                                    }
                                    column_right_edges.push(cell_rect.right());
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
                            if show_auto_increment {
                                header.col(|ui| {
                                    let (_, _, _, _) = table_header_cell(ui, &palette, tr!("自增"), false, None, false, false, None, false, false);
                                    let cell_rect = ui.max_rect();
                                    let resize_handle_x = cell_rect.right() - 3.0;
                                    let resize_handle_rect = egui::Rect::from_min_max(egui::pos2(resize_handle_x, cell_rect.top()), cell_rect.right_bottom());
                                    let pointer_pos = ui.input(|i| i.pointer.latest_pos());
                                    let on_resize_handle = pointer_pos.map_or(false, |p| resize_handle_rect.contains(p));
                                    let pointer_down = ui.input(|i| i.pointer.primary_down());
                                    let just_pressed = ui.input(|i| i.pointer.primary_pressed());
                                    let is_resizing_this = tab.structure_resize_drag.as_ref().map_or(false, |(rc, _)| *rc == col_idx);
                                    if on_resize_handle || is_resizing_this {
                                        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeColumn);
                                    }
                                    if on_resize_handle && just_pressed {
                                        tab.structure_resize_drag = Some((col_idx, pointer_pos.unwrap().x));
                                    }
                                    if let Some((resize_col, start_x)) = tab.structure_resize_drag {
                                        if resize_col == col_idx && pointer_down {
                                            if let Some(pos) = pointer_pos {
                                                let delta = pos.x - start_x;
                                                if col_idx < structure_col_widths.len() {
                                                    structure_col_widths[col_idx] = (structure_col_widths[col_idx] + delta).max(40.0);
                                                    tab.structure_resize_drag = Some((col_idx, pos.x));
                                                    ctx.request_repaint();
                                                }
                                            }
                                        }
                                    }
                                    column_right_edges.push(cell_rect.right());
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
                            if show_on_update {
                                header.col(|ui| {
                                    let (_, _, _, _) = table_header_cell(ui, &palette, tr!("更新时刷新"), false, None, false, false, None, false, false);
                                    let cell_rect = ui.max_rect();
                                    let resize_handle_x = cell_rect.right() - 3.0;
                                    let resize_handle_rect = egui::Rect::from_min_max(egui::pos2(resize_handle_x, cell_rect.top()), cell_rect.right_bottom());
                                    let pointer_pos = ui.input(|i| i.pointer.latest_pos());
                                    let on_resize_handle = pointer_pos.map_or(false, |p| resize_handle_rect.contains(p));
                                    let pointer_down = ui.input(|i| i.pointer.primary_down());
                                    let just_pressed = ui.input(|i| i.pointer.primary_pressed());
                                    let is_resizing_this = tab.structure_resize_drag.as_ref().map_or(false, |(rc, _)| *rc == col_idx);
                                    if on_resize_handle || is_resizing_this {
                                        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeColumn);
                                    }
                                    if on_resize_handle && just_pressed {
                                        tab.structure_resize_drag = Some((col_idx, pointer_pos.unwrap().x));
                                    }
                                    if let Some((resize_col, start_x)) = tab.structure_resize_drag {
                                        if resize_col == col_idx && pointer_down {
                                            if let Some(pos) = pointer_pos {
                                                let delta = pos.x - start_x;
                                                if col_idx < structure_col_widths.len() {
                                                    structure_col_widths[col_idx] = (structure_col_widths[col_idx] + delta).max(40.0);
                                                    tab.structure_resize_drag = Some((col_idx, pos.x));
                                                    ctx.request_repaint();
                                                }
                                            }
                                        }
                                    }
                                    column_right_edges.push(cell_rect.right());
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
                    if tab.structure_resize_drag.is_some() && !ctx.input(|i| i.pointer.primary_down()) {
                        tab.structure_resize_drag = None;
                    }
                    tab.structure_col_widths = structure_col_widths;
                    table.body(|mut body| {
                            for (index, column) in definition.columns.iter().enumerate() {
                                let fill = palette.card_bg;
                                body.row(28.0, |mut row| {
                                    row.col(|ui| {
                                        let resp = table_index_cell(ui, &palette, palette.card_bg, &format!("{}", index + 1));
                                        // 只读模式行号列补画水平分割线（竖线仍不画）
                                        paint_table_grid_lines(ui, resp.rect, Color32::TRANSPARENT, subtle_grid_color(palette.table_grid, 30));
                                    });
                                    row.col(|ui| {
                                        table_text_cell(
                                            ui,
                                            &palette,
                                            fill,
                                            &column.name,
                                            false,
                                        );
                                    });
                                    row.col(|ui| {
                                        table_text_cell(
                                            ui,
                                            &palette,
                                            fill,
                                            &column.data_type,
                                            false,
                                        );
                                    });
                                    row.col(|ui| {
                                        let rect = ui.max_rect();
                                        ui.painter().rect_filled(rect, 0.0, fill);
                                        paint_table_grid_lines(ui, rect, Color32::TRANSPARENT, subtle_grid_color(palette.table_grid, 30));
                                        let cb_rect = egui::Rect::from_center_size(rect.center(), egui::vec2(16.0, 16.0));
                                        let mut checked = !column.nullable;
                                        ui.put(cb_rect, egui::Checkbox::without_text(&mut checked));
                                    });
                                    row.col(|ui| {
                                        table_text_cell(
                                            ui,
                                            &palette,
                                            fill,
                                            column.default_value.as_deref().unwrap_or(""),
                                            false,
                                        );
                                    });
                                    row.col(|ui| {
                                        table_text_cell(
                                            ui,
                                            &palette,
                                            fill,
                                            column.comment.as_deref().unwrap_or(""),
                                            false,
                                        );
                                    });
                                    row.col(|ui| {
                                        table_status_text_cell(
                                            ui,
                                            &palette,
                                            fill,
                                            if column.primary_key { "PK" } else { "" },
                                            column.primary_key,
                                        );
                                    });
                                    if show_auto_increment {
                                        row.col(|ui| {
                                            table_status_text_cell(
                                                ui,
                                                &palette,
                                                fill,
                                                if column.auto_increment { "AUTO" } else { "" },
                                                column.auto_increment,
                                            );
                                        });
                                    }
                                    if show_on_update {
                                        row.col(|ui| {
                                            table_status_text_cell(
                                                ui,
                                                &palette,
                                                fill,
                                                if column.on_update_current_timestamp { "ON UPDATE" } else { "" },
                                                column.on_update_current_timestamp,
                                            );
                                        });
                                    }
                                });
                            }
                        });
                });
        });
}

/// 结构视图的主入口，处理只读/编辑两种模式
pub(super) fn render_structure_view(ui: &mut egui::Ui, tab: &mut TableTabState, colors: &ui_theme::ThemeColors, fonts: &ui_theme::FontSizes) -> TabUiAction {
    let palette = mac_ui_palette_from_ui(ui);
    let Some(definition) = tab.definition.clone() else {
        if tab.error.is_none() {
            ui.vertical_centered(|ui| {
                ui.add_space(80.0);
                ui.add(egui::Spinner::new().size(fonts.spinner_size));
                ui.add_space(12.0);
                ui.label(RichText::new(tr!("正在加载表结构...")).color(palette.weak_text));
            });
        } else {
            ui.label(tr!("暂无结构信息"));
        }
        return TabUiAction::None;
    };
    let mut action = TabUiAction::None;

    // 工具栏
    let has_structure_changes = tab.editing_structure
        && (tab.edited_columns.iter().any(|c| c.is_new || c.is_dropped)
            || tab.edited_columns.iter().any(|c| {
                let orig = definition.columns.iter().find(|o| o.name == c.original_name);
                match orig {
                    Some(o) => {
                        c.original_name != c.name
                            || o.data_type != c.data_type
                            || o.nullable != c.nullable
                            || o.primary_key != c.primary_key
                            || o.auto_increment != c.auto_increment
                            || o.on_update_current_timestamp != c.on_update_current_timestamp
                            || o.default_value.as_deref().unwrap_or("") != c.default_value
                            || o.comment.as_deref().unwrap_or("") != c.comment
                    }
                    None => false,
                }
            })
            || tab.edited_table_comment != definition.table_comment.as_deref().unwrap_or("")
            || tab.edited_engine != definition.engine.as_deref().unwrap_or("")
            || tab.edited_charset != definition.charset.as_deref().unwrap_or(""));
    let has_changes = has_structure_changes;

    ui.horizontal(|ui| {
        let has_pending = tab.editing_structure;

        {
            let btn = if has_pending {
                toolbar_button_disabled(ui, tr!("✎ 编辑表结构"), subtle_button_style(colors, fonts.md))
            } else {
                toolbar_button(ui, tr!("✎ 编辑表结构"), subtle_button_style(colors, fonts.md))
            };
            if btn.clicked() {
                tab.edited_columns = definition
                    .columns
                    .iter()
                    .map(|c| EditableColumn {
                        name: c.name.clone(),
                        original_name: c.name.clone(),
                        data_type: c.data_type.clone(),
                        nullable: c.nullable,
                        primary_key: c.primary_key,
                        auto_increment: c.auto_increment,
                        on_update_current_timestamp: c.on_update_current_timestamp,
                        default_value: c.default_value.clone().unwrap_or_default(),
                        comment: c.comment.clone().unwrap_or_default(),
                        is_new: false,
                        is_dropped: false,
                        needs_focus: false,
                    })
                    .collect();
                tab.edited_table_comment = definition.table_comment.clone().unwrap_or_default();
                // 从 create_sql 解析引擎和字符集
                tab.edited_engine = String::new();
                tab.edited_charset = String::new();
                if let Some(sql) = &definition.create_sql {
                    let upper = sql.to_uppercase();
                    if let Some(pos) = upper.find("ENGINE=") {
                        let rest = &sql[pos + 7..];
                        let end = rest.find(|c: char| c.is_whitespace() || c == ';').unwrap_or(rest.len());
                        tab.edited_engine = rest[..end].to_string();
                    }
                    if let Some(pos) = upper.find("DEFAULT CHARSET=") {
                        let rest = &sql[pos + 16..];
                        let end = rest.find(|c: char| c.is_whitespace() || c == ';').unwrap_or(rest.len());
                        tab.edited_charset = rest[..end].to_string();
                    }
                }
                tab.editing_structure = true;
            }
        }

        if tab.editing_structure {
            // 取消编辑
            if toolbar_button(ui, tr!("✕ 取消编辑"), danger_button_style(colors, fonts.md)).clicked() {
                tab.editing_structure = false;
                tab.edited_columns.clear();
                tab.edited_table_comment.clear();
            }
        }

        // 保存按钮 — 有变更时才可见
        if has_changes {
            // SQL 预览切换按钮（保存按钮左侧）
            if toolbar_button(ui, tr!("◉ 语句预览"), accent_muted_button_style(colors, fonts.md)).clicked() {
                tab.show_structure_sql_preview = !tab.show_structure_sql_preview;
            }

            let save_btn =
                toolbar_button(ui, tr!("💾 保存"), accent_button_style(colors, fonts.md));
            if save_btn.clicked() {
                let generated = generate_alter_table_sql(
                    &tab.table,
                    &definition.columns,
                    &tab.edited_columns,
                    &tab.pending_indexes,
                    &BTreeSet::new(),
                    &[],
                    tab.database_kind,
                    definition.table_comment.as_deref(),
                    &tab.edited_table_comment,
                    &tab.edited_engine,
                    &tab.edited_charset,
                    definition.engine.as_deref(),
                    definition.charset.as_deref(),
                );
                match generated {
                    Ok(sql) if !sql.is_empty() => {
                        action = TabUiAction::ExecuteStructureSql(sql);
                        tab.editing_structure = false;
                        tab.edited_columns.clear();
                        tab.edited_table_comment.clear();
                    }
                    Ok(_) => {}
                    Err(message) => {
                        action = TabUiAction::ShowStatusError(message);
                    }
                }
            }
        }

        if has_changes {
            ui.label(
                RichText::new(tr!("● 有未保存的修改"))
                    .size(palette.fonts.xs)
                    .color(palette.danger),
            );
        }
    });

    ui.add_space(6.0);

    // 主体：先显示 SQL 预览（上方），再显示表属性和全宽表格（下方）
    if tab.editing_structure {
        // 始终生成 SQL（用于切换按钮判断是否有内容）
        let sql = generate_alter_table_sql(
            &tab.table,
            &definition.columns,
            &tab.edited_columns,
            &tab.pending_indexes,
            &BTreeSet::new(),
            &[],
            tab.database_kind,
            definition.table_comment.as_deref(),
            &tab.edited_table_comment,
            &tab.edited_engine,
            &tab.edited_charset,
            definition.engine.as_deref(),
            definition.charset.as_deref(),
        )
        .unwrap_or_else(|message| format!("-- {message}"));
        if tab.show_structure_sql_preview && !sql.is_empty() {
            let available_width = ui.available_width();
            egui::Frame::new()
                .fill(palette.card_bg)
                .stroke(Stroke::NONE)
                .inner_margin(egui::Margin::symmetric(8, 6))
                .show(ui, |ui| {
                    ui.label(
                        RichText::new(tr!("语句预览"))
                            .size(palette.fonts.xs)
                            .strong()
                            .color(palette.weak_text),
                    );
                    ui.add_space(4.0);
                    egui::ScrollArea::vertical()
                        .auto_shrink([false, false])
                        .max_height(200.0)
                        .show(ui, |ui| {
                            ui.set_width(available_width - 24.0);
                            let job = sql_highlight_job_with_word_wrap_from_ui(ui, &sql, available_width - 28.0, Some(tab.database_kind));
                            ui.add(egui::Label::new(job));
                        });
                });
            ui.add_space(6.0);
        }

        // 表属性编辑区域
        ui.horizontal(|ui| {
            if tab.database_kind == DatabaseKind::MySql {
                ui.label(RichText::new(tr!("引擎:")).color(palette.weak_text));
                let engine_items: Vec<(&str, bool)> = vec![
                    ("InnoDB", tab.edited_engine == "InnoDB"),
                    ("MyISAM", tab.edited_engine == "MyISAM"),
                    ("Memory", tab.edited_engine == "Memory"),
                ];
                if let Some(sel) = toolbar_dropdown(ui, egui::Id::new("edit-engine-dropdown").with(&tab.id), &tab.edited_engine, 100.0, &engine_items) {
                    tab.edited_engine = ["InnoDB", "MyISAM", "Memory"][sel].to_string();
                }
                ui.add_space(8.0);
                ui.label(RichText::new(tr!("字符集:")).color(palette.weak_text));
                let charset_items: Vec<(&str, bool)> = vec![
                    ("utf8mb4", tab.edited_charset == "utf8mb4"),
                    ("utf8", tab.edited_charset == "utf8"),
                    ("latin1", tab.edited_charset == "latin1"),
                    ("ascii", tab.edited_charset == "ascii"),
                ];
                if let Some(sel) = toolbar_dropdown(ui, egui::Id::new("edit-charset-dropdown").with(&tab.id), &tab.edited_charset, 100.0, &charset_items) {
                    tab.edited_charset = ["utf8mb4", "utf8", "latin1", "ascii"][sel].to_string();
                }
                ui.add_space(8.0);
            }
            ui.label(RichText::new(tr!("注释:")).color(palette.weak_text));
            ui.add(egui::TextEdit::singleline(&mut tab.edited_table_comment).desired_width(300.0));
        });
        ui.add_space(6.0);

        // 添加字段 / 插入字段（挨着表格上方，无边框 + hover 高亮）
        ui.horizontal(|ui| {
            if query_toolbar_button(ui, tr!("添加字段"), accent_button_style(colors, fonts.md)).clicked() {
                tab.edited_columns.push(EditableColumn {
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
                let insert_idx = tab.selected_structure_row.unwrap_or(0);
                tab.edited_columns.insert(insert_idx, EditableColumn {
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

        render_editable_structure_grid(ui, tab);
    } else {
        // 只读模式：显示表注释
        if let Some(comment) = &definition.table_comment {
            if !comment.is_empty() {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(tr!("表注释:")).color(palette.weak_text));
                    ui.label(RichText::new(comment).color(palette.text));
                });
                ui.add_space(6.0);
            }
        }
        let str_ctx = ui.ctx().clone();
        render_table_structure_grid(ui, tab, &definition, &str_ctx);
    }

    action
}

/// 编辑模式下的结构表格
fn render_editable_structure_grid(ui: &mut egui::Ui, tab: &mut TableTabState) {
    let palette = mac_ui_palette_from_ui(ui);
    let show_auto_increment = tab.database_kind == DatabaseKind::MySql;
    let show_on_update = tab.database_kind == DatabaseKind::MySql;
    let ctx = ui.ctx().clone();

    let mut structure_col_widths = if tab.structure_col_widths.len() >= 7 {
        tab.structure_col_widths.clone()
    } else {
        tab.structure_resize_drag = None;
        if get_locale() == Locale::En {
            vec![42.0, 200.0, 140.0, 90.0, 140.0, 150.0, 125.0]
        } else {
            vec![42.0, 200.0, 130.0, 85.0, 140.0, 150.0, 115.0]
        }
    };
    if show_auto_increment && structure_col_widths.len() < 8 {
        structure_col_widths.push(110.0);
    }
    if show_on_update && structure_col_widths.len() < 9 {
        structure_col_widths.push(if get_locale() == Locale::En { 150.0 } else { 140.0 });
    }
    if structure_col_widths.len() < 7 + show_auto_increment as usize + show_on_update as usize + 1 {
        structure_col_widths.push(60.0);
    }

    egui::Frame::new()
        .fill(palette.card_bg)
        .stroke(Stroke::NONE)
        .show(ui, |ui| {
            egui::ScrollArea::vertical()
                .id_salt("editable-structure-grid")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
                    let header_y_start = ui.cursor().top();
                    let header_painter = ui.painter().clone();
                    let mut column_right_edges: Vec<f32> = vec![];
                    let mut hovered_header_col_idx: Option<usize> = None;
                    let mut table = TableBuilder::new(ui)
                        .vscroll(false)
                        .striped(false)
                        .resizable(false)
                        .cell_layout(egui::Layout::left_to_right(egui::Align::Center).with_cross_align(egui::Align::Center))
                        .column(egui_extras::Column::initial(structure_col_widths[0]).at_least(42.0))
                        .column(egui_extras::Column::initial(structure_col_widths[1]).at_least(120.0))
                        .column(egui_extras::Column::initial(structure_col_widths[2]).at_least(80.0))
                        .column(egui_extras::Column::initial(structure_col_widths[3]).at_least(50.0))
                        .column(egui_extras::Column::initial(structure_col_widths[4]).at_least(70.0))
                        .column(egui_extras::Column::remainder().at_least(80.0))
                        .column(egui_extras::Column::initial(structure_col_widths[6]).at_least(80.0));
                    if show_auto_increment {
                        table = table.column(egui_extras::Column::initial(structure_col_widths[7]).at_least(80.0));
                    }
                    if show_on_update {
                        let idx = if show_auto_increment { 8 } else { 7 };
                        table = table.column(egui_extras::Column::initial(structure_col_widths[idx]).at_least(80.0));
                    }
                    let delete_idx = structure_col_widths.len() - 1;
                    table = table.column(egui_extras::Column::initial(structure_col_widths[delete_idx]).at_least(50.0));
                    let mut col_idx = 0usize;
                    let table = table
                        .header(30.0, |mut header| {
                            header.col(|ui| {
                                let (_, _, _, _) = table_header_cell(ui, &palette, "#", false, None, false, false, None, false, false);
                                let cell_rect = ui.max_rect();
                                let resize_handle_x = cell_rect.right() - 3.0;
                                let resize_handle_rect = egui::Rect::from_min_max(egui::pos2(resize_handle_x, cell_rect.top()), cell_rect.right_bottom());
                                let pointer_pos = ui.input(|i| i.pointer.latest_pos());
                                let on_resize_handle = pointer_pos.map_or(false, |p| resize_handle_rect.contains(p));
                                let pointer_down = ui.input(|i| i.pointer.primary_down());
                                let just_pressed = ui.input(|i| i.pointer.primary_pressed());
                                let is_resizing_this = tab.structure_resize_drag.as_ref().map_or(false, |(rc, _)| *rc == col_idx);
                                if on_resize_handle || is_resizing_this {
                                    ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeColumn);
                                }
                                if on_resize_handle && just_pressed {
                                    tab.structure_resize_drag = Some((col_idx, pointer_pos.unwrap().x));
                                }
                                if let Some((resize_col, start_x)) = tab.structure_resize_drag {
                                    if resize_col == col_idx && pointer_down {
                                        if let Some(pos) = pointer_pos {
                                            let delta = pos.x - start_x;
                                            if col_idx < structure_col_widths.len() {
                                                structure_col_widths[col_idx] = (structure_col_widths[col_idx] + delta).max(40.0);
                                                tab.structure_resize_drag = Some((col_idx, pos.x));
                                                ui.ctx().request_repaint();
                                            }
                                        }
                                    }
                                }
                                column_right_edges.push(cell_rect.right());
                                if ui.input(|i| i.pointer.hover_pos()).map_or(false, |p| cell_rect.contains(p)) {
                                    hovered_header_col_idx = Some(col_idx);
                                }
                                if col_idx == hovered_header_col_idx.unwrap_or(usize::MAX) {
                                    let y_range = egui::Rangef::new(header_y_start, header_y_start + 30.0);
                                    header_painter.vline(cell_rect.right(), y_range, Stroke::new(1.0, palette.accent_button_stroke));
                                }
                                col_idx += 1;
                            });
                            for title in [tr!("字段名"), tr!("类型"), tr!("非空"), tr!("默认值"), tr!("注释"), tr!("主键")] {
                                header.col(|ui| {
                                    let (_, _, _, _) =
                                        table_header_cell(ui, &palette, title, false, None, false, false, None, false, false);
                                    let cell_rect = ui.max_rect();
                                    let resize_handle_x = cell_rect.right() - 3.0;
                                    let resize_handle_rect = egui::Rect::from_min_max(egui::pos2(resize_handle_x, cell_rect.top()), cell_rect.right_bottom());
                                    let pointer_pos = ui.input(|i| i.pointer.latest_pos());
                                    let on_resize_handle = pointer_pos.map_or(false, |p| resize_handle_rect.contains(p));
                                    let pointer_down = ui.input(|i| i.pointer.primary_down());
                                    let just_pressed = ui.input(|i| i.pointer.primary_pressed());
                                    let is_resizing_this = tab.structure_resize_drag.as_ref().map_or(false, |(rc, _)| *rc == col_idx);
                                    if on_resize_handle || is_resizing_this {
                                        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeColumn);
                                    }
                                    if on_resize_handle && just_pressed {
                                        tab.structure_resize_drag = Some((col_idx, pointer_pos.unwrap().x));
                                    }
                                    if let Some((resize_col, start_x)) = tab.structure_resize_drag {
                                        if resize_col == col_idx && pointer_down {
                                            if let Some(pos) = pointer_pos {
                                                let delta = pos.x - start_x;
                                                if col_idx < structure_col_widths.len() {
                                                    structure_col_widths[col_idx] = (structure_col_widths[col_idx] + delta).max(40.0);
                                                    tab.structure_resize_drag = Some((col_idx, pos.x));
                                                    ui.ctx().request_repaint();
                                                }
                                            }
                                        }
                                    }
                                    column_right_edges.push(cell_rect.right());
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
                            if show_auto_increment {
                                header.col(|ui| {
                                    let (_, _, _, _) =
                                        table_header_cell(ui, &palette, tr!("自增"), false, None, false, false, None, false, false);
                                    let cell_rect = ui.max_rect();
                                    let resize_handle_x = cell_rect.right() - 3.0;
                                    let resize_handle_rect = egui::Rect::from_min_max(egui::pos2(resize_handle_x, cell_rect.top()), cell_rect.right_bottom());
                                    let pointer_pos = ui.input(|i| i.pointer.latest_pos());
                                    let on_resize_handle = pointer_pos.map_or(false, |p| resize_handle_rect.contains(p));
                                    let pointer_down = ui.input(|i| i.pointer.primary_down());
                                    let just_pressed = ui.input(|i| i.pointer.primary_pressed());
                                    let is_resizing_this = tab.structure_resize_drag.as_ref().map_or(false, |(rc, _)| *rc == col_idx);
                                    if on_resize_handle || is_resizing_this {
                                        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeColumn);
                                    }
                                    if on_resize_handle && just_pressed {
                                        tab.structure_resize_drag = Some((col_idx, pointer_pos.unwrap().x));
                                    }
                                    if let Some((resize_col, start_x)) = tab.structure_resize_drag {
                                        if resize_col == col_idx && pointer_down {
                                            if let Some(pos) = pointer_pos {
                                                let delta = pos.x - start_x;
                                                if col_idx < structure_col_widths.len() {
                                                    structure_col_widths[col_idx] = (structure_col_widths[col_idx] + delta).max(40.0);
                                                    tab.structure_resize_drag = Some((col_idx, pos.x));
                                                    ui.ctx().request_repaint();
                                                }
                                            }
                                        }
                                    }
                                    column_right_edges.push(cell_rect.right());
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
                            if show_on_update {
                                header.col(|ui| {
                                    let (_, _, _, _) =
                                        table_header_cell(ui, &palette, tr!("更新时刷新"), false, None, false, false, None, false, false);
                                    let cell_rect = ui.max_rect();
                                    let resize_handle_x = cell_rect.right() - 3.0;
                                    let resize_handle_rect = egui::Rect::from_min_max(egui::pos2(resize_handle_x, cell_rect.top()), cell_rect.right_bottom());
                                    let pointer_pos = ui.input(|i| i.pointer.latest_pos());
                                    let on_resize_handle = pointer_pos.map_or(false, |p| resize_handle_rect.contains(p));
                                    let pointer_down = ui.input(|i| i.pointer.primary_down());
                                    let just_pressed = ui.input(|i| i.pointer.primary_pressed());
                                    let is_resizing_this = tab.structure_resize_drag.as_ref().map_or(false, |(rc, _)| *rc == col_idx);
                                    if on_resize_handle || is_resizing_this {
                                        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeColumn);
                                    }
                                    if on_resize_handle && just_pressed {
                                        tab.structure_resize_drag = Some((col_idx, pointer_pos.unwrap().x));
                                    }
                                    if let Some((resize_col, start_x)) = tab.structure_resize_drag {
                                        if resize_col == col_idx && pointer_down {
                                            if let Some(pos) = pointer_pos {
                                                let delta = pos.x - start_x;
                                                if col_idx < structure_col_widths.len() {
                                                    structure_col_widths[col_idx] = (structure_col_widths[col_idx] + delta).max(40.0);
                                                    tab.structure_resize_drag = Some((col_idx, pos.x));
                                                    ui.ctx().request_repaint();
                                                }
                                            }
                                        }
                                    }
                                    column_right_edges.push(cell_rect.right());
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
                            header.col(|ui| {
                                let (_, _, _, _) =
                                    table_header_cell(ui, &palette, tr!("删除"), false, None, false, false, None, false, false);
                                let cell_rect = ui.max_rect();
                                let resize_handle_x = cell_rect.right() - 3.0;
                                let resize_handle_rect = egui::Rect::from_min_max(egui::pos2(resize_handle_x, cell_rect.top()), cell_rect.right_bottom());
                                let pointer_pos = ui.input(|i| i.pointer.latest_pos());
                                let on_resize_handle = pointer_pos.map_or(false, |p| resize_handle_rect.contains(p));
                                let pointer_down = ui.input(|i| i.pointer.primary_down());
                                let just_pressed = ui.input(|i| i.pointer.primary_pressed());
                                let is_resizing_this = tab.structure_resize_drag.as_ref().map_or(false, |(rc, _)| *rc == col_idx);
                                if on_resize_handle || is_resizing_this {
                                    ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeColumn);
                                }
                                if on_resize_handle && just_pressed {
                                    tab.structure_resize_drag = Some((col_idx, pointer_pos.unwrap().x));
                                }
                                if let Some((resize_col, start_x)) = tab.structure_resize_drag {
                                    if resize_col == col_idx && pointer_down {
                                        if let Some(pos) = pointer_pos {
                                            let delta = pos.x - start_x;
                                            if col_idx < structure_col_widths.len() {
                                                structure_col_widths[col_idx] = (structure_col_widths[col_idx] + delta).max(40.0);
                                                tab.structure_resize_drag = Some((col_idx, pos.x));
                                                ui.ctx().request_repaint();
                                            }
                                        }
                                    }
                                }
                                column_right_edges.push(cell_rect.right());
                                if ui.input(|i| i.pointer.hover_pos()).map_or(false, |p| cell_rect.contains(p)) {
                                    hovered_header_col_idx = Some(col_idx);
                                }
                                if col_idx == hovered_header_col_idx.unwrap_or(usize::MAX) {
                                    let y_range = egui::Rangef::new(header_y_start, header_y_start + 30.0);
                                    header_painter.vline(cell_rect.right(), y_range, Stroke::new(1.0, palette.accent_button_stroke));
                                }
                                col_idx += 1;
                            });
                        });
                    if tab.structure_resize_drag.is_some() && !ctx.input(|i| i.pointer.primary_down()) {
                        tab.structure_resize_drag = None;
                    }
                    tab.structure_col_widths = structure_col_widths;
                    table.body(|mut body| {
                            let mut drop_index: Option<usize> = None;
                            let mut _toggle_nullable: Option<usize> = None;
                            let mut _toggle_pk: Option<usize> = None;

                            // 收集可见列的索引
                            let visible: Vec<usize> = tab
                                .edited_columns
                                .iter()
                                .enumerate()
                                .filter(|(_, c)| !c.is_dropped)
                                .map(|(i, _)| i)
                                .collect();

                            for (visible_idx, &col_idx) in visible.iter().enumerate() {
                                let col = &tab.edited_columns[col_idx];
                                let is_selected = tab.selected_structure_row == Some(col_idx);
                                let _name = col.name.clone();
                                let _data_type = col.data_type.clone();
                                let _default_value = col.default_value.clone();
                                let _comment = col.comment.clone();
                                let _nullable = col.nullable;
                                let _pk = col.primary_key;

                                body.row(28.0, |mut row| {
                                    // 选中行铺选中底色（行号列与其余单元格同色，整行可辨）
                                    let index_fill = if is_selected { selected_field_row_fill(&palette) } else { Color32::TRANSPARENT };
                                    // 序号（可点击选中行）
                                    row.col(|ui| {
                                        let resp = table_index_cell(ui, &palette, index_fill, &format!("{}", visible_idx + 1));
                                        // 点击交替选中/取消
                                        if resp.clicked() {
                                            tab.selected_structure_row = if is_selected { None } else { Some(col_idx) };
                                        }
                                    });
                                    // 字段名
                                    row.col(|ui| {
                                        apply_cell_input_style(ui, is_selected);
                                        let col = &mut tab.edited_columns[col_idx];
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
                                        let rect = ui.max_rect().shrink(4.0);
                                        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect).layout(egui::Layout::left_to_right(egui::Align::Center)));
                                        let type_id = egui::Id::new("edit_table_type").with(col_idx);
                                        let col = &mut tab.edited_columns[col_idx];
                                        render_type_input_with_dropdown(&mut child, &mut col.data_type, type_id, tab.database_kind);
                                    });
                                    // 非空
                                    row.col(|ui| {
                                        apply_cell_input_style(ui, is_selected);
                                        let col = &mut tab.edited_columns[col_idx];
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
                                        let col = &mut tab.edited_columns[col_idx];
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
                                        let col = &mut tab.edited_columns[col_idx];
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
                                        let col = &mut tab.edited_columns[col_idx];
                                        let rect = ui.max_rect();
                                        let center = rect.center();
                                        let cb_rect = egui::Rect::from_center_size(center, egui::vec2(20.0, 20.0));
                                        ui.put(cb_rect, egui::Checkbox::new(&mut col.primary_key, ""));
                                    });
                                    // 自增
                                    if show_auto_increment {
                                        row.col(|ui| {
                                            apply_cell_input_style(ui, is_selected);
                                            let col = &mut tab.edited_columns[col_idx];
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
                                            let col = &mut tab.edited_columns[col_idx];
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
                                            .on_hover_text(tr!("删除字段"))
                                            .clicked()
                                        {
                                            drop_index = Some(col_idx);
                                        }
                                    });
                                });
                            }

                            // 处理删除
                            if let Some(idx) = drop_index {
                                if tab.edited_columns[idx].is_new {
                                    tab.edited_columns.remove(idx);
                                } else {
                                    tab.edited_columns[idx].is_dropped = true;
                                }
                            }
                        });
                });
        });
}

/// 索引面板
fn render_index_table(
    ui: &mut egui::Ui,
    tab: &mut TableTabState,
    existing: &[ExistingIndex],
    palette: &MacUiPalette,
    _ctx: &egui::Context,
) {
    egui::Frame::new()
        .fill(palette.card_bg)
        .stroke(Stroke::NONE)
        .show(ui, |ui| {
        egui::ScrollArea::both()
        .id_salt("indexes-list")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
            let mut delete_pending: Option<usize> = None;
            let mut delete_existing: Option<usize> = None;
            let ctx = ui.ctx().clone();
            let header_y_start = ui.cursor().top();
            let header_painter = ui.painter().clone();
            let mut column_right_edges: Vec<f32> = vec![];
            let mut hovered_header_col_idx: Option<usize> = None;

            let has_method = tab.database_kind != DatabaseKind::MongoDb
                && tab.database_kind != DatabaseKind::Sqlite;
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
                &[tr!("索引名"), tr!("类型"), tr!("方法"), tr!("包含列"), tr!("来源"), tr!("删除")]
            } else {
                &[tr!("索引名"), tr!("类型"), tr!("包含列"), tr!("来源"), tr!("删除")]
            };
            let table = builder.header(30.0, |mut header| {
                    header.col(|ui| {
                        let (_, _, _, _) = table_header_cell(ui, palette, "#", false, None, false, false, None, false, false);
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
                        column_right_edges.push(cell_rect.right());
                        if ui.input(|i| i.pointer.hover_pos()).map_or(false, |p| cell_rect.contains(p)) {
                            hovered_header_col_idx = Some(col_idx);
                        }
                        if col_idx == hovered_header_col_idx.unwrap_or(usize::MAX) {
                            let y_range = egui::Rangef::new(header_y_start, header_y_start + 30.0);
                            header_painter.vline(cell_rect.right(), y_range, Stroke::new(1.0, palette.accent_button_stroke));
                        }
                        col_idx += 1;
                    });
                    for &title in titles {
                        header.col(|ui| {
                            let (_, _, _, _) = table_header_cell(ui, palette, title, false, None, false, false, None, false, false);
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
                            column_right_edges.push(cell_rect.right());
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
                    let mut row_num = 0usize;
                    // 已有索引
                    for (i, idx) in existing.iter().enumerate() {
                        if tab.deleted_indexes.contains(&i) {
                            continue;
                        }
                        row_num += 1;
                        body.row(28.0, |mut row| {
                            row.col(|ui| {
                                let rect = ui.max_rect();
                                paint_table_grid_lines(ui, rect, idx_grid_v, idx_grid_h);
                                let content_rect = rect.shrink2(egui::vec2(4.0, 0.0));
                                let mut child = ui.new_child(egui::UiBuilder::new().max_rect(content_rect).layout(egui::Layout::left_to_right(egui::Align::Center)));
                                child.label(RichText::new(format!("{}", row_num)).size(palette.fonts.xs).color(palette.weak_text));
                            });
                            // 索引名
                            row.col(|ui| {
                                let rect = ui.max_rect();
                                paint_table_grid_lines(ui, rect, idx_grid_v, idx_grid_h);
                                let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect).layout(egui::Layout::left_to_right(egui::Align::Center)));
                                child.add_space(4.0);
                                child.label(RichText::new(&idx.name).size(palette.fonts.base));
                                index_cell_double_click_copy(ui, rect, &idx.name);
                            });
                            // 类型
                            row.col(|ui| {
                                let rect = ui.max_rect();
                                paint_table_grid_lines(ui, rect, idx_grid_v, idx_grid_h);
                                let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect).layout(egui::Layout::left_to_right(egui::Align::Center)));
                                child.add_space(4.0);
                                child.label(RichText::new(&idx.kind).size(palette.fonts.base));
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
                                    child.label(RichText::new(method_text).size(palette.fonts.base));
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
                                child.label(
                                    RichText::new(&cols_text).size(palette.fonts.base),
                                );
                                index_cell_double_click_copy(ui, rect, &cols_text);
                            });
                            // 来源
                            row.col(|ui| {
                                let rect = ui.max_rect();
                                paint_table_grid_lines(ui, rect, idx_grid_v, idx_grid_h);
                                let content_rect = rect.shrink2(egui::vec2(4.0, 0.0));
                                let mut child = ui.new_child(egui::UiBuilder::new().max_rect(content_rect).layout(egui::Layout::left_to_right(egui::Align::Center)));
                                child.label(
                                    RichText::new(tr!("已有")).size(palette.fonts.xs),
                                );
                                index_cell_double_click_copy(ui, rect, tr!("已有"));
                            });
                            // 删除
                            row.col(|ui| {
                                let rect = ui.max_rect();
                                paint_table_grid_lines(ui, rect, idx_grid_v, idx_grid_h);
                                let center = rect.center();
                                let btn_rect = egui::Rect::from_center_size(center, egui::vec2(28.0, 24.0));
                                if ui
                                    .put(btn_rect,
                                        egui::Button::new(RichText::new("🗑").size(palette.fonts.lg))
                                            .fill(Color32::TRANSPARENT)
                                            .stroke(Stroke::NONE),
                                    )
                                    .on_hover_text(tr!("删除索引"))
                                    .clicked()
                                {
                                    delete_existing = Some(i);
                                }
                            });
                        });
                    }

                    // 新增索引
                    for (i, idx) in tab.pending_indexes.iter_mut().enumerate() {
                        body.row(28.0, |mut row| {
                            row.col(|ui| {
                                let rect = ui.max_rect();
                                paint_table_grid_lines(ui, rect, idx_grid_v, idx_grid_h);
                                let center = rect.center();
                                let r = egui::Rect::from_center_size(center, egui::vec2(30.0, 20.0));
                                let mut child = ui.new_child(egui::UiBuilder::new().max_rect(r).layout(egui::Layout::left_to_right(egui::Align::Center).with_main_align(egui::Align::Center)));
                                child.label(RichText::new(format!("{}", row_num + i + 1)).size(palette.fonts.xs).color(palette.index_badge));
                            });
                            row.col(|ui| {
                                let rect = ui.max_rect();
                                paint_table_grid_lines(ui, rect, idx_grid_v, idx_grid_h);
                                let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect).layout(egui::Layout::left_to_right(egui::Align::Center)));
                                child.add_space(4.0);
                                child.label(
                                    RichText::new(&idx.name)
                                        .size(palette.fonts.base)
                                        .color(palette.index_badge),
                                );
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
                                child.label(
                                    RichText::new(&cols_text)
                                        .size(palette.fonts.base)
                                        .color(palette.index_badge),
                                );
                                index_cell_double_click_copy(ui, rect, &cols_text);
                            });
                            // 来源
                            row.col(|ui| {
                                let rect = ui.max_rect();
                                paint_table_grid_lines(ui, rect, idx_grid_v, idx_grid_h);
                                let content_rect = rect.shrink2(egui::vec2(4.0, 0.0));
                                let mut child = ui.new_child(egui::UiBuilder::new().max_rect(content_rect).layout(egui::Layout::left_to_right(egui::Align::Center)));
                                child.label(
                                    RichText::new(tr!("新增")).size(palette.fonts.xs).color(palette.index_badge),
                                );
                                index_cell_double_click_copy(ui, rect, tr!("新增"));
                            });
                            row.col(|ui| {
                                let rect = ui.max_rect();
                                paint_table_grid_lines(ui, rect, idx_grid_v, idx_grid_h);
                                let center = rect.center();
                                let btn_rect = egui::Rect::from_center_size(center, egui::vec2(28.0, 24.0));
                                if ui
                                    .put(btn_rect,
                                        egui::Button::new(RichText::new("🗑").size(palette.fonts.lg))
                                            .fill(Color32::TRANSPARENT)
                                            .stroke(Stroke::NONE),
                                    )
                                    .on_hover_text(tr!("删除索引"))
                                    .clicked()
                                {
                                    delete_pending = Some(i);
                                }
                            });
                        });
                    }

                    // 空状态
                    if existing.iter().enumerate().all(|(i, _)| tab.deleted_indexes.contains(&i))
                        && tab.pending_indexes.is_empty()
                    {
                        body.row(28.0, |mut row| {
                            row.col(|ui| {
                                paint_table_grid_lines(ui, ui.max_rect(), idx_grid_v, idx_grid_h);
                            });
                            row.col(|ui| {
                                paint_table_grid_lines(ui, ui.max_rect(), idx_grid_v, idx_grid_h);
                                ui.label(
                                    RichText::new(tr!("暂无索引"))
                                        .size(palette.fonts.base)
                                        .color(palette.weak_text),
                                );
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
                });

            if let Some(i) = delete_pending {
                tab.pending_indexes.remove(i);
            }
            if let Some(i) = delete_existing {
                tab.deleted_indexes.insert(i);
            }
        });
        });
}

pub(super) fn render_indexes_view(ui: &mut egui::Ui, tab: &mut TableTabState, colors: &ui_theme::ThemeColors, fonts: &ui_theme::FontSizes) -> TabUiAction {
    let palette = mac_ui_palette_from_ui(ui);
    let Some(definition) = tab.definition.clone() else {
        if tab.error.is_none() {
            ui.vertical_centered(|ui| {
                ui.add_space(80.0);
                ui.add(egui::Spinner::new().size(fonts.spinner_size));
                ui.add_space(12.0);
                ui.label(RichText::new(tr!("正在加载索引...")).color(palette.weak_text));
            });
        } else {
            ui.label(tr!("暂无索引信息"));
        }
        return TabUiAction::None;
    };

    // 解析已有索引（仅首次）
    let existing = definition
        .create_sql
        .as_deref()
        .map(parse_indexes_from_create_sql)
        .unwrap_or_default();

    let mut action = TabUiAction::None;

    // 工具栏
    ui.horizontal(|ui| {
        if toolbar_button(ui, tr!("＋ 增加索引"), subtle_button_style(colors, fonts.md)).clicked() {
            tab.add_index_dialog_open = true;
            tab.add_index_needs_focus = true;
            tab.new_index_name.clear();
            tab.new_index_columns.clear();
            tab.new_index_unique = false;
            tab.new_index_kind = default_index_kind(tab.database_kind);
            tab.new_index_method = default_index_method(tab.database_kind);
        }

        let has_changes = !tab.deleted_indexes.is_empty() || !tab.pending_indexes.is_empty();
        if has_changes {
            // SQL 预览切换按钮（保存按钮左侧）
            if toolbar_button(ui, tr!("◉ 语句预览"), accent_muted_button_style(colors, fonts.md)).clicked() {
                tab.show_index_sql_preview = !tab.show_index_sql_preview;
            }

            let sql = generate_index_sql(
                &tab.table,
                &existing,
                &tab.deleted_indexes,
                &tab.pending_indexes,
                tab.database_kind,
            );
            if toolbar_button(ui, tr!("✕ 取消编辑"), danger_button_style(colors, fonts.md)).clicked() {
                tab.pending_indexes.clear();
                tab.deleted_indexes.clear();
                tab.add_index_dialog_open = false;
            }
            if toolbar_button(ui, tr!("💾 保存"), accent_button_style(colors, fonts.md)).clicked() && !sql.is_empty() {
                action = TabUiAction::ExecuteStructureSql(sql);
                tab.pending_indexes.clear();
                tab.deleted_indexes.clear();
                tab.add_index_dialog_open = false;
            }
            ui.label(
                RichText::new(tr!("● 有未保存的修改"))
                    .size(palette.fonts.xs)
                    .color(palette.danger),
            );
        }
    });

    ui.add_space(6.0);

    // 索引列表
    let has_changes = !tab.deleted_indexes.is_empty() || !tab.pending_indexes.is_empty();

    // SQL 预览（上方）
    if tab.show_index_sql_preview && has_changes {
        let sql = generate_index_sql(
            &tab.table,
            &existing,
            &tab.deleted_indexes,
            &tab.pending_indexes,
            tab.database_kind,
        );
        let available_width = ui.available_width();
        egui::Frame::new()
            .fill(palette.card_bg)
            .stroke(Stroke::NONE)
            .inner_margin(egui::Margin::symmetric(8, 6))
            .show(ui, |ui| {
                ui.label(
                    RichText::new(tr!("语句预览"))
                        .size(palette.fonts.xs)
                        .strong()
                        .color(palette.weak_text),
                );
                ui.add_space(4.0);
                if sql.is_empty() {
                    ui.label(
                        RichText::new(tr!("无变更"))
                            .size(palette.fonts.base)
                            .color(palette.weak_text),
                    );
                } else {
                    egui::ScrollArea::vertical()
                        .auto_shrink([false, false])
                        .max_height(200.0)
                        .show(ui, |ui| {
                            ui.set_width(available_width - 24.0);
                            let job = sql_highlight_job_with_word_wrap_from_ui(ui, &sql, available_width - 28.0, Some(tab.database_kind));
                            ui.add(egui::Label::new(job));
                        });
                }
            });
        ui.add_space(6.0);
    }

    // 索引表格
    let idx_ctx = ui.ctx().clone();
    render_index_table(ui, tab, &existing, &palette, &idx_ctx);

    // 增加索引弹窗
    if tab.add_index_dialog_open {
        render_add_index_dialog(ui, tab, &palette.fonts, colors);
    }

    action
}

/// 增加索引弹窗
pub(super) fn render_add_index_dialog(ui: &mut egui::Ui, tab: &mut TableTabState, fonts: &ui_theme::FontSizes, colors: &ui_theme::ThemeColors) {
    let ctx = ui.ctx().clone();
    let dialog_palette = mac_dialog_palette_from_ui(ui);
    // 半透明遮罩
    let screen = ctx.content_rect();
    let backdrop_color = colors.dialog_backdrop;
    egui::Area::new(egui::Id::new("add-index-backdrop").with(&tab.id))
        .order(egui::Order::Background)
        .fixed_pos(screen.left_top())
        .show(&ctx, |ui| {
            ui.allocate_response(screen.size(), egui::Sense::click());
            ui.painter().rect_filled(screen, 0.0, backdrop_color);
        });

    egui::Area::new(egui::Id::new("add-index-dialog").with(&tab.id))
        .order(egui::Order::Foreground)
        .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
        .show(&ctx, |ui| {
            egui::Frame::new()
                .fill(colors.dialog_card_bg)
                .stroke(Stroke::new(1.0, dialog_palette.border))
                .corner_radius(egui::CornerRadius::same(colors.radius_xxl as u8))
                .shadow(egui::epaint::Shadow {
                    offset: [0, 8],
                    blur: 24,
                    spread: 0,
                    color: colors.dialog_card_shadow,
                })
                .inner_margin(egui::Margin::symmetric(24, 20))
                .show(ui, |ui| {
                    apply_mac_dialog_style(ui, dialog_palette);
                    ui.set_width(400.0);
                    ui.spacing_mut().item_spacing = egui::vec2(0.0, 10.0);

                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing = egui::vec2(8.0, 0.0);
                        ui.label(RichText::new(tr!("增加索引")).size(fonts.heading).color(dialog_palette.title).strong());
                    });
                    let label_w = dialog_label_width(ui, &[tr!("索引名："), tr!("类型："), tr!("方法："), tr!("选择列：")]);
                    ui.horizontal(|ui| {
                        dialog_form_label(ui, tr!("索引名："), label_w);
                        let resp = ui.add(egui::TextEdit::singleline(&mut tab.new_index_name).desired_width(f32::INFINITY));
                        if tab.add_index_needs_focus {
                            resp.request_focus();
                            tab.add_index_needs_focus = false;
                        }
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
                    let col_names: Vec<String> = if !tab.edited_columns.is_empty() {
                        tab.edited_columns
                            .iter()
                            .filter(|c| !c.is_dropped)
                            .map(|c| c.name.clone())
                            .collect()
                    } else if let Some(def) = &tab.definition {
                        def.columns.iter().map(|c| c.name.clone()).collect()
                    } else {
                        Vec::new()
                    };
                    egui::ScrollArea::vertical()
                        .auto_shrink([false, false])
                        .max_height(160.0)
                        .show(ui, |ui| {
                            dialog_column_picker(ui, &col_names, &mut tab.new_index_columns);
                        });
                    // 列预览
                    ui.add_space(4.0);
                    let cols: String = tab
                        .new_index_columns
                        .iter()
                        .filter_map(|&i| col_names.get(i).cloned())
                        .collect::<Vec<_>>()
                        .join(",");
                    let preview = cols;
                    let mut preview_ref = preview.as_str();
                    ui.add(
                        egui::TextEdit::multiline(&mut preview_ref)
                            .font(egui::TextStyle::Monospace)
                            .desired_width(f32::INFINITY)
                            .interactive(false),
                    );
                    ui.add_space(8.0);
                    let mut close_dialog = false;
                    ui.horizontal(|ui| {
                        ui.set_width(ui.available_width());
                        ui.add_space(ui.available_width());
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.spacing_mut().item_spacing = egui::vec2(8.0, 0.0);
                            let ok_style = ButtonStyle { min_width: 44.0, min_height: 26.0, ..mini_primary_style(colors, fonts.sm) };
                            let cancel_style = ButtonStyle { min_width: 44.0, min_height: 26.0, ..mini_subtle_style(colors, fonts.sm) };
                            if mini_button(ui, tr!("确定"), ok_style).clicked()
                                && !tab.new_index_name.is_empty()
                                && !tab.new_index_columns.is_empty()
                            {
                                let columns = tab
                                    .new_index_columns
                                    .iter()
                                    .filter_map(|&i| col_names.get(i).cloned())
                                    .collect();
                                tab.pending_indexes.push(PendingIndex {
                                    name: tab.new_index_name.clone(),
                                    columns,
                                    unique: if tab.database_kind == DatabaseKind::MongoDb { tab.new_index_unique } else { tab.new_index_kind == "UNIQUE" },
                                    kind: tab.new_index_kind.clone(),
                                    method: tab.new_index_method.clone(),
                                });
                                close_dialog = true;
                            }
                            if mini_button(ui, tr!("取消"), cancel_style).clicked() {
                                close_dialog = true;
                            }
                        });
                    });
                    if close_dialog {
                        tab.add_index_dialog_open = false;
                        tab.new_index_name.clear();
                        tab.new_index_columns.clear();
                        tab.new_index_unique = false;
                        tab.new_index_kind = default_index_kind(tab.database_kind);
                        tab.new_index_method = default_index_method(tab.database_kind);
                    }
                });
        });
}

pub(super) fn render_definition_sql_view(
    ui: &mut egui::Ui,
    title: &str,
    create_sql: &str,
    colors: &ui_theme::ThemeColors,
    fonts: &ui_theme::FontSizes,
    database_kind: core_domain::DatabaseKind,
) -> Option<String> {
    let palette = mac_ui_palette_from_ui(ui);
    let editor = editor_palette_from_ui(ui);
    let code_font_size = 12.0;
    // DDL 格式化按内容哈希缓存：这个函数每帧都会调用，大表 DDL（几十上百 KB）
    // 每帧重新格式化会明显拖慢界面。
    let formatted_sql = {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        create_sql.hash(&mut hasher);
        let sql_hash = hasher.finish();
        let cache_id = egui::Id::new(("ddl-formatted-sql", title));
        let cached = ui
            .data(|data| data.get_temp::<(u64, String)>(cache_id))
            .filter(|(hash, _)| *hash == sql_hash)
            .map(|(_, sql)| sql);
        match cached {
            Some(sql) => sql,
            None => {
                let sql = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    format_definition_sql(create_sql)
                })) {
                    Ok(sql) => sql,
                    Err(_) => {
                        tracing::error!("format_definition_sql panic, 使用原始SQL");
                        create_sql.to_string()
                    }
                };
                ui.data_mut(|data| data.insert_temp(cache_id, (sql_hash, sql.clone())));
                sql
            }
        }
    };
    let line_count = formatted_sql.lines().count().max(1);
    let viewport_width = ui.available_width().max(0.0);
    let viewport_height = ui.available_height().max(220.0);
    let mut open_in_editor = None;

    egui::Frame::new()
        .fill(palette.card_bg)
        .stroke(Stroke::NONE)
        .show(ui, |ui| {
            ui.set_width(viewport_width);
            ui.set_min_height(viewport_height);

            egui::Frame::new()
                .fill(palette.toolbar_bg)
                .stroke(Stroke::NONE)
                .inner_margin(egui::Margin::symmetric(8, 6))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        let copy_btn = mini_button(ui, tr!("📋 复制"), mini_borderless_style(colors, fonts.sm, colors.subtle_button_text));
                        if copy_btn.clicked() {
                            ui.ctx().copy_text(formatted_sql.clone());
                            show_copied_tooltip(ui, copy_btn.rect.center());
                        }
                        let open_btn = mini_button(ui, tr!("在编辑器中打开"), mini_borderless_style(colors, fonts.sm, colors.subtle_button_text));
                        if open_btn.clicked() {
                            open_in_editor = Some(formatted_sql.clone());
                        }
                    });
                });

            ui.add_space(2.0);

            let code_font_id = FontId::new(code_font_size, FontFamily::Monospace);
            let row_height =
                ui.fonts_mut(|fonts| fonts.row_height(&code_font_id)) + QUERY_EDITOR_LINE_SPACING;
            egui::Frame::new()
                .fill(editor.panel_bg)
                .stroke(Stroke::NONE)
                .show(ui, |ui| {
                    egui::ScrollArea::both()
                        .id_salt(format!("table-ddl-{}", title))
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            egui::Frame::new()
                                .fill(editor.panel_bg)
                                .inner_margin(egui::Margin::symmetric(12, 4))
                                .show(ui, |ui| {
                                    ui.set_min_height(
                                        (line_count as f32 * row_height).max(
                                            ui.available_height(),
                                        ),
                                    );
                                    {
                                        let (dv, lv) = read_theme_variants(ui);
                                        let mut job = sql_highlight_job_with_font_size(
                                            &formatted_sql,
                                            ui.visuals(),
                                            code_font_size,
                                            dv, lv,
                                            Some(database_kind),
                                        );
                                        for section in &mut job.sections {
                                            section.format.line_height = Some(row_height);
                                            section.format.valign = egui::Align::Center;
                                        }
                                        ui.add(egui::Label::new(job)
                                        .wrap_mode(egui::TextWrapMode::Extend));
                                    }
                                });
                        });
                });
        });

    open_in_editor
}

/// 表信息页右侧 DDL 面板内容：对象名 + 复制按钮 + 格式化 DDL（或加载/错误/占位状态）
pub(super) fn render_summary_ddl_panel(
    ui: &mut egui::Ui,
    tab: &TableSummaryTabState,
    colors: &ui_theme::ThemeColors,
    fonts: &ui_theme::FontSizes,
) -> Option<String> {
    let palette = mac_ui_palette_from_ui(ui);
    if let Some(ddl_text) = &tab.ddl_text {
        let title = match &tab.ddl_target {
            Some(DdlTarget::Table(node)) | Some(DdlTarget::Routine(node)) => node.name.clone(),
            None => String::new(),
        };
        render_definition_sql_view(ui, &title, ddl_text, colors, fonts, tab.database_kind)
    } else if tab.ddl_loading {
        ui.vertical_centered(|ui| {
            ui.add_space(40.0);
            ui.add(egui::Spinner::new().size(fonts.spinner_size));
            ui.add_space(8.0);
            ui.label(RichText::new(tr!("正在加载定义...")).color(palette.weak_text));
        });
        None
    } else if let Some(error) = &tab.ddl_error {
        ui.vertical_centered(|ui| {
            ui.add_space(40.0);
            ui.label(RichText::new(format!("{}: {}", tr!("加载失败"), error)).color(palette.danger));
        });
        None
    } else {
        ui.vertical_centered(|ui| {
            ui.add_space(40.0);
            ui.label(RichText::new(tr!("请先在表格中选择一个对象")).color(palette.weak_text));
        });
        None
    }
}

pub(super) fn generate_alter_table_sql(
    table: &TableRef,
    original: &[ColumnDefinition],
    edited: &[EditableColumn],
    new_indexes: &[PendingIndex],
    deleted_existing: &BTreeSet<usize>,
    existing: &[ExistingIndex],
    db_kind: DatabaseKind,
    original_table_comment: Option<&str>,
    edited_table_comment: &str,
    edited_engine: &str,
    edited_charset: &str,
    original_engine: Option<&str>,
    original_charset: Option<&str>,
) -> Result<String, String> {
    let q = |id: &str| quote_identifier(db_kind, id);
    let schema_prefix = match &table.schema {
        Some(s) => format!("{}.", q(s)),
        None => String::new(),
    };
    let full_table = format!("{}{}", schema_prefix, q(&table.table));
    let mut stmts: Vec<String> = Vec::new();

    // 检测原始列名集合
    let _original_names: std::collections::HashSet<&str> =
        original.iter().map(|c| c.name.as_str()).collect();

    // 新增字段
    for (idx, col) in edited.iter().enumerate() {
        if !col.is_new || col.is_dropped {
            continue;
        }
        let mut clause = format!("ALTER TABLE {full_table} ADD COLUMN {} {}", q(&col.name), col.data_type);
        if !col.nullable {
            clause.push_str(" NOT NULL");
        }
        if !col.default_value.is_empty() {
            clause.push_str(&format!(" DEFAULT {}", quote_default_value(&col.default_value)));
        }
        if col.on_update_current_timestamp {
            clause.push_str(" ON UPDATE CURRENT_TIMESTAMP");
        }
        // MySQL: 列注释需随 ADD COLUMN 声明（放在 AFTER 之前）
        if db_kind == DatabaseKind::MySql && !col.comment.is_empty() {
            clause.push_str(&format!(" COMMENT '{}'", col.comment.replace('\'', "''")));
        }
        // MySQL: 添加 AFTER 子句指定位置
        if db_kind == DatabaseKind::MySql {
            // 找到该列前面的第一个非删除列
            let prev_col = edited[..idx].iter().rev().find(|c| !c.is_dropped);
            if let Some(prev) = prev_col {
                clause.push_str(&format!(" AFTER {}", q(&prev.name)));
            }
        }
        stmts.push(clause);
        // Postgres: 新增列注释用独立的 COMMENT ON COLUMN
        if db_kind == DatabaseKind::Postgres && !col.comment.is_empty() {
            stmts.push(format!(
                "COMMENT ON COLUMN {full_table}.{} IS '{}'",
                q(&col.name),
                col.comment.replace('\'', "''")
            ));
        }
    }

    // 删除字段
    for col in edited.iter().filter(|c| c.is_dropped && !c.is_new) {
        stmts.push(format!("ALTER TABLE {full_table} DROP COLUMN {}", q(&col.name)));
    }

    // 修改字段（按 original_name 匹配原始定义）
    for col in edited.iter().filter(|c| !c.is_new && !c.is_dropped) {
        let orig = original.iter().find(|o| o.name == col.original_name);
        let Some(orig) = orig else { continue };

        let name_changed = col.original_name != col.name;
        let type_changed = orig.data_type != col.data_type;
        let nullable_changed = orig.nullable != col.nullable;
        let default_changed =
            orig.default_value.as_deref().unwrap_or("") != col.default_value.as_str();
        let comment_changed =
            orig.comment.as_deref().unwrap_or("") != col.comment.as_str();
        let on_update_changed = orig.on_update_current_timestamp != col.on_update_current_timestamp;
        let pk_changed = orig.primary_key != col.primary_key;
        let auto_increment_changed = orig.auto_increment != col.auto_increment;

        if !name_changed
            && !type_changed
            && !nullable_changed
            && !default_changed
            && !comment_changed
            && !on_update_changed
            && !pk_changed
            && !auto_increment_changed
        {
            continue;
        }
        // SQLite 无法在已有表上改主键/自增；直接报错，避免"保存成功但没改"。
        if db_kind == DatabaseKind::Sqlite && (pk_changed || auto_increment_changed) {
            return Err(tr!(
                "SQLite 不支持修改主键或自增属性，请重建表"
            )
            .to_string());
        }

        // 重命名
        if name_changed {
            match db_kind {
                DatabaseKind::MySql => {
                    // MySQL RENAME COLUMN 需要完整定义，放在 CHANGE 里一起处理
                }
                DatabaseKind::Postgres => {
                    stmts.push(format!(
                        "ALTER TABLE {full_table} RENAME COLUMN {} TO {}",
                        q(&col.original_name), q(&col.name)
                    ));
                }
                DatabaseKind::MongoDb => {}
                DatabaseKind::Sqlite => {
                    // SQLite 3.25+ 支持 RENAME COLUMN
                    stmts.push(format!(
                        "ALTER TABLE {full_table} RENAME COLUMN {} TO {}",
                        q(&col.original_name), q(&col.name)
                    ));
                }
            }
        }

        match db_kind {
            DatabaseKind::MySql => {
                let column_definition_changed = name_changed
                    || type_changed
                    || nullable_changed
                    || default_changed
                    || comment_changed
                    || on_update_changed
                    || auto_increment_changed;
                // MySQL 要求 AUTO_INCREMENT 列必须是键，先加主键再 MODIFY。
                if pk_changed && col.primary_key {
                    stmts.push(format!(
                        "ALTER TABLE {full_table} ADD PRIMARY KEY ({})",
                        q(&col.name)
                    ));
                }
                if name_changed {
                    // CHANGE COLUMN old_name new_name TYPE ...
                    let mut clause = format!(
                        "ALTER TABLE {full_table} CHANGE COLUMN {} {} {}",
                        q(&col.original_name),
                        q(&col.name),
                        col.data_type,
                    );
                    if !col.nullable {
                        clause.push_str(" NOT NULL");
                    } else {
                        clause.push_str(" NULL");
                    }
                    if col.auto_increment {
                        clause.push_str(" AUTO_INCREMENT");
                    }
                    if !col.default_value.is_empty() && !col.auto_increment {
                        clause.push_str(&format!(" DEFAULT {}", quote_default_value(&col.default_value)));
                    }
                    if col.on_update_current_timestamp {
                        clause.push_str(" ON UPDATE CURRENT_TIMESTAMP");
                    }
                    if !col.comment.is_empty() {
                        clause.push_str(&format!(" COMMENT '{}'", col.comment.replace('\'', "''")));
                    }
                    stmts.push(clause);
                } else if column_definition_changed {
                    // MODIFY COLUMN col_name TYPE ...
                    let mut clause = format!(
                        "ALTER TABLE {full_table} MODIFY COLUMN {} {}",
                        q(&col.name),
                        col.data_type,
                    );
                    if !col.nullable {
                        clause.push_str(" NOT NULL");
                    } else {
                        clause.push_str(" NULL");
                    }
                    if col.auto_increment {
                        clause.push_str(" AUTO_INCREMENT");
                    }
                    if !col.default_value.is_empty() && !col.auto_increment {
                        clause.push_str(&format!(" DEFAULT {}", quote_default_value(&col.default_value)));
                    }
                    if col.on_update_current_timestamp {
                        clause.push_str(" ON UPDATE CURRENT_TIMESTAMP");
                    }
                    if !col.comment.is_empty() {
                        clause.push_str(&format!(" COMMENT '{}'", col.comment.replace('\'', "''")));
                    }
                    stmts.push(clause);
                }
                // 去掉自增后再删主键，顺序与上面的添加相反。
                if pk_changed && !col.primary_key {
                    stmts.push(format!("ALTER TABLE {full_table} DROP PRIMARY KEY"));
                }
            }
            DatabaseKind::Postgres => {
                // 改名已在上面处理，这里处理类型/可空/默认值（用新名字）
                if type_changed {
                    stmts.push(format!(
                        "ALTER TABLE {full_table} ALTER COLUMN {} TYPE {}",
                        q(&col.name), col.data_type
                    ));
                }
                if nullable_changed {
                    if col.nullable {
                        stmts.push(format!(
                            "ALTER TABLE {full_table} ALTER COLUMN {} DROP NOT NULL",
                            q(&col.name)
                        ));
                    } else {
                        stmts.push(format!(
                            "ALTER TABLE {full_table} ALTER COLUMN {} SET NOT NULL",
                            q(&col.name)
                        ));
                    }
                }
                if default_changed {
                    if col.default_value.is_empty() {
                        stmts.push(format!(
                            "ALTER TABLE {full_table} ALTER COLUMN {} DROP DEFAULT",
                            q(&col.name)
                        ));
                    } else {
                        stmts.push(format!(
                            "ALTER TABLE {full_table} ALTER COLUMN {} SET DEFAULT {}",
                            q(&col.name), quote_default_value(&col.default_value)
                        ));
                    }
                }
                if auto_increment_changed {
                    if col.auto_increment {
                        stmts.push(format!(
                            "ALTER TABLE {full_table} ALTER COLUMN {} ADD GENERATED BY DEFAULT AS IDENTITY",
                            q(&col.name)
                        ));
                    } else {
                        stmts.push(format!(
                            "ALTER TABLE {full_table} ALTER COLUMN {} DROP IDENTITY IF EXISTS",
                            q(&col.name)
                        ));
                    }
                }
                if pk_changed {
                    if col.primary_key {
                        stmts.push(format!(
                            "ALTER TABLE {full_table} ADD PRIMARY KEY ({})",
                            q(&col.name)
                        ));
                    } else {
                        // 默认约束名；自定义名会在数据库侧明确报错，而不是静默无效。
                        let constraint = format!("{}_pkey", table.table);
                        stmts.push(format!(
                            "ALTER TABLE {full_table} DROP CONSTRAINT {}",
                            q(&constraint)
                        ));
                    }
                }
                // Postgres 无原生 COMMENT ON COLUMN 在 ALTER TABLE 里
                if comment_changed && !col.comment.is_empty() {
                    stmts.push(format!(
                        "COMMENT ON COLUMN {full_table}.{} IS '{}'",
                        q(&col.name),
                        col.comment.replace('\'', "''")
                    ));
                }
            }
            DatabaseKind::MongoDb => {}
            DatabaseKind::Sqlite => {
                // SQLite 不支持 ALTER COLUMN TYPE / SET NOT NULL，仅支持 RENAME COLUMN（上面已处理）
            }
        }
    }

    // 新增索引
    for idx in new_indexes {
        stmts.push(build_index_ddl(db_kind, idx, &full_table, &q));
    }

    // 删除索引
    for &idx in deleted_existing {
        if let Some(idx_def) = existing.get(idx) {
            stmts.push(format!("DROP INDEX {} ON {full_table}", q(&idx_def.name)));
        }
    }

    // 表注释变更
    let orig_comment = original_table_comment.unwrap_or("");
    let new_comment = edited_table_comment.trim();
    if orig_comment != new_comment {
        match db_kind {
            DatabaseKind::MySql => {
                if new_comment.is_empty() {
                    stmts.push(format!("ALTER TABLE {full_table} COMMENT=''"));
                } else {
                    stmts.push(format!("ALTER TABLE {full_table} COMMENT='{}'", new_comment.replace('\'', "''")));
                }
            }
            DatabaseKind::Postgres => {
                let schema_prefix = table.schema.as_deref().unwrap_or("public");
                if new_comment.is_empty() {
                    stmts.push(format!("COMMENT ON TABLE {}.{} IS NULL", quote_identifier(db_kind, schema_prefix), q(&table.table)));
                } else {
                    stmts.push(format!("COMMENT ON TABLE {}.{} IS '{}'", quote_identifier(db_kind, schema_prefix), q(&table.table), new_comment.replace('\'', "''")));
                }
            }
            DatabaseKind::MongoDb => {}
            DatabaseKind::Sqlite => {
                // SQLite 不支持表注释
            }
        }
    }

    // 引擎变更（仅 MySQL）
    if db_kind == DatabaseKind::MySql {
        let orig_engine = original_engine.unwrap_or("");
        if !edited_engine.is_empty() && edited_engine != orig_engine {
            stmts.push(format!("ALTER TABLE {full_table} ENGINE={}", edited_engine));
        }
    }

    // 字符集变更（仅 MySQL）
    if db_kind == DatabaseKind::MySql {
        let orig_charset = original_charset.unwrap_or("");
        if !edited_charset.is_empty() && edited_charset != orig_charset {
            stmts.push(format!("ALTER TABLE {full_table} CONVERT TO CHARACTER SET {}", edited_charset));
        }
    }

    if stmts.is_empty() {
        Ok(String::new())
    } else {
        Ok(format!("{};\n", stmts.join(";\n")))
    }
}

/// 生成 CREATE TABLE SQL（含索引）
pub(super) fn generate_create_table_sql(state: &CreateTableState) -> String {
    let name = state.table_name.trim();
    if name.is_empty() { return String::new(); }
    let db_kind = state.database_kind;

    // MongoDB: 生成 createCollection 命令
    if db_kind == DatabaseKind::MongoDb {
        return format!("db.createCollection(\"{}\")", name.replace('"', "\\\""));
    }

    let q = |id: &str| quote_identifier(db_kind, id);
    let active: Vec<&EditableColumn> = state.columns.iter().filter(|c| !c.is_dropped && !c.name.trim().is_empty()).collect();
    if active.is_empty() { return String::new(); }

    let full_name = match db_kind {
        DatabaseKind::Postgres => {
            let sch = state.schema.as_deref().unwrap_or("public");
            format!("{}.{}", q(sch), q(name))
        }
        DatabaseKind::MySql => q(name),
        DatabaseKind::MongoDb => q(name),
        DatabaseKind::Sqlite => q(name),
    };

    let mut lines = Vec::new();
    let mut pk_cols = Vec::new();
    for col in &active {
        let mut parts = vec![q(&col.name)];
        // SQLite: 仅当列是 auto_increment 且为主键时，列级声明 PRIMARY KEY AUTOINCREMENT
        let sqlite_pk_autoinc = db_kind == DatabaseKind::Sqlite && col.auto_increment && col.primary_key;
        // Postgres: auto_increment → SERIAL / BIGSERIAL
        if col.auto_increment && db_kind == DatabaseKind::Postgres {
            let t = col.data_type.to_ascii_uppercase();
            if t.contains("BIGINT") || t.contains("BIGSERIAL") {
                parts.push("BIGSERIAL".into());
            } else {
                parts.push("SERIAL".into());
            }
        } else if sqlite_pk_autoinc {
            // SQLite 的 AUTOINCREMENT 仅精确搭配 INTEGER PRIMARY KEY 合法，类型归一为 INTEGER
            parts.push("INTEGER".into());
        } else {
            parts.push(col.data_type.clone());
        }
        if !col.nullable { parts.push("NOT NULL".into()); }
        // MySQL: auto_increment 放在最后
        if col.auto_increment && db_kind == DatabaseKind::MySql {
            parts.push("AUTO_INCREMENT".into());
        }
        if !col.default_value.trim().is_empty() && !col.auto_increment {
            parts.push(format!("DEFAULT {}", quote_default_value(&col.default_value)));
        }
        if !col.comment.trim().is_empty() {
            match db_kind {
                DatabaseKind::MySql => parts.push(format!("COMMENT '{}'", col.comment.replace('\'', "''"))),
                _ => {}
            }
        }
        if sqlite_pk_autoinc {
            parts.push("PRIMARY KEY AUTOINCREMENT".into());
        }
        lines.push(format!("    {}", parts.join(" ")));
        if col.primary_key && !sqlite_pk_autoinc { pk_cols.push(q(&col.name)); }
    }
    if !pk_cols.is_empty() {
        lines.push(format!("    PRIMARY KEY ({})", pk_cols.join(", ")));
    }

    let mut sql = format!("CREATE TABLE {} (\n{}\n)", full_name, lines.join(",\n"));

    // MySQL: ENGINE + CHARSET + TABLE COMMENT (放在分号之前)
    if db_kind == DatabaseKind::MySql {
        if !state.engine.is_empty() { sql.push_str(&format!(" ENGINE={}", state.engine)); }
        if !state.charset.is_empty() { sql.push_str(&format!(" DEFAULT CHARSET={}", state.charset)); }
        if !state.table_comment.trim().is_empty() {
            sql.push_str(&format!(" COMMENT='{}'", state.table_comment.replace('\'', "''")));
        }
    }
    sql.push(';');

    // PG: COMMENT ON
    if db_kind == DatabaseKind::Postgres {
        // 表注释
        if !state.table_comment.trim().is_empty() {
            let schema_prefix = state.schema.as_deref().unwrap_or("public");
            sql.push_str(&format!(
                "\nCOMMENT ON TABLE {}.{} IS '{}';",
                q(schema_prefix), q(name), state.table_comment.replace('\'', "''")
            ));
        }
        // 列注释
        for col in &active {
            if !col.comment.trim().is_empty() {
                let schema_prefix = state.schema.as_deref().unwrap_or("public");
                sql.push_str(&format!(
                    "\nCOMMENT ON COLUMN {}.{}.{} IS '{}';",
                    q(schema_prefix), q(name), q(&col.name), col.comment.replace('\'', "''")
                ));
            }
        }
    }

    // 索引
    for idx in &state.pending_indexes {
        sql.push_str(&format!(
            "\n{};",
            build_index_ddl(db_kind, idx, &full_name, &q)
        ));
    }

    sql
}

pub(super) fn format_definition_sql(sql: &str) -> String {
    let trimmed = sql.trim();
    // MongoDB shell 语法：db.xxx.createCollection / db.xxx.createIndex
    if trimmed.starts_with("db.") {
        let formatted: Vec<String> = trimmed
            .split(";\n")
            .filter(|s| !s.trim().is_empty())
            .map(|s| format_mongo_command(s.trim()))
            .collect();
        return formatted.join(";\n");
    }
    if let Some(formatted) = format_create_routine_sql(trimmed) {
        return formatted;
    }
    ensure_sql_statement_semicolon(
        &format_create_table_ddl(sql).unwrap_or_else(|| simple_format_sql(sql)),
    )
}

pub(super) fn ensure_sql_statement_semicolon(sql: &str) -> String {
    let trimmed = sql.trim_end();
    if trimmed.is_empty() || trimmed.ends_with(';') {
        return trimmed.to_string();
    }
    format!("{trimmed};")
}

pub(super) fn format_create_table_ddl(sql: &str) -> Option<String> {
    let trimmed = sql.trim();
    if !trimmed.to_ascii_uppercase().starts_with("CREATE TABLE") {
        return None;
    }

    let open_index = find_top_level_char(trimmed, '(')?;
    let close_index = find_matching_paren(trimmed, open_index)?;
    let header = uppercase_ddl_keywords(
        trimmed[..open_index].trim(),
        &["create", "temporary", "table", "or", "replace", "if", "not", "exists"],
    );
    let body = trimmed[open_index + 1..close_index].trim();
    let suffix = trimmed[close_index + 1..].trim();

    let items = split_top_level_csv(body)
        .into_iter()
        .map(|item| {
            uppercase_ddl_keywords(
                &normalize_ddl_item(&item),
                &[
                    "primary", "key", "unique", "index", "constraint", "foreign", "references",
                    "check", "not", "null", "default", "auto_increment", "comment", "on",
                    "update", "delete", "cascade", "restrict", "set", "fulltext", "spatial",
                ],
            )
        })
        .filter(|item| !item.is_empty())
        .collect::<Vec<_>>();
    if items.is_empty() {
        return None;
    }

    let mut lines = Vec::with_capacity(items.len() + 2);
    lines.push(format!("{header} ("));
    lines.extend(format_ddl_items(&items));
    if !suffix.is_empty() {
        let formatted_suffix = uppercase_ddl_keywords(
            &format_suffix_clause(suffix),
            &[
                "engine", "charset", "character", "collate", "comment", "auto_increment",
                "row_format", "default", "set", "partition", "by",
            ],
        );
        if formatted_suffix.contains('\n') {
            lines.push(")".to_string());
            lines.push(formatted_suffix);
        } else {
            lines.push(format!(") {formatted_suffix}"));
        }
    } else {
        lines.push(")".to_string());
    }
    let mut output = lines.join("\n");
    // format_suffix_clause 会吞掉结尾分号，这里补回，避免美化后多条语句粘连
    if trimmed.ends_with(';') && !output.trim_end().ends_with(';') {
        output.push(';');
    }
    Some(output)
}

/// 在引号外把匹配的 DDL 关键字转大写；字符串/标识符内容保持不变。
fn uppercase_ddl_keywords(text: &str, keywords: &[&str]) -> String {
    let mut output = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    let mut quote: Option<char> = None;
    while let Some(ch) = chars.next() {
        if let Some(active) = quote {
            output.push(ch);
            if ch == '\\' {
                if let Some(next) = chars.next() {
                    output.push(next);
                }
            } else if ch == active {
                quote = None;
            }
            continue;
        }
        match ch {
            '\'' | '"' | '`' => {
                quote = Some(ch);
                output.push(ch);
            }
            _ if ch.is_ascii_alphabetic() || ch == '_' => {
                let mut word = String::from(ch);
                while let Some(&next) = chars.peek() {
                    if next.is_ascii_alphanumeric() || next == '_' {
                        word.push(next);
                        chars.next();
                    } else {
                        break;
                    }
                }
                if keywords.iter().any(|keyword| keyword.eq_ignore_ascii_case(&word)) {
                    output.push_str(&word.to_ascii_uppercase());
                } else {
                    output.push_str(&word);
                }
            }
            _ => output.push(ch),
        }
    }
    output
}

pub(super) fn format_create_routine_sql(sql: &str) -> Option<String> {
    let upper = sql.to_ascii_uppercase();
    let is_routine = upper.starts_with("CREATE DEFINER=")
        || upper.starts_with("CREATE PROCEDURE")
        || upper.starts_with("CREATE FUNCTION")
        || upper.starts_with("CREATE OR REPLACE PROCEDURE")
        || upper.starts_with("CREATE OR REPLACE FUNCTION");
    if !is_routine {
        return None;
    }

    let begin_pos = find_keyword_pos(sql, "BEGIN")?;
    let end_pos = find_matching_end(sql, begin_pos + 5)?;

    let header = sql[..begin_pos].trim();
    let body = sql[begin_pos + 5..end_pos].trim();
    let after_end = sql[end_pos + 3..].trim();

    let mut lines: Vec<String> = Vec::new();

    let header_lines = format_routine_header(header);
    lines.extend(header_lines);

    lines.push("BEGIN".to_string());

    let formatted_body = format_routine_body(body);
    lines.extend(formatted_body.lines().map(|l| l.to_string()));

    if after_end.is_empty() {
        lines.push("END;".to_string());
    } else {
        lines.push(format!("END {}", after_end));
    }

    Some(lines.join("\n"))
}

/// 在 sql 中查找独立关键字的位置（忽略引号内和标识符内的匹配）
pub(super) fn find_keyword_pos(sql: &str, keyword: &str) -> Option<usize> {
    let kw_upper = keyword.to_ascii_uppercase();
    let kw_bytes = kw_upper.as_bytes();
    let bytes = sql.as_bytes();
    let upper_sql = sql.to_ascii_uppercase();
    let upper_bytes = upper_sql.as_bytes();
    let mut i = 0;
    while i + kw_bytes.len() <= bytes.len() {
        let b = bytes[i];
        // 跳过单引号字符串
        if b == b'\'' {
            i += 1;
            while i < bytes.len() {
                if bytes[i] == b'\'' {
                    if i + 1 < bytes.len() && bytes[i + 1] == b'\'' { i += 2; continue; }
                    i += 1; break;
                }
                i += 1;
            }
            continue;
        }
        // 跳过双引号字符串
        if b == b'"' {
            i += 1;
            while i < bytes.len() {
                if bytes[i] == b'"' {
                    if i + 1 < bytes.len() && bytes[i + 1] == b'"' { i += 2; continue; }
                    i += 1; break;
                }
                i += 1;
            }
            continue;
        }
        // 跳过行注释
        if b == b'-' && i + 1 < bytes.len() && bytes[i + 1] == b'-' {
            i += 2;
            while i < bytes.len() && bytes[i] != b'\n' { i += 1; }
            continue;
        }
        // 跳过块注释
        if b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'*' {
            i += 2;
            while i + 1 < bytes.len() {
                if bytes[i] == b'*' && bytes[i + 1] == b'/' { i += 2; break; }
                i += 1;
            }
            continue;
        }
        if upper_bytes[i..].starts_with(kw_bytes) {
            let before_ok = i == 0 || !bytes[i - 1].is_ascii_alphanumeric() && bytes[i - 1] != b'_';
            let after_pos = i + kw_bytes.len();
            let after_ok = after_pos >= bytes.len() || !bytes[after_pos].is_ascii_alphanumeric() && bytes[after_pos] != b'_';
            if before_ok && after_ok {
                return Some(i);
            }
        }
        i += 1;
    }
    None
}

/// 从指定位置之后找到与第一个 BEGIN 匹配的 END（支持嵌套 BEGIN...END）
pub(super) fn find_matching_end(sql: &str, search_from: usize) -> Option<usize> {
    let bytes = sql.as_bytes();
    let upper_sql = sql.to_ascii_uppercase();
    let upper_bytes = upper_sql.as_bytes();
    let mut depth = 1i32;
    let mut i = search_from;
    let max_iter = bytes.len().min(100_000); // 安全限制，防止无限循环
    let mut iter_count = 0usize;
    while i + 2 < bytes.len() && iter_count < max_iter {
        iter_count += 1;
        let b = bytes[i];
        // 跳过单引号字符串
        if b == b'\'' {
            i += 1;
            while i < bytes.len() {
                if bytes[i] == b'\'' {
                    if i + 1 < bytes.len() && bytes[i + 1] == b'\'' { i += 2; continue; }
                    i += 1; break;
                }
                i += 1;
            }
            continue;
        }
        // 跳过双引号字符串
        if b == b'"' {
            i += 1;
            while i < bytes.len() {
                if bytes[i] == b'"' {
                    if i + 1 < bytes.len() && bytes[i + 1] == b'"' { i += 2; continue; }
                    i += 1; break;
                }
                i += 1;
            }
            continue;
        }
        // 跳过行注释
        if b == b'-' && i + 1 < bytes.len() && bytes[i + 1] == b'-' {
            i += 2;
            while i < bytes.len() && bytes[i] != b'\n' { i += 1; }
            continue;
        }
        // 跳过块注释
        if b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'*' {
            i += 2;
            while i + 1 < bytes.len() {
                if bytes[i] == b'*' && bytes[i + 1] == b'/' { i += 2; break; }
                i += 1;
            }
            continue;
        }
        if upper_bytes[i..].starts_with(b"BEGIN") {
            let before_ok = i == 0 || !bytes[i - 1].is_ascii_alphanumeric() && bytes[i - 1] != b'_';
            let after = i + 5;
            if before_ok && (after >= bytes.len() || !bytes[after].is_ascii_alphanumeric() && bytes[after] != b'_') {
                depth += 1;
                i += 5;
                continue;
            }
        }
        if upper_bytes[i..].starts_with(b"END") {
            let before_ok = i == 0 || !bytes[i - 1].is_ascii_alphanumeric() && bytes[i - 1] != b'_';
            let after = i + 3;
            if before_ok && (after >= bytes.len() || !bytes[after].is_ascii_alphanumeric() && bytes[after] != b'_') {
                depth -= 1;
                if depth == 0 {
                    return Some(i);
                }
                i += 3;
                continue;
            }
        }
        i += 1;
    }
    None
}

/// 格式化存储过程/函数体，支持嵌套 BEGIN...END 的缩进
pub(super) fn format_routine_body(body: &str) -> String {
    let stmts: Vec<&str> = body
        .split(';')
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .collect();

    let mut lines: Vec<String> = Vec::new();
    let mut indent = 1; // BEGIN 块内默认缩进 1 级（4 空格）

    for stmt in &stmts {
        let upper = stmt.to_ascii_uppercase();
        let trimmed_stmt = stmt.trim();

        // 遇到 END 时先减缩进
        let ends_block = upper.starts_with("END")
            && (trimmed_stmt.len() == 3
                || !trimmed_stmt.as_bytes()[3].is_ascii_alphanumeric()
                    && trimmed_stmt.as_bytes()[3] != b'_');

        if ends_block && indent > 0 {
            indent -= 1;
        }

        let prefix = "    ".repeat(indent);
        lines.push(format!("{}{};", prefix, trimmed_stmt));

        // 遇到 BEGIN / THEN / ELSE 时加缩进（THEN/ELSE 后的语句块）
        let begins_block = upper.starts_with("BEGIN")
            && (trimmed_stmt.len() == 5
                || !trimmed_stmt.as_bytes()[5].is_ascii_alphanumeric()
                    && trimmed_stmt.as_bytes()[5] != b'_');

        if begins_block {
            indent += 1;
        }
    }

    lines.join("\n")
}

/// 格式化 CREATE PROCEDURE/FUNCTION 头部，在 RETURNS / READS / MODIFIES / DETERMINISTIC / NOT DETERMINISTIC / COMMENT / LANGUAGE 前换行
pub(super) fn format_routine_header(header: &str) -> Vec<String> {
    let clause_starts = [
        "RETURNS ", "RETURNS\t",
        "LANGUAGE ", "LANGUAGE\t",
        "DETERMINISTIC",
        "NOT DETERMINISTIC",
        "READS SQL DATA",
        "MODIFIES SQL DATA",
        "NO SQL",
        "CONTAINS SQL",
        "SQL SECURITY ",
        "SQL SECURITY\t",
        "COMMENT ",
    ];

    let mut lines: Vec<String> = Vec::new();
    let mut remaining = header;

    // 提取 CREATE ... PROCEDURE/FUNCTION `name`(params) 部分
    // 找到参数列表结束的右括号
    let bytes = remaining.as_bytes();
    let mut depth = 0i32;
    let mut split_pos = None;
    for (i, &b) in bytes.iter().enumerate() {
        if b == b'(' {
            depth += 1;
        } else if b == b')' {
            depth -= 1;
            if depth == 0 {
                split_pos = Some(i + 1);
                break;
            }
        }
    }

    if let Some(pos) = split_pos {
        let sig = remaining[..pos].trim();
        lines.push(sig.to_string());
        remaining = remaining[pos..].trim();
    } else {
        // 无参数列表，直接取第一行
        lines.push(remaining.to_string());
        return lines;
    }

    // 按特征子句分割剩余部分
    let mut boundaries: Vec<usize> = Vec::new();
    for clause in &clause_starts {
        let mut search_from = 0;
        while let Some(idx) = remaining[search_from..].find(clause) {
            let abs_idx = search_from + idx;
            let before_ok = abs_idx == 0
                || !remaining.as_bytes()[abs_idx - 1].is_ascii_alphanumeric()
                    && remaining.as_bytes()[abs_idx - 1] != b'_';
            if before_ok {
                boundaries.push(abs_idx);
            }
            search_from = abs_idx + clause.len();
        }
    }
    boundaries.sort_unstable();
    boundaries.dedup();

    if boundaries.is_empty() {
        if !remaining.is_empty() {
            lines.push(format!("    {}", remaining));
        }
    } else {
        for (i, &pos) in boundaries.iter().enumerate() {
            let end = boundaries.get(i + 1).copied().unwrap_or(remaining.len());
            let chunk = remaining[pos..end].trim();
            if !chunk.is_empty() {
                lines.push(format!("    {}", chunk));
            }
        }
    }

    lines
}

pub(super) fn find_top_level_char(sql: &str, target: char) -> Option<usize> {
    let mut depth = 0usize;
    let mut quote = None;
    let mut escape = false;

    for (index, ch) in sql.char_indices() {
        if let Some(active_quote) = quote {
            if escape {
                escape = false;
                continue;
            }
            if ch == '\\' {
                escape = true;
                continue;
            }
            if ch == active_quote {
                quote = None;
            }
            continue;
        }

        match ch {
            '\'' | '"' | '`' => quote = Some(ch),
            '(' => {
                if ch == target && depth == 0 {
                    return Some(index);
                }
                depth += 1;
            }
            ')' => depth = depth.saturating_sub(1),
            _ if ch == target && depth == 0 => return Some(index),
            _ => {}
        }
    }

    None
}

pub(super) fn find_matching_paren(sql: &str, open_index: usize) -> Option<usize> {
    let mut depth = 0usize;
    let mut quote = None;
    let mut escape = false;

    for (index, ch) in sql[open_index..].char_indices() {
        let absolute_index = open_index + index;
        if let Some(active_quote) = quote {
            if escape {
                escape = false;
                continue;
            }
            if ch == '\\' {
                escape = true;
                continue;
            }
            if ch == active_quote {
                quote = None;
            }
            continue;
        }

        match ch {
            '\'' | '"' | '`' => quote = Some(ch),
            '(' => depth += 1,
            ')' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Some(absolute_index);
                }
            }
            _ => {}
        }
    }

    None
}

pub(super) fn split_top_level_csv(body: &str) -> Vec<String> {
    let mut items = Vec::new();
    let mut current = String::new();
    let mut depth = 0usize;
    let mut quote = None;
    let mut escape = false;

    for ch in body.chars() {
        if let Some(active_quote) = quote {
            current.push(ch);
            if escape {
                escape = false;
                continue;
            }
            if ch == '\\' {
                escape = true;
                continue;
            }
            if ch == active_quote {
                quote = None;
            }
            continue;
        }

        match ch {
            '\'' | '"' | '`' => {
                quote = Some(ch);
                current.push(ch);
            }
            '(' => {
                depth += 1;
                current.push(ch);
            }
            ')' => {
                depth = depth.saturating_sub(1);
                current.push(ch);
            }
            ',' if depth == 0 => {
                let item = current.trim();
                if !item.is_empty() {
                    items.push(item.to_string());
                }
                current.clear();
            }
            _ => current.push(ch),
        }
    }

    let tail = current.trim();
    if !tail.is_empty() {
        items.push(tail.to_string());
    }
    items
}

pub(super) fn normalize_ddl_item(item: &str) -> String {
    item.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub(super) fn format_suffix_clause(suffix: &str) -> String {
    let statements: Vec<String> = suffix
        .split(';')
        .map(|s| s.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|s| !s.is_empty())
        .collect();
    if statements.len() <= 1 {
        return statements.into_iter().next().unwrap_or_default();
    }
    statements.join(";\n")
}

pub(super) fn format_ddl_items(items: &[String]) -> Vec<String> {
    let parsed_items = items
        .iter()
        .map(|item| parse_ddl_item(item))
        .collect::<Vec<_>>();
    let item_count = parsed_items.len();

    parsed_items
        .into_iter()
        .enumerate()
        .map(|(index, item)| {
            let suffix = if index == item_count.saturating_sub(1) {
                ""
            } else {
                ","
            };
            match item {
                ParsedDdlItem::Column {
                    name,
                    data_type,
                    modifiers,
                } => {
                    let mut line = format!("  {name} {data_type}");
                    if !modifiers.is_empty() {
                        line.push(' ');
                        line.push_str(&modifiers);
                    }
                    line.push_str(suffix);
                    line
                }
                ParsedDdlItem::Constraint(value) => format!("  {value}{suffix}"),
            }
        })
        .collect()
}

pub(super) fn parse_ddl_item(item: &str) -> ParsedDdlItem {
    if is_ddl_constraint_item(item) {
        return ParsedDdlItem::Constraint(item.to_string());
    }

    let tokens = item.split(' ').collect::<Vec<_>>();
    if tokens.len() < 2 {
        return ParsedDdlItem::Constraint(item.to_string());
    }

    let name = tokens[0].to_string();
    let mut type_parts = Vec::new();
    let mut rest_index = tokens.len();
    for (index, token) in tokens.iter().enumerate().skip(1) {
        if is_ddl_modifier_token(token) {
            rest_index = index;
            break;
        }
        type_parts.push(*token);
    }

    if type_parts.is_empty() {
        return ParsedDdlItem::Constraint(item.to_string());
    }

    ParsedDdlItem::Column {
        name,
        data_type: type_parts.join(" "),
        modifiers: tokens[rest_index..].join(" "),
    }
}

pub(super) fn is_ddl_constraint_item(item: &str) -> bool {
    let upper = item.to_ascii_uppercase();
    upper.starts_with("PRIMARY KEY")
        || upper.starts_with("UNIQUE KEY")
        || upper.starts_with("KEY ")
        || upper.starts_with("INDEX ")
        || upper.starts_with("CONSTRAINT ")
        || upper.starts_with("FOREIGN KEY")
        || upper.starts_with("CHECK ")
}

pub(super) fn is_ddl_modifier_token(token: &str) -> bool {
    matches!(
        token.to_ascii_uppercase().as_str(),
        "NOT"
            | "NULL"
            | "DEFAULT"
            | "COMMENT"
            | "AUTO_INCREMENT"
            | "PRIMARY"
            | "UNIQUE"
            | "KEY"
            | "REFERENCES"
            | "COLLATE"
            | "CHARACTER"
            | "GENERATED"
            | "AS"
            | "ON"
            | "USING"
            | "CHECK"
            | "CONSTRAINT"
    )
}

/// 生成 ALTER TABLE SQL，对比原始定义与编辑态
/// 对 DEFAULT 值加引号（字符串值需要加引号，关键字和数字不需要）
pub(super) fn quote_default_value(val: &str) -> String {
    let val = val.trim();
    if val.is_empty() {
        return String::new();
    }
    let upper = val.to_ascii_uppercase();
    // SQL 关键字不需要引号
    let keywords = &[
        "NULL", "CURRENT_TIMESTAMP", "CURRENT_DATE", "CURRENT_TIME",
        "NOW()", "LOCALTIMESTAMP", "LOCALTIME",
    ];
    if keywords.contains(&upper.as_str()) {
        return val.to_string();
    }
    // 纯数字不需要引号（含负数和小数）
    if val.parse::<f64>().is_ok() {
        return val.to_string();
    }
    // 已经带引号的值
    if (val.starts_with('\'') && val.ends_with('\''))
        || (val.starts_with('"') && val.ends_with('"'))
    {
        return val.to_string();
    }
    // 其他：加单引号
    format!("'{}'", val.replace('\'', "''"))
}

/// 从 CREATE TABLE SQL 中解析索引定义（MySQL 语法）
pub(super) fn parse_indexes_from_create_sql(create_sql: &str) -> Vec<ExistingIndex> {
    let mut indexes = Vec::new();
    for line in create_sql.lines() {
        let trimmed = line.trim().trim_end_matches(';').trim_end_matches(',');

        // MongoDB: db.collection.createIndex({...}, {name: "...", unique: true})
        if trimmed.contains(".createIndex(") {
            if let Some(idx) = parse_mongo_create_index(trimmed) {
                indexes.push(idx);
            }
            continue;
        }

        // PostgreSQL: CREATE [UNIQUE] INDEX name ON schema.table [USING method] (cols)
        if let Some(idx) = parse_pg_create_index(trimmed) {
            indexes.push(idx);
            continue;
        }

        let upper = trimmed.to_ascii_uppercase();

        // 跳过 PRIMARY KEY
        if upper.starts_with("PRIMARY KEY") || upper.starts_with("PRIMARY  KEY") {
            continue;
        }

        let (kind, rest) = if upper.starts_with("UNIQUE KEY") {
            ("UNIQUE", trimmed["UNIQUE KEY".len()..].trim())
        } else if upper.starts_with("UNIQUE INDEX") {
            ("UNIQUE", trimmed["UNIQUE INDEX".len()..].trim())
        } else if upper.starts_with("FULLTEXT KEY") {
            ("FULLTEXT", trimmed["FULLTEXT KEY".len()..].trim())
        } else if upper.starts_with("FULLTEXT INDEX") {
            ("FULLTEXT", trimmed["FULLTEXT INDEX".len()..].trim())
        } else if upper.starts_with("SPATIAL KEY") {
            ("SPATIAL", trimmed["SPATIAL KEY".len()..].trim())
        } else if upper.starts_with("SPATIAL INDEX") {
            ("SPATIAL", trimmed["SPATIAL INDEX".len()..].trim())
        } else if upper.starts_with("KEY") {
            ("NORMAL", trimmed["KEY".len()..].trim())
        } else if upper.starts_with("INDEX") {
            ("NORMAL", trimmed["INDEX".len()..].trim())
        } else {
            continue;
        };

        // rest: "`index_name` (`col1`, `col2`) USING BTREE"
        let Some(open) = rest.find('(') else { continue };
        let name = rest[..open].trim().trim_matches('`').trim_matches('"');
        let after_open = &rest[open + 1..];
        let Some(close) = after_open.find(')') else { continue };
        let cols_str = &after_open[..close];
        let columns: Vec<String> = cols_str
            .split(',')
            .map(|c| c.trim().trim_matches('`').trim_matches('"').to_string())
            .collect();

        // 解析索引类型：USING BTREE / USING HASH
        let after_paren = &after_open[close + 1..];
        let index_type = if let Some(pos) = after_paren.to_ascii_uppercase().find("USING") {
            let t = after_paren[pos + 5..].trim().split_whitespace().next().unwrap_or("BTREE");
            t.to_ascii_uppercase()
        } else {
            "BTREE".to_string()
        };

        if !name.is_empty() && !columns.is_empty() {
            indexes.push(ExistingIndex {
                name: name.to_string(),
                columns,
                unique: kind == "UNIQUE",
                kind: kind.to_string(),
                method: index_type,
            });
        }
    }
    indexes
}

/// 解析单行 MongoDB createIndex 命令
pub(super) fn parse_mongo_create_index(line: &str) -> Option<ExistingIndex> {
    // 格式: db.<coll>.createIndex({"col": 1, ...}, {name: "...", unique: true})
    let start = line.find(".createIndex(")?;
    let args = &line[start + ".createIndex(".len()..];
    let args = args.strip_suffix(')').unwrap_or(args);

    // 按顶层 {} 拆分参数
    let mut parts = Vec::new();
    let mut depth = 0i32;
    let mut part_start = 0;
    for (i, b) in args.bytes().enumerate() {
        match b {
            b'{' => {
                if depth == 0 {
                    part_start = i;
                }
                depth += 1;
            }
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    parts.push(&args[part_start..=i]);
                }
            }
            _ => {}
        }
    }

    // 第一个 {} 是 keys 文档，第二个是 options
    let keys_doc = parts.first()?;
    let options_doc = parts.get(1);

    // 解析 keys: {"col1": 1, "col2": -1} 或 {"field": "text"}
    let keys_inner = keys_doc.strip_prefix('{')?.strip_suffix('}')?;
    let mut columns = Vec::new();
    let mut kind = String::from("REGULAR");
    for entry in keys_inner.split(',') {
        let Some((k, v)) = entry.split_once(':') else { continue };
        let k = k.trim().trim_matches('"').trim_matches('\'');
        if k.is_empty() { continue; }
        columns.push(k.to_string());
        let v = v.trim().trim_matches('"').trim_matches('\'');
        if v != "1" && v != "-1" && !v.is_empty() {
            kind = v.to_uppercase();
        }
    }

    // 解析 options: {name: "...", unique: true}
    let mut name = String::new();
    let mut unique = false;
    if let Some(doc) = options_doc {
        let inner = doc.strip_prefix('{').unwrap_or(doc).strip_suffix('}').unwrap_or("");
        for entry in inner.split(',') {
            let entry = entry.trim();
            if let Some((k, v)) = entry.split_once(':') {
                let k = k.trim();
                let v = v.trim();
                if k == "name" {
                    name = v.trim_matches('"').trim_matches('\'').to_string();
                } else if k == "unique" {
                    unique = v == "true";
                }
            }
        }
    }

    if columns.is_empty() {
        return None;
    }
    if name.is_empty() {
        name = columns.join("_");
    }

    Some(ExistingIndex {
        name,
        columns,
        unique,
        kind,
        method: String::new(),
    })
}

/// 解析 PostgreSQL CREATE [UNIQUE] INDEX 语句
pub(super) fn parse_pg_create_index(line: &str) -> Option<ExistingIndex> {
    let upper = line.to_ascii_uppercase();
    let (unique, rest) = if upper.starts_with("CREATE UNIQUE INDEX ") {
        (true, &line["CREATE UNIQUE INDEX ".len()..])
    } else if upper.starts_with("CREATE INDEX ") {
        (false, &line["CREATE INDEX ".len()..])
    } else {
        return None;
    };
    // rest: "idx_name ON schema.table [USING method] (col1, col2)"
    let on_pos = rest.to_ascii_uppercase().find(" ON ")?;
    let name = rest[..on_pos].trim();
    let after_on = &rest[on_pos + 4..].trim();
    // 跳过 schema.table 部分，找到 ( 或 USING
    let cols_start = after_on.find('(')?;
    let cols_part = &after_on[cols_start..];
    let cols_inner = cols_part.strip_prefix('(')?.strip_suffix(')')?;
    let columns: Vec<String> = cols_inner
        .split(',')
        .map(|c| c.trim().trim_matches('"').to_string())
        .filter(|c| !c.is_empty())
        .collect();
    let before_cols = &after_on[..cols_start];
    let method = if let Some(pos) = before_cols.to_ascii_uppercase().find("USING ") {
        before_cols[pos + 6..]
            .trim()
            .split_whitespace()
            .next()
            .unwrap_or("BTREE")
            .to_ascii_uppercase()
    } else {
        "BTREE".to_string()
    };
    if name.is_empty() || columns.is_empty() {
        return None;
    }
    Some(ExistingIndex {
        name: name.to_string(),
        columns,
        unique,
        kind: if unique { "UNIQUE".to_string() } else { "NORMAL".to_string() },
        method,
    })
}

/// 各数据库可选索引类型（kind）
pub(super) fn index_kind_options(db_kind: DatabaseKind) -> &'static [&'static str] {
    match db_kind {
        DatabaseKind::MySql => &["NORMAL", "UNIQUE", "FULLTEXT", "SPATIAL"],
        DatabaseKind::Postgres | DatabaseKind::Sqlite => &["NORMAL", "UNIQUE"],
        DatabaseKind::MongoDb => &["1", "-1", "text", "hashed", "2dsphere"],
    }
}

/// 各数据库可选索引方法（method）
pub(super) fn index_method_options(db_kind: DatabaseKind) -> &'static [&'static str] {
    match db_kind {
        DatabaseKind::MySql => &["BTREE", "HASH", "RTREE"],
        DatabaseKind::Postgres => &["btree", "hash", "gist", "gin", "brin"],
        DatabaseKind::MongoDb | DatabaseKind::Sqlite => &[],
    }
}

/// 新建索引的默认类型
pub(super) fn default_index_kind(db_kind: DatabaseKind) -> String {
    match db_kind {
        DatabaseKind::MongoDb => "1".to_string(),
        _ => "NORMAL".to_string(),
    }
}

/// 新建索引的默认方法
pub(super) fn default_index_method(db_kind: DatabaseKind) -> String {
    match db_kind {
        DatabaseKind::MySql => "BTREE".to_string(),
        DatabaseKind::Postgres => "btree".to_string(),
        _ => String::new(),
    }
}

/// 生成单条 CREATE INDEX 语句（不含分号）。按数据库拼装 kind 前缀与 USING 子句。
/// MySQL：USING 在列后；FULLTEXT/SPATIAL 不输出 USING。PG：USING 在列前。SQLite/Mongo 无 USING。
pub(super) fn build_index_ddl(
    db_kind: DatabaseKind,
    idx: &PendingIndex,
    full_table: &str,
    q: &impl Fn(&str) -> String,
) -> String {
    let cols = idx.columns.iter().map(|c| q(c)).collect::<Vec<_>>().join(", ");
    let name = q(&idx.name);
    let (kind_kw, using) = match db_kind {
        DatabaseKind::MySql => {
            let kw = match idx.kind.as_str() {
                "UNIQUE" => "UNIQUE ",
                "FULLTEXT" => "FULLTEXT ",
                "SPATIAL" => "SPATIAL ",
                _ => "",
            };
            let u = if !idx.method.is_empty() && idx.kind != "FULLTEXT" && idx.kind != "SPATIAL" {
                format!(" USING {}", idx.method)
            } else {
                String::new()
            };
            (kw, u)
        }
        DatabaseKind::Postgres => {
            let kw = if idx.kind == "UNIQUE" { "UNIQUE " } else { "" };
            let u = if !idx.method.is_empty() {
                format!(" USING {}", idx.method)
            } else {
                String::new()
            };
            (kw, u)
        }
        DatabaseKind::MongoDb | DatabaseKind::Sqlite => {
            let kw = if idx.kind == "UNIQUE" { "UNIQUE " } else { "" };
            (kw, String::new())
        }
    };
    // MySQL：USING 在列后；PG 等：USING 在列前（无 USING 时两者等价）
    let tail = if db_kind == DatabaseKind::MySql && !using.is_empty() {
        format!(" ({cols}){using}")
    } else {
        format!("{using} ({cols})")
    };
    format!("CREATE {kind_kw}INDEX {name} ON {full_table}{tail}")
}

/// 生成索引变更 SQL（CREATE / DROP INDEX）
pub(super) fn generate_index_sql(
    table: &TableRef,
    existing: &[ExistingIndex],
    deleted: &BTreeSet<usize>,
    new_indexes: &[PendingIndex],
    db_kind: DatabaseKind,
) -> String {
    if db_kind == DatabaseKind::MongoDb {
        return generate_mongo_index_cmd(&table.table, existing, deleted, new_indexes);
    }
    let q = |id: &str| quote_identifier(db_kind, id);
    let schema_prefix = match &table.schema {
        Some(s) => format!("{}.", q(s)),
        None => String::new(),
    };
    let full_table = format!("{}{}", schema_prefix, q(&table.table));
    let mut stmts: Vec<String> = Vec::new();

    for &idx in deleted {
        if let Some(idx_def) = existing.get(idx) {
            let stmt = match db_kind {
                DatabaseKind::MySql => format!("DROP INDEX {} ON {full_table}", q(&idx_def.name)),
                DatabaseKind::Postgres | DatabaseKind::Sqlite => {
                    // PostgreSQL / SQLite 不支持 MySQL 的 `DROP INDEX ... ON table`
                    let qualified = match table.schema.as_deref() {
                        Some(schema) if !schema.is_empty() => {
                            format!("{}.{}", q(schema), q(&idx_def.name))
                        }
                        _ => q(&idx_def.name),
                    };
                    if db_kind == DatabaseKind::Sqlite {
                        format!("DROP INDEX IF EXISTS {qualified}")
                    } else {
                        format!("DROP INDEX {qualified}")
                    }
                }
                DatabaseKind::MongoDb => unreachable!("MongoDB 索引由 generate_mongo_index_cmd 处理"),
            };
            stmts.push(stmt);
        }
    }
    for idx in new_indexes {
        stmts.push(build_index_ddl(db_kind, idx, &full_table, &q));
    }
    if stmts.is_empty() {
        String::new()
    } else {
        format!("{};\n", stmts.join(";\n"))
    }
}

pub(super) fn generate_mongo_index_cmd(
    collection: &str,
    existing: &[ExistingIndex],
    deleted: &BTreeSet<usize>,
    new_indexes: &[PendingIndex],
) -> String {
    let mut stmts: Vec<String> = Vec::new();

    for &idx in deleted {
        if let Some(idx_def) = existing.get(idx) {
            stmts.push(format!("db.{collection}.dropIndex(\"{}\")", idx_def.name));
        }
    }
    for idx in new_indexes {
        let key_val = match idx.kind.as_str() {
            "1" | "-1" => idx.kind.clone(),
            "" => "1".to_string(),
            _ => format!("\"{}\"", idx.kind),
        };
        let keys: String = idx.columns
            .iter()
            .map(|c| format!("\"{c}\": {key_val}"))
            .collect::<Vec<_>>()
            .join(", ");
        let opts = if idx.unique {
            format!("{{unique: true, name: \"{}\"}}", idx.name)
        } else {
            format!("{{name: \"{}\"}}", idx.name)
        };
        stmts.push(format!("db.{collection}.createIndex({{{keys}}}, {opts})"));
    }
    if stmts.is_empty() {
        String::new()
    } else {
        format!("{};\n", stmts.join(";\n"))
    }
}
