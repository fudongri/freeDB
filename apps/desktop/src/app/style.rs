//! 主题调色板辅助与通用 UI 控件（按钮、下拉、标签页、分节标题等）。
//!
//! 从 app/mod.rs 拆出；调色板类型仍定义在 mod.rs，供各子模块共享。

use super::*;
use i18n::tr;

pub(super) fn primary_button_style(c: &ui_theme::ThemeColors, font_size: f32) -> ButtonStyle {
    ButtonStyle {
        fill: c.primary_button_bg,
        text: c.primary_button_text,
        stroke: Stroke::new(1.0, c.primary_button_stroke),
        font_size,
        min_width: 0.0,
        min_height: 26.0,
        corner_radius: c.radius_md,
    }
}

pub(super) fn accent_button_style(c: &ui_theme::ThemeColors, font_size: f32) -> ButtonStyle {
    ButtonStyle {
        fill: c.accent_button_bg,
        text: c.accent_button_text,
        stroke: Stroke::new(1.0, c.accent_button_stroke),
        font_size,
        min_width: 0.0,
        min_height: 26.0,
        corner_radius: c.radius_md,
    }
}

pub(super) fn accent_active_button_style(c: &ui_theme::ThemeColors, font_size: f32) -> ButtonStyle {
    ButtonStyle {
        fill: c.accent_active_button_bg,
        text: c.accent_active_button_text,
        stroke: Stroke::new(1.0, c.accent_active_button_stroke),
        font_size,
        min_width: 0.0,
        min_height: 26.0,
        corner_radius: c.radius_md,
    }
}

/// 与 segment_button 选中状态一致的高亮样式
pub(super) fn selection_button_style(c: &ui_theme::ThemeColors, font_size: f32) -> ButtonStyle {
    ButtonStyle {
        fill: c.selection_bg,
        text: c.selection_text,
        stroke: Stroke::new(1.0, c.selection_stroke),
        font_size,
        min_width: 0.0,
        min_height: 26.0,
        corner_radius: c.radius_md,
    }
}

pub(super) fn accent_muted_button_style(c: &ui_theme::ThemeColors, font_size: f32) -> ButtonStyle {
    ButtonStyle {
        fill: c.accent_button_bg,
        text: c.accent_button_text,
        stroke: Stroke::new(1.0, c.accent_button_stroke),
        font_size,
        min_width: 0.0,
        min_height: 26.0,
        corner_radius: c.radius_md,
    }
}

pub(super) fn subtle_button_style(c: &ui_theme::ThemeColors, font_size: f32) -> ButtonStyle {
    ButtonStyle {
        fill: c.subtle_button_bg,
        text: c.subtle_button_text,
        stroke: Stroke::new(1.0, c.subtle_button_stroke),
        font_size,
        min_width: 0.0,
        min_height: 26.0,
        corner_radius: c.radius_md,
    }
}

pub(super) fn ghost_button_style(c: &ui_theme::ThemeColors, font_size: f32) -> ButtonStyle {
    ButtonStyle {
        fill: c.subtle_button_bg,
        text: c.subtle_button_text,
        stroke: Stroke::NONE,
        font_size,
        min_width: 0.0,
        min_height: 26.0,
        corner_radius: c.radius_md,
    }
}

pub(super) fn ghost_selection_button_style(c: &ui_theme::ThemeColors, font_size: f32) -> ButtonStyle {
    ButtonStyle {
        fill: c.selection_bg,
        text: c.selection_text,
        stroke: Stroke::NONE,
        font_size,
        min_width: 0.0,
        min_height: 26.0,
        corner_radius: c.radius_md,
    }
}

pub(super) fn ghost_accent_active_button_style(c: &ui_theme::ThemeColors, font_size: f32) -> ButtonStyle {
    ButtonStyle {
        fill: c.accent_active_button_bg,
        text: c.accent_active_button_text,
        stroke: Stroke::NONE,
        font_size,
        min_width: 0.0,
        min_height: 26.0,
        corner_radius: c.radius_md,
    }
}

pub(super) fn danger_button_style(c: &ui_theme::ThemeColors, font_size: f32) -> ButtonStyle {
    ButtonStyle {
        fill: c.danger_button_bg,
        text: c.danger_button_text,
        stroke: Stroke::new(1.0, c.danger_button_stroke),
        font_size,
        min_width: 0.0,
        min_height: 26.0,
        corner_radius: c.radius_md,
    }
}

pub(super) fn mini_subtle_style(c: &ui_theme::ThemeColors, font_size: f32) -> ButtonStyle {
    ButtonStyle {
        fill: c.subtle_button_bg,
        text: c.subtle_button_text,
        stroke: Stroke::new(1.0, c.subtle_button_stroke),
        font_size,
        min_width: 34.0,
        min_height: 22.0,
        corner_radius: c.radius_md,
    }
}

/// 基于 MacUiPalette 的迷你按钮：供只拿到 palette、拿不到 ThemeColors 的
/// 网格/面板使用，避免在这些地方直接写 `ui.button()` 破坏样式统一。
pub(super) fn mini_button_palette(
    ui: &mut egui::Ui,
    label: &str,
    palette: &MacUiPalette,
    font_size: f32,
) -> egui::Response {
    let style = ButtonStyle {
        fill: Color32::TRANSPARENT,
        text: palette.weak_text,
        stroke: Stroke::NONE,
        font_size,
        min_width: 22.0,
        min_height: 20.0,
        corner_radius: 4.0,
    };
    mini_button(ui, label, style)
}

/// 无边框 mini 按钮，文字颜色可指定（面板内工具按钮使用）
pub(super) fn mini_borderless_style(c: &ui_theme::ThemeColors, font_size: f32, text: Color32) -> ButtonStyle {
    ButtonStyle {
        fill: Color32::TRANSPARENT,
        text,
        stroke: Stroke::NONE,
        font_size,
        min_width: 34.0,
        min_height: 22.0,
        corner_radius: c.radius_md,
    }
}

pub(super) fn mini_danger_style(c: &ui_theme::ThemeColors, font_size: f32) -> ButtonStyle {
    ButtonStyle {
        fill: c.danger_button_bg,
        text: c.danger_button_text,
        stroke: Stroke::new(1.0, c.danger_button_stroke),
        font_size,
        min_width: 34.0,
        min_height: 22.0,
        corner_radius: c.radius_md,
    }
}

pub(super) fn mini_accent_style(c: &ui_theme::ThemeColors, font_size: f32) -> ButtonStyle {
    ButtonStyle {
        fill: c.accent_button_bg,
        text: c.accent_button_text,
        stroke: Stroke::new(1.0, c.accent_button_stroke),
        font_size,
        min_width: 34.0,
        min_height: 22.0,
        corner_radius: c.radius_md,
    }
}

pub(super) fn mini_accent_active_style(c: &ui_theme::ThemeColors, font_size: f32) -> ButtonStyle {
    ButtonStyle {
        fill: c.accent_active_button_bg,
        text: c.accent_active_button_text,
        stroke: Stroke::new(1.0, c.accent_active_button_stroke),
        font_size,
        min_width: 34.0,
        min_height: 22.0,
        corner_radius: c.radius_md,
    }
}

pub(super) fn mini_primary_style(c: &ui_theme::ThemeColors, font_size: f32) -> ButtonStyle {
    ButtonStyle {
        fill: c.primary_button_bg,
        text: c.primary_button_text,
        stroke: Stroke::new(1.0, c.primary_button_stroke),
        font_size,
        min_width: 34.0,
        min_height: 22.0,
        corner_radius: c.radius_md,
    }
}

pub(super) fn mini_hide_style(c: &ui_theme::ThemeColors, font_size: f32) -> ButtonStyle {
    ButtonStyle {
        fill: c.hide_button_bg,
        text: c.hide_button_text,
        stroke: Stroke::new(1.0, c.hide_button_stroke),
        font_size,
        min_width: 34.0,
        min_height: 22.0,
        corner_radius: c.radius_md,
    }
}

pub(super) fn app_style(base_style: &egui::Style, dark_variant: ui_theme::DarkVariant, light_variant: ui_theme::LightVariant) -> egui::Style {
    let theme = ui_theme::Theme::from_visuals(&base_style.visuals, dark_variant, light_variant);
    let c = &theme.colors;
    let mut style = base_style.clone();
    style.spacing.scroll = egui::style::ScrollStyle::floating();
    style.spacing.scroll.bar_width = 8.0;
    style.spacing.scroll.floating_width = 6.0;
    style.spacing.scroll.floating_allocated_width = 0.0;
    style.spacing.scroll.handle_min_length = 28.0;
    style.spacing.scroll.foreground_color = true;
    style.spacing.scroll.dormant_handle_opacity = c.scrollbar_dormant_opacity;
    style.spacing.scroll.active_handle_opacity = c.scrollbar_active_opacity;
    style.spacing.scroll.interact_handle_opacity = c.scrollbar_interact_opacity;
    style
}

pub(super) fn apply_mac_dialog_style(ui: &mut egui::Ui, palette: MacDialogPalette) {
    let style = ui.style_mut();
    let accent = palette.primary_button_stroke;
    style.visuals.extreme_bg_color = palette.input_bg;
    style.visuals.faint_bg_color = palette.section_bg;
    style.visuals.code_bg_color = palette.input_bg;
    style.visuals.selection.bg_fill = Color32::from_rgba_premultiplied(accent.r(), accent.g(), accent.b(), 220);
    style.visuals.selection.stroke = Stroke::new(1.0, Color32::WHITE);

    style.visuals.widgets.noninteractive.bg_fill = palette.section_bg;
    style.visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0, palette.section_border);
    style.visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0, palette.text);
    style.visuals.widgets.inactive.bg_fill = Color32::TRANSPARENT;
    style.visuals.widgets.inactive.bg_stroke = Stroke::new(1.0, palette.input_border);
    style.visuals.widgets.inactive.fg_stroke = Stroke::new(1.0, palette.text);
    style.visuals.widgets.hovered.bg_fill = Color32::TRANSPARENT;
    style.visuals.widgets.hovered.bg_stroke = Stroke::new(1.0, accent);
    style.visuals.widgets.hovered.fg_stroke = Stroke::new(1.0, palette.text);
    style.visuals.widgets.active.bg_fill = Color32::TRANSPARENT;
    style.visuals.widgets.active.bg_stroke = Stroke::new(1.2, accent);
    style.visuals.widgets.active.fg_stroke = Stroke::new(1.0, palette.text);
    style.visuals.widgets.open.bg_fill = Color32::TRANSPARENT;
    style.visuals.widgets.open.bg_stroke = Stroke::new(1.0, palette.input_border);
    style.visuals.widgets.open.fg_stroke = Stroke::new(1.0, palette.text);
    let cr = egui::CornerRadius::same(6);
    style.visuals.widgets.inactive.corner_radius = cr;
    style.visuals.widgets.hovered.corner_radius = cr;
    style.visuals.widgets.active.corner_radius = cr;
    style.visuals.widgets.open.corner_radius = cr;
}

/// 设置右键菜单样式：字号、悬停/选中背景跟随主题配色
pub(super) fn ctx_menu_style(ui: &mut egui::Ui) {
    let palette = mac_ui_palette_from_ui(ui);
    let (dv, lv) = read_theme_variants(ui);
    let colors = ui_theme::Theme::from_visuals(ui.visuals(), dv, lv).colors;
    let font_id = FontId::new(palette.fonts.lg, FontFamily::Proportional);
    ui.style_mut().text_styles.insert(egui::TextStyle::Body, font_id.clone());
    ui.style_mut().text_styles.insert(egui::TextStyle::Button, font_id);
    ui.style_mut().spacing.button_padding = egui::vec2(10.0, 5.0);
    ui.spacing_mut().window_margin = egui::Margin::symmetric(6, 4);
    ui.style_mut().visuals.widgets.inactive.fg_stroke = egui::Stroke::new(1.0, palette.text);
    ui.style_mut().visuals.widgets.hovered.weak_bg_fill = colors.context_menu_hover;
    ui.style_mut().visuals.widgets.hovered.bg_fill = colors.context_menu_hover;
    ui.style_mut().visuals.widgets.hovered.fg_stroke = egui::Stroke::new(1.0, colors.context_menu_fg);
    ui.style_mut().visuals.widgets.active.weak_bg_fill = colors.context_menu_active;
    ui.style_mut().visuals.widgets.active.bg_fill = colors.context_menu_active;
    ui.style_mut().visuals.widgets.active.fg_stroke = egui::Stroke::new(1.0, colors.context_menu_fg);
}

/// 单元格输入样式：选中行整格铺中度选中蓝（输入框背景透明，让选中底色透出整行），未选中行透明底
pub(super) fn apply_cell_input_style(ui: &mut egui::Ui, selected: bool) {
    let palette = mac_ui_palette_from_ui(ui);
    if selected {
        ui.painter().rect_filled(ui.max_rect(), 0.0, selected_field_row_fill(&palette));
    }
    let v = ui.visuals_mut();
    // TextEdit 背景取自 `text_edit_bg_color()`（默认 extreme_bg_color）；选中行改为透明以透出选中底色
    v.text_edit_bg_color = if selected { Some(Color32::TRANSPARENT) } else { None };
    let bg_fill = Color32::TRANSPARENT;
    v.widgets.inactive.bg_fill = bg_fill;
    v.widgets.inactive.bg_stroke = Stroke::new(1.0, palette.soft_border);
    v.widgets.hovered.bg_fill = bg_fill;
    v.widgets.hovered.bg_stroke = Stroke::new(1.0, palette.border);
    v.widgets.active.bg_fill = bg_fill;
    v.widgets.active.bg_stroke = Stroke::new(1.0, palette.selection_stroke);
    v.widgets.noninteractive.bg_fill = bg_fill;
}

pub(super) fn toolbar_button(
    ui: &mut egui::Ui,
    label: &str,
    style: ButtonStyle,
) -> egui::Response {
    toolbar_button_sized(ui, label, style, None, true)
}

pub(super) fn toolbar_button_disabled(
    ui: &mut egui::Ui,
    label: &str,
    style: ButtonStyle,
) -> egui::Response {
    toolbar_button_sized(ui, label, style, None, false)
}

pub(super) fn toolbar_button_sized(
    ui: &mut egui::Ui,
    label: &str,
    style: ButtonStyle,
    fixed_width: Option<f32>,
    enabled: bool,
) -> egui::Response {
    let w = fixed_width.unwrap_or(style.min_width);
    let visuals = if enabled {
        style
    } else {
        let mut s = style;
        s.text = ui.visuals().widgets.inactive.fg_stroke.color;
        s
    };
    ui.add_enabled(
        enabled,
        egui::Button::new(RichText::new(label).size(visuals.font_size).color(visuals.text))
            .fill(Color32::TRANSPARENT)
            .stroke(visuals.stroke)
            .corner_radius(visuals.corner_radius)
            .min_size(Vec2::new(w, visuals.min_height)),
    )
}

/// 自定义工具栏风格下拉框：按钮触发 + Area 浮层
/// items: (label, is_selected) 列表，返回 Some(选中索引) 或 None
pub(super) fn toolbar_dropdown(
    ui: &mut egui::Ui,
    id: egui::Id,
    label: &str,
    width: f32,
    items: &[(&str, bool)],
) -> Option<usize> {
    let palette = mac_ui_palette_from_ui(ui);
    toolbar_dropdown_impl(ui, id, label, width, items, palette.secondary_button_stroke, 22.0, palette.radius_lg, false, false)
}

/// 带自定义尺寸/圆角的下拉框：AI 设置弹窗使用更高控件与更小圆角
pub(super) fn toolbar_dropdown_sized(
    ui: &mut egui::Ui,
    id: egui::Id,
    label: &str,
    width: f32,
    items: &[(&str, bool)],
    height: f32,
    corner_radius: f32,
) -> Option<usize> {
    let palette = mac_ui_palette_from_ui(ui);
    toolbar_dropdown_impl(ui, id, label, width, items, palette.secondary_button_stroke, height, corner_radius, true, false)
}

pub(super) fn toolbar_dropdown_impl(
    ui: &mut egui::Ui,
    id: egui::Id,
    label: &str,
    width: f32,
    items: &[(&str, bool)],
    border_color: Color32,
    height: f32,
    corner_radius: f32,
    left_align: bool,
    searchable: bool,
) -> Option<usize> {
    let palette = mac_ui_palette_from_ui(ui);
    let btn = if left_align {
        // 左对齐下拉按钮：文本靠左，右侧 ▾ 箭头（egui Button 默认居中，故手动布局）
        let (btn_rect, btn) = ui.allocate_exact_size(
            egui::vec2(width, height),
            egui::Sense::click(),
        );
        let btn = btn.on_hover_cursor(egui::CursorIcon::PointingHand);
        ui.painter().rect_stroke(
            btn_rect,
            corner_radius,
            Stroke::new(1.0, border_color),
            egui::StrokeKind::Inside,
        );
        ui.painter().text(
            egui::pos2(btn_rect.left() + 10.0, btn_rect.center().y),
            egui::Align2::LEFT_CENTER,
            label,
            FontId::new(palette.fonts.md, FontFamily::Proportional),
            palette.text,
        );
        let arrow_icon = "▾";
        let arrow_font = FontId::new(palette.fonts.sm, FontFamily::Proportional);
        let arrow_w = ui.painter().layout_no_wrap(arrow_icon.to_string(), arrow_font.clone(), palette.weak_text).size().x;
        ui.painter().text(
            egui::pos2(btn_rect.right() - 10.0 - arrow_w / 2.0, btn_rect.center().y),
            egui::Align2::CENTER_CENTER,
            arrow_icon,
            arrow_font,
            palette.weak_text,
        );
        btn
    } else {
        let btn_label = format!("{label} ▾");
        ui.add(
            egui::Button::new(RichText::new(btn_label).size(palette.fonts.md).color(palette.text))
                .fill(Color32::TRANSPARENT)
                .stroke(Stroke::new(1.0, border_color))
                .corner_radius(corner_radius)
                .min_size(Vec2::new(width, height)),
        )
    };

    let is_open = ui.data_mut(|d| d.get_temp::<bool>(id).unwrap_or(false));
    if btn.clicked() {
        let now_open = !is_open;
        ui.data_mut(|d| {
            d.insert_temp(id, now_open);
            if now_open {
                d.insert_temp(id.with("search"), String::new());
                d.insert_temp(id.with("hl"), 0usize);
            }
        });
    }
    // 点击其它区域时关闭
    if is_open && ui.input(|i| i.pointer.any_released()) && !btn.hovered() {
        let popup_rect = ui.data_mut(|d| d.get_temp::<egui::Rect>(id.with("rect")));
        if let Some(rect) = popup_rect {
            if !rect.contains(ui.input(|i| i.pointer.interact_pos().unwrap_or_default())) {
                ui.data_mut(|d| d.insert_temp(id, false));
            }
        }
    }

    let open = ui.data_mut(|d| d.get_temp::<bool>(id).unwrap_or(false));
    if !open {
        return None;
    }

    // 搜索模式：打开后直接键入即可过滤，无需先点输入框
    let mut result = None;
    let mut search_query = String::new();
    let mut highlighted = 0usize;
    let mut scroll_highlight = false;
    if searchable {
        search_query = ui.data_mut(|d| d.get_temp::<String>(id.with("search")).unwrap_or_default());
        highlighted = ui.data_mut(|d| d.get_temp::<usize>(id.with("hl")).unwrap_or(0));
        let mut filtered_len = dropdown_filtered_indices(items, &search_query).len();

        let mut typed = String::new();
        let mut backspace = false;
        let mut move_down = false;
        let mut move_up = false;
        let mut commit = false;
        let mut close = false;
        ui.input_mut(|input| {
            let plain_text = !input.modifiers.command && !input.modifiers.alt;
            input.events.retain(|event| match event {
                egui::Event::Text(text) if plain_text && !text.is_empty() => {
                    typed.push_str(text);
                    false
                }
                egui::Event::Key {
                    key: egui::Key::Backspace,
                    pressed: true,
                    ..
                } => {
                    backspace = true;
                    false
                }
                egui::Event::Key {
                    key: egui::Key::Delete,
                    pressed: true,
                    ..
                } => false,
                _ => true,
            });
            move_down = input.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown);
            move_up = input.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp);
            commit = input.consume_key(egui::Modifiers::NONE, egui::Key::Enter);
            close = input.consume_key(egui::Modifiers::NONE, egui::Key::Escape);
        });

        if !typed.is_empty() {
            search_query.push_str(&typed);
        } else if backspace {
            search_query.pop();
        }
        ui.data_mut(|d| d.insert_temp(id.with("search"), search_query.clone()));
        if !typed.is_empty() || backspace {
            filtered_len = dropdown_filtered_indices(items, &search_query).len();
            highlighted = 0;
        }
        if move_down || move_up {
            if filtered_len > 0 {
                if move_down {
                    highlighted = (highlighted + 1).min(filtered_len - 1);
                } else {
                    highlighted = highlighted.saturating_sub(1);
                }
                scroll_highlight = true;
            }
        }
        if filtered_len > 0 {
            highlighted = highlighted.min(filtered_len - 1);
        } else {
            highlighted = 0;
        }
        ui.data_mut(|d| d.insert_temp(id.with("hl"), highlighted));

        if commit {
            if let Some(&original) = dropdown_filtered_indices(items, &search_query).get(highlighted) {
                result = Some(original);
            }
        }
        if close {
            ui.data_mut(|d| d.insert_temp(id, false));
        }
    }

    let filtered = if searchable {
        dropdown_filtered_indices(items, &search_query)
    } else {
        (0..items.len()).collect()
    };

    let below = btn.rect.left_bottom() + egui::vec2(0.0, 4.0);
    let area = egui::Area::new(id)
        .order(egui::Order::Foreground)
        .fixed_pos(below)
        .interactable(true);
    area.show(ui.ctx(), |ui| {
        egui::Frame::new()
            .fill(palette.card_bg)
            .stroke(Stroke::new(1.0, palette.border))
            .corner_radius(palette.radius_lg)
            .inner_margin(egui::Margin::symmetric(4, 4))
            .show(ui, |ui| {
                let row_h = 26.0;
                let max_visible = 15;
                ui.set_width(width - 8.0);
                if searchable {
                    let search_hint = if search_query.is_empty() {
                        tr!("输入以搜索…")
                    } else {
                        search_query.as_str()
                    };
                    let search_color = if search_query.is_empty() {
                        palette.weak_text
                    } else {
                        palette.text
                    };
                    let (search_rect, _) = ui.allocate_exact_size(
                        egui::vec2(ui.available_width(), 24.0),
                        egui::Sense::hover(),
                    );
                    ui.painter().text(
                        egui::pos2(search_rect.left() + 10.0, search_rect.center().y),
                        egui::Align2::LEFT_CENTER,
                        search_hint,
                        FontId::new(palette.fonts.sm, FontFamily::Proportional),
                        search_color,
                    );
                    ui.painter().hline(
                        search_rect.x_range(),
                        search_rect.bottom(),
                        Stroke::new(1.0, palette.border),
                    );
                    ui.add_space(2.0);
                }

                if filtered.is_empty() {
                    let (empty_rect, _) = ui.allocate_exact_size(
                        egui::vec2(ui.available_width(), row_h),
                        egui::Sense::hover(),
                    );
                    ui.painter().text(
                        egui::pos2(empty_rect.left() + 10.0, empty_rect.center().y),
                        egui::Align2::LEFT_CENTER,
                        tr!("没有匹配项"),
                        FontId::new(palette.fonts.sm, FontFamily::Proportional),
                        palette.weak_text,
                    );
                } else if filtered.len() > max_visible {
                    let list_h = max_visible as f32 * row_h;
                    ui.set_min_height(list_h);
                    ui.set_max_height(list_h);
                    egui::ScrollArea::vertical()
                        .max_height(list_h)
                        .show_rows(ui, row_h, filtered.len(), |ui, row_range| {
                            ui.set_width(width - 8.0);
                            for row in row_range {
                                paint_dropdown_row(
                                    ui,
                                    items,
                                    filtered[row],
                                    searchable && row == highlighted,
                                    row_h,
                                    &palette,
                                    scroll_highlight,
                                    &mut result,
                                );
                            }
                        });
                } else {
                    for row in 0..filtered.len() {
                        paint_dropdown_row(
                            ui,
                            items,
                            filtered[row],
                            searchable && row == highlighted,
                            row_h,
                            &palette,
                            scroll_highlight,
                            &mut result,
                        );
                    }
                }
                // 记录浮层矩形，用于判断外部点击
                ui.data_mut(|d| d.insert_temp(id.with("rect"), ui.min_rect()));
            });
    });
    if result.is_some() {
        ui.data_mut(|d| d.insert_temp(id, false));
    }
    result
}

/// 导出 Excel 图标按钮：白色 SVG tint 成标题色，hover 显示浅底，与侧边栏定位按钮一致
pub(super) fn export_icon_button(ui: &mut egui::Ui, tint: egui::Color32) -> egui::Response {
    let size = egui::vec2(26.0, 22.0);
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        if response.hovered() {
            painter.rect_filled(rect, ui.visuals().widgets.hovered.corner_radius, ui.visuals().widgets.hovered.weak_bg_fill);
        }
        egui::Image::new(egui::include_image!("../../assets/svg/export.svg"))
            .fit_to_exact_size(egui::vec2(18.0, 18.0))
            .tint(tint)
            .paint_at(ui, egui::Rect::from_center_size(rect.center() + egui::vec2(0.0, 1.0), egui::vec2(18.0, 18.0)));
    }
    response
}

/// 刷新图标按钮：重新执行当前结果页对应的语句
pub(super) fn refresh_icon_button(ui: &mut egui::Ui, tint: egui::Color32) -> egui::Response {
    let size = egui::vec2(26.0, 22.0);
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        if response.hovered() {
            painter.rect_filled(rect, ui.visuals().widgets.hovered.corner_radius, ui.visuals().widgets.hovered.weak_bg_fill);
        }
        egui::Image::new(egui::include_image!("../../assets/svg/refresh.svg"))
            .fit_to_exact_size(egui::vec2(18.0, 18.0))
            .tint(tint)
            .paint_at(ui, egui::Rect::from_center_size(rect.center() + egui::vec2(0.0, 1.0), egui::vec2(18.0, 18.0)));
    }
    response
}

pub(super) fn mini_button(ui: &mut egui::Ui, label: &str, style: ButtonStyle) -> egui::Response {
    ui.add(
        egui::Button::new(RichText::new(label).size(style.font_size).color(style.text))
            .fill(Color32::TRANSPARENT)
            .stroke(style.stroke)
            .corner_radius(style.corner_radius)
            .min_size(Vec2::new(style.min_width, style.min_height)),
    )
}

pub(super) fn tab_button(
    ui: &mut egui::Ui,
    index: usize,
    icon: &str,
    label: &str,
    selected: bool,
) -> TabButtonOutput {
    let palette = mac_ui_palette_from_ui(ui);
    let display_label = truncate_ui_label_by_width(label, 20);
    let is_truncated = display_label != label;
    let label_display_width: usize = display_label.chars().map(|c| unicode_width::UnicodeWidthChar::width(c).unwrap_or(1)).sum();
    let desired_width = (label_display_width as f32 * 6.5 + 48.0).clamp(90.0, 170.0);
    let desired_size = Vec2::new(desired_width, if selected { 26.0 } else { 24.0 });
    let (rect, response) = ui.allocate_exact_size(desired_size, egui::Sense::click_and_drag());
    response
        .clone()
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let close_rect = egui::Rect::from_center_size(
        egui::pos2(rect.right() - 12.0, rect.center().y),
        Vec2::new(16.0, 16.0),
    );
    let close_response = ui.interact(
        close_rect,
        ui.make_persistent_id(("workspace-tab-close", index)),
        egui::Sense::click(),
    );
    close_response
        .clone()
        .on_hover_cursor(egui::CursorIcon::PointingHand);

    if ui.is_rect_visible(rect) {
        let fill = if selected {
            palette.workspace_bg
        } else if response.hovered() {
            palette.search_bg
        } else {
            palette.tab_idle_bg
        };
        let stroke = if selected {
            Stroke::new(1.0, palette.selection_stroke)
        } else {
            Stroke::new(1.0, palette.soft_border)
        };

        ui.painter().rect(
            rect,
            6.0,
            fill,
            stroke,
            egui::StrokeKind::Outside,
        );

        if selected {
            ui.painter().line_segment(
                [
                    egui::pos2(rect.left() + 1.0, rect.bottom() - 1.0),
                    egui::pos2(rect.right() - 1.0, rect.bottom() - 1.0),
                ],
                Stroke::new(1.0, palette.workspace_bg),
            );
        }

        ui.painter().text(
            egui::pos2(rect.left() + 9.0, rect.center().y),
            Align2::LEFT_CENTER,
            icon,
            FontId::new(palette.fonts.md, FontFamily::Proportional),
            if selected {
                palette.selection_text
            } else {
                palette.weak_text
            },
        );

        ui.painter().text(
            egui::pos2(rect.left() + 24.0, rect.center().y),
            Align2::LEFT_CENTER,
            display_label,
            FontId::new(palette.fonts.md, FontFamily::Proportional),
            if selected {
                palette.selection_text
            } else {
                palette.text
            },
        );

        let close_fill = if close_response.hovered() {
            palette.selection_bg
        } else {
            Color32::TRANSPARENT
        };
        if close_fill != Color32::TRANSPARENT {
            ui.painter().circle_filled(close_rect.center(), 7.0, close_fill);
        }
        ui.painter().text(
            close_rect.center(),
            Align2::CENTER_CENTER,
            "×",
            FontId::new(palette.fonts.base, FontFamily::Proportional),
            if close_response.hovered() {
                palette.selection_text
            } else if selected {
                palette.weak_text
            } else {
                palette.weak_text
            },
        );
    }

    TabButtonOutput {
        tab_response: if is_truncated {
            response
                .clone()
                .on_hover_text(label.to_string())
        } else {
            response.clone()
        },
        tab_clicked: response.clicked(),
        close_clicked: close_response.clicked(),
    }
}

pub(super) fn segment_button(ui: &mut egui::Ui, label: &str, selected: bool) -> egui::Response {
    segment_button_color(ui, label, selected, None)
}

pub(super) fn segment_button_color(ui: &mut egui::Ui, label: &str, selected: bool, _accent: Option<Color32>) -> egui::Response {
    let palette = mac_ui_palette_from_ui(ui);
    let text_color = if selected {
        palette.selection_text
    } else {
        palette.weak_text
    };
    let galley = ui.painter().layout_no_wrap(
        label.to_string(),
        FontId::new(palette.fonts.md, FontFamily::Proportional),
        text_color,
    );
    let text_w = galley.size().x;
    let pad_h = 10.0;
    let _pad_v = 4.0;
    let desired = Vec2::new(text_w + pad_h * 2.0, 26.0);
    let (rect, response) = ui.allocate_exact_size(desired, egui::Sense::click());
    if response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    let text_pos = egui::pos2(
        rect.center().x - galley.size().x / 2.0,
        rect.center().y - galley.size().y / 2.0,
    );
    ui.painter().galley(text_pos, galley, text_color);
    // 选中态底部下划线
    if selected {
        let line_y = rect.bottom() - 1.0;
        let line_rect = egui::Rect::from_min_max(
            egui::pos2(rect.left() + pad_h, line_y),
            egui::pos2(rect.right() - pad_h, line_y + 2.0),
        );
        ui.painter().rect_filled(line_rect, 1.0, palette.selection_bg);
    }
    response
}

/// 文件面板工具栏的图标按钮（无边框，悬停显示提示）。
pub(super) fn files_panel_icon_button(ui: &mut egui::Ui, symbol: &str, tooltip: &str) -> bool {
    ui.add(egui::Button::new(RichText::new(symbol).size(13.0)).frame(false))
        .on_hover_text(tooltip.to_string())
        .clicked()
}

pub(super) fn tree_row_button(
    ui: &mut egui::Ui,
    label: &str,
    selected: bool,
    strong: bool,
    width: f32,
) -> egui::Response {
    let palette = mac_ui_palette_from_ui(ui);
    let desired_size = Vec2::new(width.max(24.0).min(ui.available_width()), 20.0);
    let (rect, response) = ui.allocate_exact_size(desired_size, egui::Sense::click_and_drag());
    response
        .clone()
        .on_hover_cursor(egui::CursorIcon::PointingHand);

    if ui.is_rect_visible(rect) {
        let fill = if selected {
            palette.selection_bg
        } else {
            Color32::TRANSPARENT
        };
        let stroke = if selected {
            Stroke::new(1.0, palette.selection_stroke)
        } else {
            Stroke::NONE
        };

        if fill != Color32::TRANSPARENT || stroke != Stroke::NONE {
            ui.painter().rect(
                rect,
                4.0,
                fill,
                stroke,
                egui::StrokeKind::Outside,
            );
        }

        ui.painter().text(
            egui::pos2(rect.left() + 6.0, rect.center().y),
            Align2::LEFT_CENTER,
            label,
            FontId::new(if strong { palette.fonts.lg } else { palette.fonts.md }, FontFamily::Proportional),
            if selected {
                palette.selection_text
            } else {
                palette.text
            },
        );
    }

    response
}

pub(super) fn read_theme_variants(ui: &egui::Ui) -> (ui_theme::DarkVariant, ui_theme::LightVariant) {
    ui.memory(|mem| {
        mem.data.get_temp::<(ui_theme::DarkVariant, ui_theme::LightVariant)>(egui::Id::new("theme_variants"))
            .unwrap_or((ui_theme::DarkVariant::Standard, ui_theme::LightVariant::Standard))
    })
}

pub(super) fn mac_sidebar_palette(dark_mode: bool, dark_variant: ui_theme::DarkVariant, light_variant: ui_theme::LightVariant) -> MacUiPalette {
    MacUiPalette::from(&ui_theme::Theme::new(dark_mode, dark_variant, light_variant))
}

pub(super) fn mac_ui_palette(visuals: &egui::Visuals, dark_variant: ui_theme::DarkVariant, light_variant: ui_theme::LightVariant) -> MacUiPalette {
    MacUiPalette::from(&ui_theme::Theme::from_visuals(visuals, dark_variant, light_variant))
}

pub(super) fn mac_ui_palette_from_ui(ui: &egui::Ui) -> MacUiPalette {
    let (dv, lv) = read_theme_variants(ui);
    let mut palette = mac_ui_palette(ui.visuals(), dv, lv);
    let fonts: ui_theme::FontSizes = ui.ctx().memory_mut(|mem| {
        mem.data.get_temp(egui::Id::new("font_sizes")).unwrap_or_default()
    });
    palette.fonts = fonts;
    palette
}

pub(super) fn mac_dialog_palette_from_ui(ui: &egui::Ui) -> MacDialogPalette {
    let (dv, lv) = read_theme_variants(ui);
    mac_dialog_palette(ui.visuals().dark_mode, dv, lv)
}

pub(super) fn autocomplete_palette_from_ui(ui: &egui::Ui) -> AutocompletePalette {
    let (dv, lv) = read_theme_variants(ui);
    autocomplete_palette(ui.visuals().dark_mode, dv, lv)
}

pub(super) fn connection_kind_badge(kind: &DatabaseKind) -> RichText {
    let label = match kind {
        DatabaseKind::MySql => "MySQL",
        DatabaseKind::Postgres => "PostgreSQL",
        DatabaseKind::MongoDb => "MongoDB",
        DatabaseKind::Sqlite => "SQLite",
    };
    RichText::new(label).size(10.5)
}

pub(super) fn node_icon_symbol(node_type: ExplorerNodeType) -> &'static str {
    match node_type {
        ExplorerNodeType::Connection => "◎",
        ExplorerNodeType::Database => "□", // 实际渲染使用 draw_database_cylinder
        ExplorerNodeType::Schema => "◇",
        ExplorerNodeType::Table => "▦",
        ExplorerNodeType::View => "◪",
        ExplorerNodeType::Procedure => "λ",
        ExplorerNodeType::Function => "ƒ",
    }
}

pub(super) fn draw_database_cylinder(painter: &egui::Painter, rect: egui::Rect, color: Color32) {
    let cx = rect.center().x;
    let rx = rect.width() * 0.22;
    let ry = rect.height() * 0.08;
    let top_y = rect.top() + ry + 4.0;
    let bot_y = rect.bottom() - ry - 4.0;

    let n = 20;
    let step = std::f32::consts::TAU / n as f32;
    let stroke = Stroke::new(1.0, color);

    // 顶部完整椭圆
    let top_arc: Vec<egui::Pos2> = (0..=n)
        .map(|i| {
            let a = step * i as f32 - std::f32::consts::FRAC_PI_2;
            egui::pos2(cx + rx * a.cos(), top_y + ry * a.sin())
        })
        .collect();
    painter.add(egui::Shape::line(top_arc, stroke));

    // 侧面线
    painter.line_segment([egui::pos2(cx - rx, top_y), egui::pos2(cx - rx, bot_y)], stroke);
    painter.line_segment([egui::pos2(cx + rx, top_y), egui::pos2(cx + rx, bot_y)], stroke);

    // 底部半椭圆
    let bot_arc: Vec<egui::Pos2> = (0..=n)
        .map(|i| {
            let a = step * i as f32 + std::f32::consts::FRAC_PI_2;
            egui::pos2(cx + rx * a.cos(), bot_y + ry * a.sin())
        })
        .collect();
    painter.add(egui::Shape::line(bot_arc, stroke));
}

/// 绘制截断文本（超宽时显示省略号），用于幽灵列等需要限制宽度的场景
pub(super) fn paint_text_truncated(
    ui: &egui::Ui,
    pos: egui::Pos2,
    text: &str,
    font_id: egui::FontId,
    color: egui::Color32,
    available_width: f32,
) {
    if available_width <= 0.0 || text.is_empty() {
        return;
    }
    let mut job = egui::text::LayoutJob::default();
    job.wrap.max_width = available_width;
    job.wrap.max_rows = 1;
    job.wrap.overflow_character = Some('…');
    job.first_row_min_height = font_id.size;
    job.append(text, 0.0, egui::TextFormat { font_id, color, ..Default::default() });
    let galley = ui.painter().layout_job(job);
    ui.painter().galley(pos, galley, color);
}

pub(super) fn truncate_ui_label(label: &str, max_chars: usize) -> String {
    let total = label.chars().count();
    if total <= max_chars {
        return label.to_string();
    }

    let mut truncated = label.chars().take(max_chars.saturating_sub(1)).collect::<String>();
    truncated.push('…');
    truncated
}

/// Truncate label by display width (CJK = 2, ASCII = 1) so it fits a pixel budget.
pub(super) fn truncate_ui_label_by_width(label: &str, max_width: usize) -> String {
    use unicode_width::UnicodeWidthChar;

    let total_width: usize = label.chars().map(|c| c.width().unwrap_or(1)).sum();
    if total_width <= max_width {
        return label.to_string();
    }

    let mut width = 0usize;
    let mut chars = label.chars();
    let mut truncated = String::new();
    // Leave room for the ellipsis (width 1)
    let limit = max_width.saturating_sub(1);
    while width < limit {
        let Some(c) = chars.next() else { break };
        let cw = c.width().unwrap_or(1);
        if width + cw > limit {
            break;
        }
        width += cw;
        truncated.push(c);
    }
    truncated.push('…');
    truncated
}

pub(super) fn form_row(ui: &mut egui::Ui, label: &str, value: &mut String) {
    form_grid_row(ui, label, |ui| {
        ui.add_sized([380.0, 30.0], TextEdit::singleline(value).margin(egui::Margin::symmetric(10, 4)).vertical_align(egui::Align::Center));
    });
}

pub(super) fn form_grid_row(ui: &mut egui::Ui, label: &str, add_value: impl FnOnce(&mut egui::Ui)) {
    ui.label(RichText::new(label).color(ui.visuals().weak_text_color()));
    add_value(ui);
    ui.end_row();
}

impl DesktopApp {
pub(super) fn set_active_theme_menu(&self, active_id: &str) {
        if let Some(ref submenu) = self.menu_theme {
            // 移除所有子项并用正确的选中状态重建，
            // 避免因顶层菜单追加导致 ns_menu_items 中存在多余的 NSMenuItem 条目。
            while submenu.remove_at(0).is_some() {}

            let add = |id: &str, text: &str| {
                let _ = submenu.append(&muda::CheckMenuItem::with_id(
                    id, text, true, id == active_id, None::<muda::accelerator::Accelerator>,
                ));
            };
            add("主题_浅色", &tr!("浅色"));
            add("主题_浅色_暖调", &tr!("浅色 · 暖调"));
            add("主题_浅色_冷调", &tr!("浅色 · 冷调"));
            add("主题_浅色_护眼", &tr!("浅色 · 护眼"));
            add("主题_浅色_柔灰", &tr!("浅色 · 柔灰"));
            let _ = submenu.insert(&muda::PredefinedMenuItem::separator(), 5);
            add("主题_深色", &tr!("深色"));
            add("主题_深色_冷调", &tr!("深色 · 冷调"));
            add("主题_深色_柔和", &tr!("深色 · 柔和"));
            add("主题_深色_暖调", &tr!("深色 · 暖调"));
            add("主题_深色_层次", &tr!("深色 · 层次"));
        }
    }

/// 切换语言后按当前主题重建主题子菜单，刷新全部主题项文案。
pub(super) fn refresh_theme_menu(&self) {
    let active_id = if self.use_dark_theme {
        match self.dark_variant {
            ui_theme::DarkVariant::Standard => "主题_深色",
            ui_theme::DarkVariant::Cool => "主题_深色_冷调",
            ui_theme::DarkVariant::Soft => "主题_深色_柔和",
            ui_theme::DarkVariant::Warm => "主题_深色_暖调",
            ui_theme::DarkVariant::Layered => "主题_深色_层次",
        }
    } else {
        match self.light_variant {
            ui_theme::LightVariant::Standard => "主题_浅色",
            ui_theme::LightVariant::Warm => "主题_浅色_暖调",
            ui_theme::LightVariant::Cool => "主题_浅色_冷调",
            ui_theme::LightVariant::EyeCare => "主题_浅色_护眼",
            ui_theme::LightVariant::SoftGray => "主题_浅色_柔灰",
        }
    };
    self.set_active_theme_menu(active_id);
}

pub(super) fn toolbar_icon(&mut self, ui: &mut egui::Ui) {
        let icon_size = egui::vec2(26.0, 26.0);
        if self.icon_texture.is_none() {
            let icon_data = crate::icon::app_icon_data(64);
            let color_image = egui::ColorImage::from_rgba_unmultiplied(
                [icon_data.width as usize, icon_data.height as usize],
                &icon_data.rgba,
            );
            self.icon_texture = Some(ui.ctx().load_texture(
                "toolbar-icon",
                color_image,
                egui::TextureOptions::LINEAR,
            ));
        }
        if let Some(ref handle) = self.icon_texture {
            ui.add(
                egui::Image::new(egui::ImageSource::Texture(
                    egui::load::SizedTexture::new(handle.id(), icon_size),
                ))
                .max_size(icon_size),
            );
        }
    }
}
