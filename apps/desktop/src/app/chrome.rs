//! 主窗口框架渲染：工具栏、侧边栏、标签栏、Dashboard、状态栏。
//!
//! 从 app/mod.rs 拆出；通过 `use super::*` 访问 DesktopApp 的状态与私有方法。

use super::*;
use super::slow_query::*;
use super::style::*;
use super::structure::*;
use i18n::tr;

impl DesktopApp {
pub(super) fn render_toolbar(&mut self, ui: &mut egui::Ui) {
        let _palette = MacUiPalette::from(&self.theme);
        ui.spacing_mut().item_spacing = egui::vec2(6.0, 0.0);
        ui.horizontal(|ui| {
            self.toolbar_icon(ui);
            ui.separator();
            if toolbar_button(ui, tr!("新建连接"), primary_button_style(&self.theme.colors, self.theme.fonts.md)).clicked() {
                self.is_connection_dialog_open = true;
                self.editing_connection_id = None;
                self.connection_form = ConnectionFormState::default();
            }
            ui.separator();
            // "文件" 菜单：macOS/Windows 使用原生菜单栏，Linux 使用 egui
            if cfg!(not(any(target_os = "macos", target_os = "windows"))) {
                ui.menu_button(tr!("文件"), |ui| {
                    if ui.button(tr!("新建连接")).clicked() {
                        self.is_connection_dialog_open = true;
                        self.editing_connection_id = None;
                        self.connection_form = ConnectionFormState::default();
                        ui.close();
                    }
                    ui.separator();
                    if ui.button(tr!("导入配置")).clicked() {
                        if let Some(path) = rfd::FileDialog::new()
                            .add_filter("FreeDB Config", &["dbx"])
                            .pick_file()
                        {
                            self.config_passphrase_dialog = Some(ConfigPassphraseDialog {
                                mode: ConfigPassphraseMode::Import,
                                path,
                                passphrase: String::new(),
                            });
                        }
                        ui.close();
                    }
                    if ui.button(tr!("导出配置")).clicked() {
                        if let Some(path) = rfd::FileDialog::new()
                            .add_filter("FreeDB Config", &["dbx"])
                            .save_file()
                        {
                            self.config_passphrase_dialog = Some(ConfigPassphraseDialog {
                                mode: ConfigPassphraseMode::Export,
                                path,
                                passphrase: String::new(),
                            });
                        }
                        ui.close();
                    }
                });
            }
            // "查看" 菜单：macOS/Windows 使用原生菜单栏，Linux 使用 egui
            if cfg!(not(any(target_os = "macos", target_os = "windows"))) {
                ui.menu_button(tr!("查看"), |ui| {
                    if ui.button(tr!("快捷键速查表")).clicked() {
                        self.is_shortcuts_open = true;
                        ui.close();
                    }
                    if ui.button(tr!("运行日志")).clicked() {
                        self.is_log_window_open = true;
                        ui.close();
                    }
                    if ui.button(tr!("最近打开的标签页")).clicked() {
                        self.record_recent_tab();
                        self.is_recent_tabs_open = true;
                        ui.close();
                    }
                    ui.separator();
                    if ui.button(tr!("切换语言")).clicked() {
                        let new_locale = match get_locale() {
                            Locale::ZhCn => Locale::En,
                            Locale::En => Locale::ZhCn,
                        };
                        set_locale(new_locale);
                        self.locale = new_locale;
                        let _ = self.services.save_ui_state("locale", new_locale.to_code());
                        ui.close();
                    }
                });
            }
        });
    }

pub(super) fn render_sidebar(&mut self, ui: &mut egui::Ui, pending_update_action: &mut Option<UpdateAction>) {
        let palette = MacUiPalette::from(&self.theme);
        let mut pending_actions = Vec::new();
        ui.visuals_mut().widgets.inactive.weak_bg_fill = Color32::TRANSPARENT;
        ui.spacing_mut().item_spacing = egui::vec2(2.0, 3.0);
        let title_btn_h = 18.0;
        let title_btn_cr = egui::CornerRadius::same(self.theme.colors.radius_md as u8);
        let title_btn_y = 9.0;
        let sidebar_w = ui.available_width();
        // 从右往左计算各按钮 x 坐标
        let has_update = self.update_state.is_some() && !self.update_dismissed;
        let mut cursor_x = sidebar_w - 10.0; // 右侧起始
        // 更新 badge 宽度预留
        if has_update {
            cursor_x -= 100.0;
        }
        // 侧边栏折叠按钮（最右侧，复用 layout.svg 图标）
        cursor_x -= 4.0;
        let col_icon_w = 26.0;
        cursor_x -= col_icon_w;
        let col_rect = egui::Rect::from_min_size(
            egui::pos2(cursor_x, title_btn_y),
            Vec2::new(col_icon_w, title_btn_h),
        );
        let col_resp = ui.allocate_rect(col_rect, egui::Sense::click());
        let col_fill = if col_resp.hovered() {
            ui.output_mut(|o| o.cursor_icon = egui::CursorIcon::PointingHand);
            ui.visuals().widgets.hovered.weak_bg_fill
        } else {
            Color32::TRANSPARENT
        };
        ui.painter().rect_filled(col_rect, title_btn_cr, col_fill);
        let col_tint = if self.sidebar_collapsed {
            palette.accent_button_text
        } else {
            palette.text
        };
        egui::Image::new(egui::include_image!("../../assets/svg/layout.svg"))
            .fit_to_exact_size(egui::vec2(16.0, 16.0))
            .tint(col_tint)
            .paint_at(ui, egui::Rect::from_center_size(col_rect.center() + egui::vec2(0.0, 1.0), egui::vec2(16.0, 16.0)));
        if col_resp.clicked() {
            self.sidebar_collapsed = !self.sidebar_collapsed;
            let _ = self.services.save_ui_state("sidebar_collapsed", if self.sidebar_collapsed { "1" } else { "0" });
        }
        let col_tooltip = if self.sidebar_collapsed {
            tr!("展开侧边栏 ({}+1)", MOD_KEY)
        } else {
            tr!("折叠侧边栏 ({}+1)", MOD_KEY)
        };
        col_resp.on_hover_text(col_tooltip);
        // 收起全部连接树按钮（折叠按钮左侧，复用 collapse-all.svg 图标）
        cursor_x -= 4.0;
        let colall_icon_w = 26.0;
        cursor_x -= colall_icon_w;
        let colall_rect = egui::Rect::from_min_size(
            egui::pos2(cursor_x, title_btn_y),
            Vec2::new(colall_icon_w, title_btn_h),
        );
        let colall_resp = ui.allocate_rect(colall_rect, egui::Sense::click());
        let colall_fill = if colall_resp.hovered() {
            ui.output_mut(|o| o.cursor_icon = egui::CursorIcon::PointingHand);
            ui.visuals().widgets.hovered.weak_bg_fill
        } else {
            Color32::TRANSPARENT
        };
        ui.painter().rect_filled(colall_rect, title_btn_cr, colall_fill);
        egui::Image::new(egui::include_image!("../../assets/svg/collapse-all.svg"))
            .fit_to_exact_size(egui::vec2(16.0, 16.0))
            .tint(palette.text)
            .paint_at(ui, egui::Rect::from_center_size(colall_rect.center() + egui::vec2(0.0, 1.0), egui::vec2(16.0, 16.0)));
        if colall_resp.clicked() {
            self.expanded_nodes.clear();
            self.status_message = tr!("已折叠全部连接").into();
        }
        colall_resp.on_hover_text(tr!("收起全部"));
        // 新建查询按钮（透明背景 + 描边，与 mini_button 一致）
        let nq_label = tr!("新建查询");
        let nq_style = mini_primary_style(&self.theme.colors, self.theme.fonts.sm);
        let nq_font = FontId::new(nq_style.font_size, FontFamily::Proportional);
        let nq_galley = ui.fonts_mut(|f| f.layout(nq_label.to_string(), nq_font.clone(), nq_style.text, f32::INFINITY));
        let nq_w = (nq_galley.rect.width() + 14.0).max(nq_style.min_width);
        cursor_x -= nq_w;
        let nq_rect = egui::Rect::from_min_size(egui::pos2(cursor_x, title_btn_y), Vec2::new(nq_w, title_btn_h));
        let nq_resp = ui.allocate_rect(nq_rect, egui::Sense::click());
        let nq_fill = if nq_resp.hovered() {
            ui.output_mut(|o| o.cursor_icon = egui::CursorIcon::PointingHand);
            nq_style.stroke.color.linear_multiply(0.15)
        } else {
            Color32::TRANSPARENT
        };
        ui.painter().rect_filled(nq_rect, title_btn_cr, nq_fill);
        ui.painter().text(nq_rect.center(), Align2::CENTER_CENTER, nq_label, nq_font, nq_style.text);
        if nq_resp.clicked() {
            self.new_query_from_context();
        }
        // 仅活跃按钮
        cursor_x -= 10.0;
        let ao_label = tr!("仅活跃");
        let ao_style = if self.sidebar_active_only {
            mini_accent_active_style(&self.theme.colors, self.theme.fonts.sm)
        } else {
            mini_subtle_style(&self.theme.colors, self.theme.fonts.sm)
        };
        let ao_font = FontId::new(ao_style.font_size, FontFamily::Proportional);
        let ao_galley = ui.fonts_mut(|f| f.layout(ao_label.to_string(), ao_font.clone(), ao_style.text, f32::INFINITY));
        let ao_w = (ao_galley.rect.width() + 14.0).max(ao_style.min_width);
        cursor_x -= ao_w;
        let ao_rect = egui::Rect::from_min_size(egui::pos2(cursor_x, title_btn_y), Vec2::new(ao_w, title_btn_h));
        let ao_resp = ui.allocate_rect(ao_rect, egui::Sense::click());
        let ao_fill = if ao_resp.hovered() {
            ui.output_mut(|o| o.cursor_icon = egui::CursorIcon::PointingHand);
            ao_style.stroke.color.linear_multiply(0.15)
        } else {
            Color32::TRANSPARENT
        };
        ui.painter().rect_filled(ao_rect, title_btn_cr, ao_fill);
        ui.painter().text(ao_rect.center(), Align2::CENTER_CENTER, ao_label, ao_font, ao_style.text);
        if ao_resp.clicked() {
            self.sidebar_active_only = !self.sidebar_active_only;
        }
        // 更新 badge — 标题栏区域（交通灯同一排），绝对定位
        if let Some(ref state) = self.update_state {
            if !self.update_dismissed {
                let accent = mini_accent_style(&self.theme.colors, self.theme.fonts.sm);
                let h = 18.0;
                let cr = egui::CornerRadius::same(self.theme.colors.radius_md as u8);
                let sidebar_w = ui.available_width();
                let badge_y = 9.0; // 标题栏内与交通灯对齐
                match state {
                    UpdateState::Available(info) => {
                        let label = format!("{}v{}  ↓", tr!("更新"), info.version);
                        let font = FontId::new(palette.fonts.xs, FontFamily::Proportional);
                        let galley = ui.fonts_mut(|f| f.layout(label.clone(), font.clone(), palette.selection_stroke, f32::INFINITY));
                        let badge_w = (galley.rect.width() + 14.0).max(38.0);
                        let badge_rect = egui::Rect::from_min_size(
                            egui::pos2(sidebar_w - badge_w - 10.0, badge_y),
                            Vec2::new(badge_w, h),
                        );
                        let response = ui.allocate_rect(badge_rect, egui::Sense::click());
                        if response.hovered() {
                            ui.painter().rect_filled(badge_rect, cr, accent.fill.linear_multiply(1.15));
                            ui.output_mut(|o| o.cursor_icon = egui::CursorIcon::PointingHand);
                        } else {
                            ui.painter().rect_filled(badge_rect, cr, accent.fill);
                        }
                        ui.painter().text(badge_rect.center(), Align2::CENTER_CENTER, &label, font, palette.selection_stroke);
                        if response.clicked() {
                            *pending_update_action = Some(UpdateAction::StartDownload);
                        }
                    }
                    UpdateState::Downloading { downloaded, total } => {
                        let pct_text = if *total > 0 { format!("{}%", (*downloaded * 100) / *total) } else { format_bytes(*downloaded) };
                        let font = FontId::new(10.5, FontFamily::Proportional);
                        let galley = ui.fonts_mut(|f| f.layout(pct_text.clone(), font.clone(), palette.selection_stroke, f32::INFINITY));
                        let badge_w = (galley.rect.width() + 14.0).max(50.0);
                        let badge_rect = egui::Rect::from_min_size(
                            egui::pos2(sidebar_w - badge_w - 10.0, badge_y),
                            Vec2::new(badge_w, h),
                        );
                        let _ = ui.allocate_rect(badge_rect, egui::Sense::hover());
                        ui.painter().rect_filled(badge_rect, cr, accent.fill);
                        let fraction = if *total > 0 { *downloaded as f32 / *total as f32 } else { 0.0 };
                        if fraction > 0.0 {
                            let fill_w = badge_rect.width() * fraction;
                            let progress_rect = egui::Rect::from_min_size(badge_rect.min, Vec2::new(fill_w, badge_rect.height()));
                            ui.painter().rect_filled(progress_rect, cr, accent.fill.linear_multiply(1.3));
                        }
                        ui.painter().text(badge_rect.center(), Align2::CENTER_CENTER, &pct_text, font, palette.selection_stroke);
                    }
                    UpdateState::ReadyToApply { .. } => {
                        let label = tr!("重启完成更新");
                        let font = FontId::new(palette.fonts.xs, FontFamily::Proportional);
                        let galley = ui.fonts_mut(|f| f.layout(label.to_string(), font.clone(), palette.selection_stroke, f32::INFINITY));
                        let badge_w = (galley.rect.width() + 14.0).max(38.0);
                        let badge_rect = egui::Rect::from_min_size(
                            egui::pos2(sidebar_w - badge_w - 10.0, badge_y),
                            Vec2::new(badge_w, h),
                        );
                        let response = ui.allocate_rect(badge_rect, egui::Sense::click());
                        if response.hovered() {
                            ui.painter().rect_filled(badge_rect, cr, accent.fill.linear_multiply(1.15));
                            ui.output_mut(|o| o.cursor_icon = egui::CursorIcon::PointingHand);
                        } else {
                            ui.painter().rect_filled(badge_rect, cr, accent.fill);
                        }
                        ui.painter().text(badge_rect.center(), Align2::CENTER_CENTER, label, font, palette.selection_stroke);
                        if response.clicked() {
                            *pending_update_action = Some(UpdateAction::Apply);
                        }
                    }
                    UpdateState::Error(_) => {
                        let label = tr!("重试");
                        let font = FontId::new(palette.fonts.xs, FontFamily::Proportional);
                        let galley = ui.fonts_mut(|f| f.layout(label.to_string(), font.clone(), Color32::WHITE, f32::INFINITY));
                        let badge_w = (galley.rect.width() + 14.0).max(38.0);
                        let badge_rect = egui::Rect::from_min_size(
                            egui::pos2(sidebar_w - badge_w - 10.0, badge_y),
                            Vec2::new(badge_w, h),
                        );
                        let response = ui.allocate_rect(badge_rect, egui::Sense::click());
                        let colors = &self.theme.colors;
                        let err_fill = colors.error_badge_fill;
                        let err_text = colors.error_badge_text;
                        if response.hovered() {
                            ui.painter().rect_filled(badge_rect, cr, err_fill.linear_multiply(1.15));
                            ui.output_mut(|o| o.cursor_icon = egui::CursorIcon::PointingHand);
                        } else {
                            ui.painter().rect_filled(badge_rect, cr, err_fill);
                        }
                        ui.painter().text(badge_rect.center(), Align2::CENTER_CENTER, label, font, err_text);
                        if response.clicked() {
                            *pending_update_action = Some(UpdateAction::Retry);
                        }
                    }
                }
            }
        }
        ui.add_space(8.0);
        egui::Frame::new()
            .fill(palette.search_bg)
            .stroke(Stroke::NONE)
            .corner_radius(self.theme.colors.radius_lg)
            .inner_margin(egui::Margin::symmetric(8, 5))
            .outer_margin(egui::Margin::symmetric(10, 0))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    let text_width = ui.available_width() - 20.0;
                    let search_response = ui.add(
                        TextEdit::singleline(&mut self.search_keyword)
                            .hint_text(RichText::new(tr!("搜索")).color(ui.visuals().weak_text_color()))
                            .desired_width(text_width)
                            .frame(false),
                    );
                    if search_response.clicked() || search_response.has_focus() {
                        self.sidebar_has_focus = true;
                    }
                    // 搜索框失焦 → 确认搜索
                    let was_focused = self.search_field_focused;
                    self.search_field_focused = search_response.has_focus();
                    if was_focused && !search_response.has_focus() {
                        self.committed_search = self.search_keyword.clone();
                        // Enter 提交后保持焦点
                        if ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                            search_response.request_focus();
                        }
                    }
                    // 用户主动清空 → 清除搜索
                    if search_response.changed() && self.search_keyword.is_empty() {
                        self.committed_search.clear();
                    }
                    // 清空按钮（始终渲染，空白时不可见，避免布局跳动）
                    let has_text = !self.search_keyword.is_empty();
                    let clear_btn = ui.add(
                        egui::Button::new(
                            RichText::new("✕").size(self.theme.fonts.xs).color(
                                if has_text { ui.visuals().weak_text_color() } else { Color32::TRANSPARENT },
                            ),
                        )
                        .frame(false),
                    );
                    if clear_btn.clicked() && has_text {
                        self.search_keyword.clear();
                        self.committed_search.clear();
                        search_response.request_focus();
                    }
                });
            });
        ui.add_space(6.0);

        egui::ScrollArea::vertical()
            .id_salt("sidebar-tree-scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let keyword = self.committed_search.to_ascii_lowercase();
                let is_searching = !keyword.is_empty();

                // 搜索开始：保存展开状态，自动展开匹配路径；搜索结束：恢复原状态
                let prev_keyword = self.pre_search_expanded.as_ref().map(|_| true);
                let has_keyword = is_searching;
                match (prev_keyword.is_some(), has_keyword) {
                    (false, true) => {
                        // 搜索开始：保存当前展开状态，自动展开匹配路径
                        self.pre_search_expanded = Some(self.expanded_nodes.clone());
                        let children_by_node = self.children_by_node.clone();
                        for conn in &self.connections {
                            if self.tree_contains_keyword(&conn.id, &keyword) {
                                self.expanded_nodes.insert(conn.id.clone());
                            }
                            if let Some(roots) = self.roots_by_connection.get(&conn.id).cloned() {
                                for root in &roots {
                                    Self::collect_matching_ancestors(root, &keyword, &children_by_node, &mut self.expanded_nodes);
                                }
                            }
                        }
                    }
                    (true, false) => {
                        // 搜索结束：恢复原始展开状态
                        if let Some(saved) = self.pre_search_expanded.take() {
                            self.expanded_nodes = saved;
                        }
                    }
                    _ => {}
                }

                // ⊕ 定位：逐帧展开祖先节点，直到目标节点出现在树中
                if let Some(ref target_id) = self.sidebar_locate_node.clone() {
                    let conn_id = target_id.split(':').nth(1).unwrap_or("").to_string();
                    if !conn_id.is_empty() {
                        // 确保连接根节点已加载
                        if !self.roots_by_connection.contains_key(&conn_id)
                            && !self.loading_connections.contains(&conn_id)
                        {
                            self.load_connection_tree(&conn_id);
                        }
                        if self.roots_by_connection.contains_key(&conn_id) {
                            self.expanded_nodes.insert(conn_id.clone());
                        }

                        // 解析 target_id 的 db/schema 段，用于按字段匹配祖先节点
                        // 结构：{type}:{conn}:{db}[:{schema}]:{name}
                        let target_parts: Vec<&str> = target_id.split(':').collect();
                        // SQLite 表节点 ID 为 {type}:{conn}:{name}，不含 database 段，
                        // 其数据库名（文件 basename）从该连接根节点获取
                        let target_db: String = if target_id.starts_with("sqlite-table:") {
                            self.roots_by_connection
                                .get(&conn_id)
                                .and_then(|roots| {
                                    roots
                                        .iter()
                                        .find(|n| n.node_type == ExplorerNodeType::Database)
                                })
                                .and_then(|n| n.database.as_deref())
                                .unwrap_or("")
                                .to_string()
                        } else {
                            target_parts
                                .get(2)
                                .copied()
                                .unwrap_or("")
                                .to_string()
                        };
                        let target_schema = target_parts.get(3).copied().unwrap_or("");

                        // 展开所有祖先节点（Database / Schema 节点无法用 ID 前缀匹配，因为
                        // 前缀是 *-db:/*-schema: 而目标表是 *-table:/*-coll:）
                        let all_expandable: Vec<ExplorerNode> = self.roots_by_connection
                            .values()
                            .flatten()
                            .chain(self.children_by_node.values().flatten())
                            .filter(|n| n.expandable && n.connection_id == conn_id)
                            .cloned()
                            .collect();

                        for node in &all_expandable {
                            let is_ancestor = match node.node_type {
                                ExplorerNodeType::Database => {
                                    node.database.as_deref() == Some(target_db.as_str())
                                }
                                ExplorerNodeType::Schema => {
                                    node.database.as_deref() == Some(target_db.as_str())
                                        && node.schema.as_deref() == Some(target_schema)
                                }
                                _ => false,
                            };
                            if is_ancestor {
                                self.expanded_nodes.insert(node.id.clone());
                                if !self.children_by_node.contains_key(&node.id)
                                    && !self.loading_nodes.contains(&node.id)
                                {
                                    self.load_children(&conn_id, node);
                                }
                            }
                        }
                    }
                }

                let connection_count = self.connections.len();

                // 收集每行 rect
                let mut row_rects: Vec<(String, egui::Rect)> = Vec::new();

                // 按 Escape 取消拖拽
                if self.sidebar_drag_source.is_some()
                    && ui.input(|i| i.key_pressed(egui::Key::Escape))
                {
                    self.sidebar_drag_source = None;
                }

                for (_index, connection) in self.connections.clone().into_iter().enumerate() {
                    // 活跃模式：只显示已加载树的连接
                    if self.sidebar_active_only && !self.active_connections.contains_key(&connection.id) {
                        continue;
                    }
                    // 搜索时只查已打开（已加载树）的连接
                    if is_searching {
                        let has_tree = self.roots_by_connection.contains_key(&connection.id);
                        if !has_tree
                            || (!connection.name.to_ascii_lowercase().contains(&keyword)
                                && !self.tree_contains_keyword(&connection.id, &keyword))
                        {
                            continue;
                        }
                    }
                    let status = self.services.connection_status(&connection.id);
                    let dot = match status.state {
                        core_domain::ConnectionState::Connected => palette.success,
                        core_domain::ConnectionState::Failed => palette.danger,
                        core_domain::ConnectionState::Disconnected => palette.muted_dot,
                        core_domain::ConnectionState::Reconnecting => palette.warning,
                    };
                    let selected = self.selected_tree_item.as_deref() == Some(&connection.id);

                    // 拖拽状态
                    let dragging = self.sidebar_drag_source.as_deref() == Some(&connection.id);

                    // 记录行开始位置
                    let row_start = ui.cursor().min;

                    // 拖拽指示线
                    let dragging_other = self.sidebar_drag_source.is_some() && !dragging;
                    if !is_searching && dragging_other {
                        let ptr_y = ui.input(|i| i.pointer.hover_pos().map(|p| p.y));
                        if let Some(y) = ptr_y {
                            // 使用固定行高计算项区域
                            let row_height = 22.0;
                            let row_rect = egui::Rect::from_min_size(
                                row_start,
                                egui::vec2(ui.available_width(), row_height),
                            );
                            let is_above = y >= row_rect.top() && y < row_rect.center().y;
                            let is_below = y >= row_rect.center().y && y < row_rect.bottom();
                            if is_above {
                                ui.painter().hline(
                                    row_rect.x_range(),
                                    row_rect.top(),
                                    Stroke::new(2.0, palette.selection_stroke),
                                );
                            } else if is_below {
                                ui.painter().hline(
                                    row_rect.x_range(),
                                    row_rect.bottom(),
                                    Stroke::new(2.0, palette.selection_stroke),
                                );
                            }
                        }
                    }

                    // 连接行
                    let conn_expanded = self.expanded_nodes.contains(&connection.id);
                    ui.horizontal(|ui| {
                        ui.add_space(2.0);
                        // 始终显示展开/折叠箭头
                        let expand_response = ui.add(
                            egui::Button::new(
                                RichText::new(if conn_expanded { "▼" } else { "▶" })
                                    .size(self.theme.fonts.xl)
                                    .color(if conn_expanded {
                                        palette.expand_arrow
                                    } else if selected {
                                        palette.selection_text
                                    } else {
                                        palette.weak_text
                                    }),
                            )
                            .fill(Color32::TRANSPARENT)
                            .stroke(Stroke::NONE)
                            .min_size(Vec2::new(16.0, 18.0)),
                        );
                        if expand_response.clicked() && !self.loading_connections.contains(&connection.id) {
                            pending_actions
                                .push(SidebarAction::OpenConnection(connection.id.clone()));
                        }
                        let is_conn_loading = self.loading_connections.contains(&connection.id);
                        let kind_badge = connection_kind_badge(&connection.kind);
                        let spinner_width = if is_conn_loading { 20.0 } else { 0.0 };
                        let response = tree_row_button(
                            ui,
                            &connection.name,
                            selected && !dragging,
                            true,
                            ui.available_width() - 80.0 - spinner_width,
                        );
                        if is_conn_loading {
                            ui.add(egui::Spinner::new().size(self.theme.fonts.xl));
                        }
                        if !dragging {
                            response.context_menu(|ui| {
                                ctx_menu_style(ui);
                                // 新建数据库（仅已打开的连接可用）
                                let kind = connection.kind;
                                let is_connected = matches!(
                                    self.services.connection_status(&connection.id).state,
                                    core_domain::ConnectionState::Connected | core_domain::ConnectionState::Reconnecting
                                );
                                // MongoDB 数据库随集合创建，SQLite 单文件库，都不提供单独建库入口
                                if matches!(kind, DatabaseKind::MySql | DatabaseKind::Postgres | DatabaseKind::MongoDb) {
                                    let new_db_btn = ui.add_enabled(
                                        is_connected,
                                        egui::Button::new(tr!("新建数据库")),
                                    );
                                    if new_db_btn.clicked() {
                                        let ddl = DdlInputDialog {
                                            title: tr!("新建数据库").into(),
                                            placeholder: tr!("数据库名称").into(),
                                            value: String::new(),
                                            action: DdlAction::CreateDatabase {
                                                connection_id: connection.id.clone(),
                                            },
                                            confirm_on_enter: false,
                                            charset: kind.default_charset().to_string(),
                                            collation: String::new(),
                                            second_placeholder: if kind == DatabaseKind::MongoDb { tr!("集合名称").into() } else { String::new() },
                                            second_value: String::new(),
                                        };
                                        pending_actions.push(SidebarAction::DdlInput(ddl));
                                        ui.close();
                                    }
                                    ui.separator();
                                }
                                if ui.button(tr!("新建查询")).clicked() {
                                    let conn_id = connection.id.clone();
                                    // 同一连接下沿用激活标签页的数据库
                                    let database = match self.active_tab_connection_context() {
                                        Some((active_connection, database))
                                            if active_connection == conn_id =>
                                        {
                                            database
                                        }
                                        _ => None,
                                    };
                                    self.create_query_tab(Some(conn_id), database, None);
                                    self.record_recent_tab();
                                    ui.close();
                                }
                                if ui.button(tr!("编辑连接")).clicked() {
                                    let conn = connection.clone();
                                    self.open_edit_connection_dialog(&conn);
                                    ui.close();
                                }
                                if ui.button(tr!("复制连接")).clicked() {
                                    let conn = connection.clone();
                                    self.open_copy_connection_dialog(&conn);
                                    ui.close();
                                }
                                if ui.button(tr!("关闭连接")).clicked() {
                                    self.disconnect_connection(&connection.id);
                                    ui.close();
                                }
                                ui.separator();
                                if menu_button_with_shortcut(ui, tr!("刷新"), &format!("{}+R", MOD_KEY)) {
                                    pending_actions.push(SidebarAction::RefreshConnection(
                                        connection.id.clone(),
                                    ));
                                    ui.close();
                                }
                                if ui.button(tr!("刷新元数据缓存")).clicked() {
                                    pending_actions.push(SidebarAction::ClearMetadataCache(
                                        connection.id.clone(),
                                    ));
                                    ui.close();
                                }
                                ui.separator();
                                if ui.button(tr!("删除连接")).clicked() {
                                    self.pending_delete_connection = Some((connection.id.clone(), false));
                                    ui.close();
                                }
                            });
                            if response.clicked() || response.secondary_clicked() {
                                self.sidebar_has_focus = true;
                                self.selected_connection = Some(connection.id.clone());
                                self.selected_tree_item = Some(connection.id.clone());
                            }
                            if response.double_clicked() && !is_conn_loading {
                                pending_actions
                                    .push(SidebarAction::OpenConnection(connection.id.clone()));
                            }
                            if response.drag_started() {
                                self.sidebar_drag_source = Some(connection.id.clone());
                            }
                        }
                        ui.add_space(2.0);
                        ui.colored_label(dot, "●");
                        ui.label(kind_badge.color(palette.weak_text));
                    });

                    // 记录行结束位置
                    let row_end = ui.cursor().min;
                    row_rects.push((connection.id.clone(), egui::Rect::from_min_max(row_start, row_end)));

                    if let Some(nodes) = self.roots_by_connection.get(&connection.id).cloned() {
                        if conn_expanded {
                            // 仅活跃模式：只渲染已打开的数据库
                            let active_dbs = if self.sidebar_active_only {
                                self.active_connections.get(&connection.id).cloned()
                            } else {
                                None
                            };
                            for node in &nodes {
                                if let Some(ref dbs) = active_dbs {
                                    if !dbs.is_empty() && !dbs.contains(&node.id) {
                                        continue;
                                    }
                                }
                                self.render_node(ui, node, 1, &mut pending_actions, false);
                            }
                        }
                    }

                    ui.add_space(4.0);
                }

                // 拖拽释放检测（循环结束后统一处理）
                let pointer_released = ui.input(|i| i.pointer.any_released());
                if pointer_released && self.sidebar_drag_source.is_some() {
                    let ptr_y = ui.input(|i| i.pointer.hover_pos().map(|p| p.y));
                    let mut drop_index = None;
                    if let Some(y) = ptr_y {
                        for (idx, (_id, rect)) in row_rects.iter().enumerate() {
                            if y >= rect.top() && y <= rect.bottom() {
                                if y < rect.center().y {
                                    drop_index = Some(idx);
                                } else {
                                    drop_index = Some(idx + 1);
                                }
                                break;
                            }
                        }
                        // 鼠标在所有行下方
                        if drop_index.is_none() {
                            if let Some(last_rect) = row_rects.last() {
                                if y > last_rect.1.bottom() {
                                    drop_index = Some(connection_count);
                                }
                            }
                        }
                    }
                    if let Some(target) = drop_index {
                        self.commit_sidebar_drag_reorder(target);
                    } else {
                        self.sidebar_drag_source = None;
                    }
                }
            });

        let should_repaint = !pending_actions.is_empty();
        for action in pending_actions {
            match action {
                SidebarAction::OpenConnection(connection_id) => {
                    if self.expanded_nodes.contains(&connection_id) {
                        // 折叠：只移除展开标记，保留缓存数据，再次展开时原样恢复
                        self.expanded_nodes.remove(&connection_id);
                        self.selected_tree_item = Some(connection_id.clone());
                        let name = self.connection_name(&connection_id);
                        self.status_message = tr!("已折叠连接 {}", name);
                    } else if self.roots_by_connection.contains_key(&connection_id) {
                        // 重新展开：缓存还在，直接恢复（子节点展开状态不变）
                        self.expanded_nodes.insert(connection_id.clone());
                    } else {
                        // 首次加载
                        self.load_connection_tree(&connection_id);
                    }
                }
                SidebarAction::ToggleNode(connection_id, node) => {
                    if self.expanded_nodes.contains(&node.id) {
                        self.expanded_nodes.remove(&node.id);
                    } else {
                        self.expanded_nodes.insert(node.id.clone());
                        // 双击展开数据库也算活跃
                        if node.node_type == ExplorerNodeType::Database {
                            self.active_connections.entry(connection_id.clone()).or_default().insert(node.id.clone());
                        }
                        if !self.children_by_node.contains_key(&node.id)
                            && !self.loading_nodes.contains(&node.id)
                        {
                            self.load_children(&connection_id, &node);
                        }
                    }
                }
                SidebarAction::OpenTable { node, load_data, force_new_tab } => self.open_table_tab(&node, load_data, force_new_tab),
                SidebarAction::OpenTableDdl { node } => self.open_table_ddl(&node),
                SidebarAction::OpenRoutine { node, force_new_tab } => self.open_routine_tab(&node, force_new_tab),
                SidebarAction::OpenTableSummary { connection_id, database, schema, db_label, ddl_target } => {
                    let database_kind = self.database_kind_for_connection(&connection_id);
                    // PostgreSQL 双击数据库（schema=None）→ 打开 schema 列表
                    if database_kind == DatabaseKind::Postgres && schema.is_none() {
                        if let Some(idx) = self.tabs.iter().position(|t| {
                            matches!(t, WorkspaceTab::SchemaSummary(ts) if
                                ts.connection_id == connection_id
                                && ts.database == database
                            )
                        }) {
                            let tab = self.tabs.remove(idx);
                            self.tabs.push(tab);
                            self.active_tab = self.tabs.len().saturating_sub(1);
                            self.scroll_tabs_to_end = true;
                        } else {
                            let tab_id = format!("schema-summary-{}", uuid::Uuid::new_v4());
                            let conn_name = self.connections.iter().find(|c| c.id == connection_id).map(|c| c.name.as_str()).unwrap_or(&connection_id);
                            let label = tr!("{}@{} 模式列表", db_label, conn_name);
                            let state = SchemaSummaryTabState {
                                id: tab_id.clone(),
                                title: label,
                                connection_id: connection_id.clone(),
                                database: database.clone(),
                                database_kind,
                                loading: true,
                                schemas: Vec::new(),
                                selected_indices: HashSet::new(),
                                sort_column: None,
                                sort_ascending: true,
                                search_filter: String::new(),
                                needs_reload: false,
                                pending_actions: Vec::new(),
                                col_widths: Vec::new(),
                                resize_drag: None,
                                cached_sorted_indices: Vec::new(),
                                cached_filter: String::new(),
                                cached_sort_col: None,
                                cached_sort_asc: true,
                                cached_data_len: 0,
                            };
                            self.tabs.push(WorkspaceTab::SchemaSummary(state));
                            self.active_tab = self.tabs.len().saturating_sub(1);
                            self.scroll_tabs_to_end = true;
                            self.record_recent_tab();

                            let services = self.services.clone();
                            let handle = self.runtime.handle().clone();
                            let (sender, receiver) = mpsc::channel();
                            self.pending_schema_summary.push((tab_id.clone(), receiver));
                            handle.spawn(async move {
                                let result = services.load_schemas_summary(&connection_id, &database).await;
                                let _ = sender.send(SchemaSummaryLoadResult {
                                    tab_id,
                                    result: result.map_err(|e| e.to_string()),
                                });
                            });
                        }
                    } else {
                    // 检查是否已有相同库的表汇总标签页，有则移到最右侧并切换
                    if let Some(idx) = self.tabs.iter().position(|t| {
                        matches!(t, WorkspaceTab::TableSummary(ts) if
                            ts.connection_id == connection_id
                            && ts.database == database
                            && ts.schema == schema
                        )
                    }) {
                        let tab = self.tabs.remove(idx);
                        self.tabs.push(tab);
                        self.active_tab = self.tabs.len().saturating_sub(1);
                        self.scroll_tabs_to_end = true;
                    } else {
                    let tab_id = format!("table-summary-{}", uuid::Uuid::new_v4());
                    let conn_name = self.connections.iter().find(|c| c.id == connection_id).map(|c| c.name.as_str()).unwrap_or(&connection_id);
                    let label = if database_kind == DatabaseKind::MongoDb {
                        tr!("{}@{} 集合信息", db_label, conn_name)
                    } else {
                        tr!("{}@{} 表信息", db_label, conn_name)
                    };
                    let state = TableSummaryTabState {
                        id: tab_id.clone(),
                        title: label.clone(),
                        connection_id: connection_id.clone(),
                        database: database.clone(),
                        schema: schema.clone(),
                        database_kind,
                        loading: true,
                        table_summaries: Vec::new(),
                        selected_indices: HashSet::new(),
                        sort_column: None,
                        sort_ascending: true,
                        search_filter: String::new(),
                        filter: SummaryFilter::Tables,
                        routines_loaded: false,
                        routine_summaries: Vec::new(),
                        needs_reload: false,
                        pending_open_table: None,
                        pending_select_table: None,
                        pending_scroll_row: None,
                        pending_actions: Vec::new(),
                        col_widths: Vec::new(),
                        resize_drag: None,
                        renaming_row: None,
                        rename_edit: String::new(),
                        rename_focus_requested: false,
                        pending_stats: HashSet::new(),
                        stats_loading: false,
                        stats_sender: None,
                        stats_receiver: None,
                        cached_sorted_indices: Vec::new(),
                        cached_filter: String::new(),
                        cached_sort_col: None,
                        cached_sort_asc: true,
                        cached_data_len: 0,
                        cached_summary_filter: SummaryFilter::Tables,
                        ddl_panel_visible: self.ddl_panel_default_expanded,
                        ddl_panel_width: 320.0,
                        ddl_loading: false,
                        ddl_target: None,
                        ddl_text: None,
                        ddl_error: None,
                    };
                    self.tabs.push(WorkspaceTab::TableSummary(state));
                    self.active_tab = self.tabs.len().saturating_sub(1);
                    self.scroll_tabs_to_end = true;
                    self.record_recent_tab();

                    let services = self.services.clone();
                    let handle = self.runtime.handle().clone();
                    let (sender, receiver) = mpsc::channel();
                    self.pending_table_summary.push((tab_id.clone(), receiver));
                    handle.spawn(async move {
                        let result = services.load_tables_summary(&connection_id, &database, schema.as_deref()).await;
                        let _ = sender.send(TableSummaryLoadResult {
                            tab_id,
                            result: result.map_err(|e| e.to_string()),
                        });
                    });
                    } // end else (new tab)
                    } // end else (not PostgreSQL schema routing)

                    // ---- 追加：ddl_target 设置与异步加载 ----
                    if let Some(target) = ddl_target {
                        if let Some(WorkspaceTab::TableSummary(tab)) = self.tabs.get_mut(self.active_tab) {
                            tab.ddl_panel_visible = true;
                            tab.ddl_loading = true;
                            tab.ddl_text = None;
                            tab.ddl_error = None;
                            tab.ddl_target = Some(if matches!(target.node_type, ExplorerNodeType::Procedure | ExplorerNodeType::Function) {
                                DdlTarget::Routine(target.clone())
                            } else {
                                DdlTarget::Table(target.clone())
                            });
                            // 侧边栏"查看定义"打开后，待数据加载完成自动选中该对象
                            tab.pending_select_table = Some((
                                target.name.clone(),
                                match target.node_type {
                                    ExplorerNodeType::Procedure => SummaryFilter::Procedures,
                                    ExplorerNodeType::Function => SummaryFilter::Functions,
                                    ExplorerNodeType::View => SummaryFilter::Views,
                                    _ => SummaryFilter::Tables,
                                },
                            ));
                            let tab_id = tab.id.clone();
                            let node = target.clone();
                            let services = self.services.clone();
                            let (sender, receiver) = mpsc::channel();
                            self.pending_ddl_load.insert(tab_id.clone(), receiver);
                            let is_routine = matches!(node.node_type, ExplorerNodeType::Procedure | ExplorerNodeType::Function);
                            let is_proc = matches!(node.node_type, ExplorerNodeType::Procedure);
                            let connection_id = node.connection_id.clone();
                            let database = node.database.clone();
                            let schema = node.schema.clone();
                            let name = node.name.clone();
                            self.runtime.handle().spawn(async move {
                                let result = if is_routine {
                                    let routine = core_domain::RoutineRef {
                                        connection_id,
                                        database,
                                        schema,
                                        name,
                                        is_procedure: is_proc,
                                    };
                                    services.load_routine_definition(&routine).await.map(|d| d.create_sql.unwrap_or_default())
                                } else {
                                    let table = TableRef {
                                        connection_id,
                                        database,
                                        schema,
                                        table: name,
                                        is_view: matches!(node.node_type, ExplorerNodeType::View),
                                    };
                                    services.load_table_definition(&table).await.map(|d| d.create_sql.unwrap_or_default())
                                };
                                let _ = sender.send(DdlLoadResult {
                                    tab_id,
                                    result: result.map_err(|e| e.to_string()),
                                });
                            });
                        }
                    }
                }
                SidebarAction::RefreshConnection(connection_id) => {
                    self.collapse_connection_tree(&connection_id);
                    self.load_connection_tree(&connection_id);
                    self.status_message = tr!("正在刷新连接 {}...", self.connection_name(&connection_id));
                }
                SidebarAction::ClearMetadataCache(connection_id) => {
                    // 外部工具可能改过表结构：清掉内存与持久化缓存后重新抓取
                    self.services.clear_metadata_cache(&connection_id);
                    self.schema_cache.clear_connection(&connection_id);
                    self.cache_loaded_connections.remove(&connection_id);
                    self.prefetched_databases.remove(&connection_id);
                    self.schema_load_attempted.remove(&connection_id);
                    self.ensure_metadata_cache(&connection_id);
                    self.spawn_schema_load(connection_id.clone());
                    self.load_connection_tree(&connection_id);
                    self.status_message = tr!("已清空元数据缓存，正在重新加载...").into();
                }
                SidebarAction::RefreshNode(connection_id, node) => {
                    if !self.loading_nodes.contains(&node.id) {
                        self.children_by_node.remove(&node.id);
                        // Reload children under this node if it is expanded
                        if self.expanded_nodes.contains(&node.id) {
                            self.load_children(&connection_id, &node);
                            // status_message is set inside load_children on success/error
                        } else {
                            self.status_message = tr!("已刷新 {}", node.name);
                        }
                    }
                }
                SidebarAction::DdlInput(dialog) => {
                    self.ddl_input_dialog = Some(dialog);
                }
                SidebarAction::DdlDelete(pending) => {
                    self.ddl_pending_delete = Some(pending);
                }
                SidebarAction::CreateTable { connection_id, database, schema } => {
                    let kind = self.database_kind_for_connection(&connection_id);
                    let state = CreateTableState {
                        id: uuid::Uuid::new_v4().to_string(),
                        connection_id,
                        database,
                        schema,
                        database_kind: kind,
                        table_name: String::new(),
                        engine: "InnoDB".into(),
                        charset: "utf8mb4".into(),
                        table_comment: String::new(),
                        columns: vec![
                            EditableColumn {
                                name: "id".into(),
                                original_name: String::new(),
                                data_type: if kind == DatabaseKind::Postgres {
                                    "SERIAL".into()
                                } else {
                                    "INT".into()
                                },
                                nullable: false,
                                primary_key: true,
                                auto_increment: true,
                                on_update_current_timestamp: false,
                                default_value: String::new(),
                                comment: tr!("主键").into(),
                                is_new: true,
                                is_dropped: false,
                                needs_focus: false,
                            },
                        ],
                        pending_indexes: Vec::new(),
                        add_index_dialog_open: false,
                        add_index_needs_focus: false,
                        new_index_name: String::new(),
                        new_index_columns: Vec::new(),
                        new_index_unique: false,
                        new_index_kind: default_index_kind(kind),
                        new_index_method: default_index_method(kind),
                        active_view: CreateTableView::Columns,
                        error: None,
                        needs_focus: true,
                        loading: false,
                        selected_column_index: None,
                        index_col_widths: Vec::new(),
                        index_resize_drag: None,
                    };
                    self.tabs.push(WorkspaceTab::CreateTable(state));
                    self.active_tab = self.tabs.len().saturating_sub(1);
                    self.scroll_tabs_to_end = true;
                    self.record_recent_tab();
                }
                SidebarAction::CommitTreeRename => {
                    self.commit_tree_rename();
                }
                SidebarAction::CancelTreeRename => {
                    self.tree_rename = None;
                }
                SidebarAction::StartTreeRename(node) => {
                    self.start_tree_rename(&node);
                }
            }
        }
        if should_repaint {
            ui.ctx().request_repaint();
        }
    }

pub(super) fn render_node(
        &mut self,
        ui: &mut egui::Ui,
        node: &ExplorerNode,
        depth: usize,
        actions: &mut Vec<SidebarAction>,
        _under_user_expanded: bool,
    ) {
        let palette = MacUiPalette::from(&self.theme);
        let keyword = self.committed_search.to_ascii_lowercase();
        let is_searching = !keyword.is_empty();
        let node_matches = node.name.to_ascii_lowercase().contains(&keyword);
        let children_match = self.node_or_children_match(node, &keyword);

        // 搜索过滤：不匹配且子节点也不匹配的节点直接跳过
        if is_searching && !node_matches && !children_match {
            return;
        }

        // 节点行矩形（horizontal 闭包内赋值，供 ⊕ 定位滚动使用）
        let mut node_row_rect = None;

        ui.horizontal(|ui| {
            let selected = self.selected_tree_item.as_deref() == Some(&node.id);
            ui.add_space((depth * 12) as f32);
            if node.expandable {
                let is_expanded = self.expanded_nodes.contains(&node.id);
                let expand_response = ui.add(
                    egui::Button::new(
                        RichText::new(if is_expanded { "▼" } else { "▶" }).color(if is_expanded {
                            palette.expand_arrow
                        } else if selected {
                            palette.selection_text
                        } else {
                            palette.weak_text
                        }),
                    )
                    .fill(Color32::TRANSPARENT)
                    .stroke(Stroke::NONE)
                    .min_size(Vec2::new(12.0, 18.0)),
                );
                expand_response
                    .clone()
                    .on_hover_cursor(egui::CursorIcon::PointingHand);
                if expand_response.clicked() && !self.loading_nodes.contains(&node.id) {
                    actions.push(SidebarAction::ToggleNode(
                        node.connection_id.clone(),
                        node.clone(),
                    ));
                }
            } else {
                ui.add_sized([18.0, 18.0], egui::Label::new(""));
            }

            if node.node_type == ExplorerNodeType::Database {
                let (rect, _) =
                    ui.allocate_exact_size(egui::vec2(18.0, 18.0), egui::Sense::hover());
                let color = if selected {
                    palette.selection_text
                } else {
                    palette.weak_text
                };
                draw_database_cylinder(ui.painter(), rect, color);
            } else {
                ui.add_sized(
                    [18.0, 18.0],
                    egui::Label::new(
                        RichText::new(node_icon_symbol(node.node_type))
                            .size(self.theme.fonts.heading)
                            .color(if selected {
                                palette.selection_text
                            } else {
                                palette.weak_text
                            }),
                    ),
                );
            }
            let is_node_loading = self.loading_nodes.contains(&node.id);
            let spinner_width = if is_node_loading { 20.0 } else { 0.0 };
            let is_renaming = self.tree_rename.as_ref().map_or(false, |r| r.node_id == node.id);
            if is_renaming {
                let has_pending = self.tree_rename.as_ref().unwrap().pending.is_some();
                if has_pending {
                    // 异步操作进行中：显示新名称 + loading spinner
                    let new_name = self.tree_rename.as_ref().unwrap().edit_value.clone();
                    ui.label(RichText::new(&new_name).size(self.theme.fonts.md));
                    ui.add(egui::Spinner::new().size(self.theme.fonts.xl));
                } else if self.sidebar_esc_pressed {
                    actions.push(SidebarAction::CancelTreeRename);
                } else if self.sidebar_enter_pressed {
                    actions.push(SidebarAction::CommitTreeRename);
                } else {
                    let rename = self.tree_rename.as_mut().unwrap();
                    let te = egui::TextEdit::singleline(&mut rename.edit_value)
                        .desired_width(ui.available_width() - spinner_width)
                        .font(egui::FontId::new(self.theme.fonts.md, FontFamily::Proportional));
                    let te_response = ui.add(te);
                    te_response.request_focus();
                    // 点击其他区域失焦 → 取消编辑
                    if te_response.lost_focus() {
                        actions.push(SidebarAction::CancelTreeRename);
                    }
                }
                if is_node_loading {
                    ui.add(egui::Spinner::new().size(self.theme.fonts.xl));
                }
            } else {
            let response = tree_row_button(
                ui,
                &node.name,
                selected,
                false,
                ui.available_width() - spinner_width,
            );
            node_row_rect = Some(response.rect);
            if is_node_loading {
                ui.add(egui::Spinner::new().size(self.theme.fonts.xl));
            }
            response.context_menu(|ui| {
                ctx_menu_style(ui);
                // Connection 节点：新建数据库（仅已打开的连接可用）
                if matches!(node.node_type, ExplorerNodeType::Connection) {
                    let kind = self.database_kind_for_connection(&node.connection_id);
                    let is_connected = matches!(
                        self.services.connection_status(&node.connection_id).state,
                        core_domain::ConnectionState::Connected | core_domain::ConnectionState::Reconnecting
                    );
                    if matches!(kind, DatabaseKind::MySql | DatabaseKind::Postgres | DatabaseKind::MongoDb) {
                        let new_db_btn = ui.add_enabled(
                            is_connected,
                            egui::Button::new(tr!("新建数据库")),
                        );
                        if new_db_btn.clicked() {
                            actions.push(SidebarAction::DdlInput(DdlInputDialog {
                                title: tr!("新建数据库").into(),
                                placeholder: tr!("数据库名称").into(),
                                value: String::new(),
                                action: DdlAction::CreateDatabase {
                                    connection_id: node.connection_id.clone(),
                                },
                                confirm_on_enter: false,
                                charset: kind.default_charset().to_string(),
                                collation: String::new(),
                                second_placeholder: if kind == DatabaseKind::MongoDb { tr!("集合名称").into() } else { String::new() },
                                second_value: String::new(),
                            }));
                            ui.close();
                        }
                        ui.separator();
                    }
                }
                // 数据库、Schema、表、视图节点可新建查询
                match node.node_type {
                    ExplorerNodeType::Database | ExplorerNodeType::Schema => {
                        let kind = self.database_kind_for_connection(&node.connection_id);
                        // Database node: DDL actions
                        if matches!(node.node_type, ExplorerNodeType::Database) {
                            // 查看所有表/集合/模式信息（置顶）
                            let summary_label = if kind == DatabaseKind::MongoDb {
                                tr!("查看所有集合信息")
                            } else if kind == DatabaseKind::Postgres {
                                tr!("查看所有模式")
                            } else {
                                tr!("查看所有表信息")
                            };
                            if ui.button(summary_label).clicked() {
                                actions.push(SidebarAction::OpenTableSummary {
                                    connection_id: node.connection_id.clone(),
                                    database: node.name.clone(),
                                    schema: None,
                                    db_label: node.name.clone(),
                                    ddl_target: None,
                                });
                                ui.close();
                            }
                            ui.separator();
                            // 新建表 / 新建集合
                            let create_label = if kind == DatabaseKind::MongoDb {
                                tr!("新建集合")
                            } else {
                                tr!("新建表")
                            };
                            if ui.button(create_label).clicked() {
                                actions.push(SidebarAction::CreateTable {
                                    connection_id: node.connection_id.clone(),
                                    database: node.name.clone(),
                                    schema: if kind == DatabaseKind::Postgres {
                                        Some("public".into())
                                    } else {
                                        None
                                    },
                                });
                                ui.close();
                            }
                            if kind == DatabaseKind::Postgres {
                                if ui.button(tr!("新建 Schema")).clicked() {
                                    actions.push(SidebarAction::DdlInput(DdlInputDialog {
                                        title: tr!("新建 Schema").into(),
                                        placeholder: tr!("Schema 名称").into(),
                                        value: String::new(),
                                        action: DdlAction::CreateSchema {
                                            connection_id: node.connection_id.clone(),
                                            database: node.name.clone(),
                                        },
                                        confirm_on_enter: false,
                                        charset: String::new(),
                                        collation: String::new(),
                                        second_placeholder: String::new(),
                                        second_value: String::new(),
                                    }));
                                    ui.close();
                                }
                                if ui.button(tr!("重命名数据库")).clicked() {
                                    actions.push(SidebarAction::DdlInput(DdlInputDialog {
                                        title: tr!("重命名数据库").into(),
                                        placeholder: tr!("新名称").into(),
                                        value: node.name.clone(),
                                        action: DdlAction::RenameDatabase {
                                            connection_id: node.connection_id.clone(),
                                            old_name: node.name.clone(),
                                        },
                                        confirm_on_enter: false,
                                        charset: String::new(),
                                        collation: String::new(),
                                        second_placeholder: String::new(),
                                        second_value: String::new(),
                                    }));
                                    ui.close();
                                }
                            }
                            // 转储子菜单
                            let dump_label = if kind == DatabaseKind::MongoDb {
                                tr!("转储数据 ▸")
                            } else {
                                tr!("转储 ▸")
                            };
                            ctx_menu_button(ui, dump_label, |ui| {
                                if ui.button(tr!("仅结构")).clicked() {
                                    let conn_id = node.connection_id.clone();
                                    let k = self.database_kind_for_connection(&conn_id);
                                    self.trigger_sql_dump(
                                        conn_id,
                                        Some(node.name.clone()),
                                        None,
                                        None,
                                        false,
                                        k,
                                        false,
                                    );
                                    ui.close();
                                }
                                if ui.button(tr!("结构和数据")).clicked() {
                                    let conn_id = node.connection_id.clone();
                                    let k = self.database_kind_for_connection(&conn_id);
                                    self.trigger_sql_dump(
                                        conn_id,
                                        Some(node.name.clone()),
                                        None,
                                        None,
                                        false,
                                        k,
                                        true,
                                    );
                                    ui.close();
                                }
                            });
                            ui.separator();
                            if ui.button(tr!("删除数据库")).clicked() {
                                actions.push(SidebarAction::DdlDelete(DdlPendingDelete {
                                    title: tr!("删除数据库").into(),
                                    name: node.name.clone(),
                                    action: DdlAction::DropDatabase {
                                        connection_id: node.connection_id.clone(),
                                        name: node.name.clone(),
                                    },
                                    confirm_on_enter: false,
                                    is_truncate: false,
                                    batch_count: 1,
                                    names: Vec::new(),
                                }));
                                ui.close();
                            }
                            ui.separator();
                        }
                        // Schema node: DDL actions
                        if matches!(node.node_type, ExplorerNodeType::Schema) {
                            // 查看所有表信息（置顶）
                            if ui.button(tr!("查看所有表信息")).clicked() {
                                actions.push(SidebarAction::OpenTableSummary {
                                    connection_id: node.connection_id.clone(),
                                    database: node.database.clone().unwrap_or_default(),
                                    schema: Some(node.name.clone()),
                                    db_label: node.name.clone(),
                                    ddl_target: None,
                                });
                                ui.close();
                            }
                            ui.separator();
                            if ui.button(tr!("新建表")).clicked() {
                                actions.push(SidebarAction::CreateTable {
                                    connection_id: node.connection_id.clone(),
                                    database: node.database.clone().unwrap_or_default(),
                                    schema: Some(node.name.clone()),
                                });
                                ui.close();
                            }
                            if ui.button(tr!("重命名 Schema")).clicked() {
                                actions.push(SidebarAction::DdlInput(DdlInputDialog {
                                    title: tr!("重命名 Schema").into(),
                                    placeholder: tr!("新名称").into(),
                                    value: node.name.clone(),
                                    action: DdlAction::RenameSchema {
                                        connection_id: node.connection_id.clone(),
                                        database: node.database.clone().unwrap_or_default(),
                                        old_name: node.name.clone(),
                                    },
                                    confirm_on_enter: false,
                                    charset: String::new(),
                                    collation: String::new(),
                                    second_placeholder: String::new(),
                                    second_value: String::new(),
                                }));
                                ui.close();
                            }
                            ui.separator();
                            if ui.button(tr!("删除 Schema")).clicked() {
                                actions.push(SidebarAction::DdlDelete(DdlPendingDelete {
                                    title: tr!("删除 Schema").into(),
                                    name: node.name.clone(),
                                    action: DdlAction::DropSchema {
                                        connection_id: node.connection_id.clone(),
                                        database: node.database.clone().unwrap_or_default(),
                                        name: node.name.clone(),
                                    },
                                    confirm_on_enter: false,
                                    is_truncate: false,
                                    batch_count: 1,
                                    names: Vec::new(),
                                }));
                                ui.close();
                            }
                            ui.separator();
                        }
                        let (label, shortcut) = match node.node_type {
                            ExplorerNodeType::Schema => (tr!("在 Schema 中新建查询"), format!("{}+Shift+D", MOD_KEY)),
                            _ => (tr!("在库中新建查询"), format!("{}+Shift+D", MOD_KEY)),
                        };
                        if menu_button_with_shortcut(ui, label, &shortcut) {
                            let db = node.database.clone();
                            let schema = node.schema.clone();
                            self.create_query_tab(
                                Some(node.connection_id.clone()),
                                db.or_else(|| Some(node.name.clone())),
                                schema.map(|s| format!("-- Schema: {s}\n")),
                            );
                            self.record_recent_tab();
                            ui.close();
                        }
                    }
                    ExplorerNodeType::Table | ExplorerNodeType::View => {
                        let kind = self.database_kind_for_connection(&node.connection_id);
                        // 查看定义（不加载数据）
                        let def_label = if matches!(node.node_type, ExplorerNodeType::View) {
                            tr!("查看视图定义")
                        } else if kind == DatabaseKind::MongoDb {
                            tr!("查看集合定义")
                        } else {
                            tr!("查看表定义")
                        };
                        if ui.button(def_label).clicked() {
                            actions.push(SidebarAction::OpenTableSummary {
                                connection_id: node.connection_id.clone(),
                                database: node.database.clone().unwrap_or_default(),
                                schema: node.schema.clone(),
                                db_label: node.database.clone().unwrap_or_default(),
                                ddl_target: Some(node.clone()),
                            });
                            ui.close();
                        }
                        // 快捷方式：Shift+单击表名直接看 DDL（表信息页切到 DDL 视图）
                        if menu_button_with_shortcut(ui, tr!("查看 DDL"), "Shift+Click") {
                            actions.push(SidebarAction::OpenTableDdl { node: node.clone() });
                            ui.close();
                        }
                        if ui.button(tr!("在新标签页中打开")).clicked() {
                            actions.push(SidebarAction::OpenTable { node: node.clone(), load_data: true, force_new_tab: true });
                            ui.close();
                        }
                        ui.separator();
                        let (label, shortcut) = match node.node_type {
                            ExplorerNodeType::View => (tr!("在视图上新建查询"), format!("{}+Shift+D", MOD_KEY)),
                            _ if kind == DatabaseKind::MongoDb => (tr!("在集合上新建查询"), format!("{}+Shift+D", MOD_KEY)),
                            _ => (tr!("在表上新建查询"), format!("{}+Shift+D", MOD_KEY)),
                        };
                        if menu_button_with_shortcut(ui, label, &shortcut) {
                            let db = node.database.clone();
                            let sql = if kind == DatabaseKind::MongoDb {
                                format!("db.{}.find({{}}).limit(100);\n", node.name)
                            } else {
                                let from_clause = match kind {
                                    DatabaseKind::Postgres => {
                                        match &node.schema {
                                            Some(s) => format!("{s}.{}", node.name),
                                            None => node.name.clone(),
                                        }
                                    }
                                    _ => node.name.clone(),
                                };
                                format!("SELECT *\nFROM {from_clause}\nLIMIT 100;\n")
                            };
                            self.create_query_tab(
                                Some(node.connection_id.clone()),
                                db,
                                Some(sql),
                            );
                            self.record_recent_tab();
                            ui.close();
                        }
                        let is_view = matches!(node.node_type, ExplorerNodeType::View);
                        let rename_label = if is_view {
                            tr!("重命名视图")
                        } else if kind == DatabaseKind::MongoDb {
                            tr!("重命名集合")
                        } else {
                            tr!("重命名表")
                        };
                        if ui.button(rename_label).clicked() {
                            actions.push(SidebarAction::StartTreeRename(node.clone()));
                            ui.close();
                        }
                        ui.separator();
                        let node_kind = self.database_kind_for_connection(&node.connection_id);
                        let dump_label = if node_kind == DatabaseKind::MongoDb {
                            tr!("转储数据 ▸")
                        } else {
                            tr!("转储 ▸")
                        };
                        // 转储子菜单
                        ctx_menu_button(ui, dump_label, |ui| {
                            if ui.button(tr!("仅结构")).clicked() {
                                let conn_id = node.connection_id.clone();
                                let kind = self.database_kind_for_connection(&conn_id);
                                self.trigger_sql_dump(
                                    conn_id,
                                    node.database.clone(),
                                    node.schema.clone(),
                                    Some(node.name.clone()),
                                    matches!(node.node_type, ExplorerNodeType::View),
                                    kind,
                                    false,
                                );
                                ui.close();
                            }
                            if ui.button(tr!("结构和数据")).clicked() {
                                let conn_id = node.connection_id.clone();
                                let kind = self.database_kind_for_connection(&conn_id);
                                self.trigger_sql_dump(
                                    conn_id,
                                    node.database.clone(),
                                    node.schema.clone(),
                                    Some(node.name.clone()),
                                    matches!(node.node_type, ExplorerNodeType::View),
                                    kind,
                                    true,
                                );
                                ui.close();
                            }
                        });
                        let copy_label = if kind == DatabaseKind::MongoDb {
                            tr!("复制集合 ▸")
                        } else if is_view {
                            tr!("复制视图 ▸")
                        } else {
                            tr!("复制表 ▸")
                        };
                        ctx_menu_button(ui, copy_label, |ui| {
                            if ui.button(tr!("仅结构")).clicked() {
                                self.execute_copy_table(node, false);
                                ui.close();
                            }
                            if ui.button(tr!("结构和数据")).clicked() {
                                self.execute_copy_table(node, true);
                                ui.close();
                            }
                        });
                        let is_view = matches!(node.node_type, ExplorerNodeType::View);
                        ui.separator();
                        // 清空表/集合（视图不支持清空）
                        if !is_view {
                            let truncate_label = if kind == DatabaseKind::MongoDb {
                                tr!("清空集合")
                            } else {
                                tr!("清空表")
                            };
                            if ui.button(truncate_label).clicked() {
                                let kind = self.database_kind_for_connection(&node.connection_id);
                                actions.push(SidebarAction::DdlDelete(DdlPendingDelete {
                                    title: truncate_label.into(),
                                    name: node.name.clone(),
                                    action: DdlAction::TruncateTable {
                                        connection_id: node.connection_id.clone(),
                                        database: node.database.clone().unwrap_or_default(),
                                        schema: node.schema.clone(),
                                        name: node.name.clone(),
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
                        let del_label = if is_view {
                            tr!("删除视图")
                        } else if kind == DatabaseKind::MongoDb {
                            tr!("删除集合")
                        } else {
                            tr!("删除表")
                        };
                        if ui.button(del_label).clicked() {
                            let kind = self.database_kind_for_connection(&node.connection_id);
                            actions.push(SidebarAction::DdlDelete(DdlPendingDelete {
                                title: del_label.into(),
                                name: node.name.clone(),
                                action: DdlAction::DropTable {
                                    connection_id: node.connection_id.clone(),
                                    database: node.database.clone().unwrap_or_default(),
                                    schema: node.schema.clone(),
                                    name: node.name.clone(),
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
                    ExplorerNodeType::Procedure | ExplorerNodeType::Function => {
                        let is_proc = matches!(node.node_type, ExplorerNodeType::Procedure);
                        let def_label = if is_proc { tr!("查看存储过程定义") } else { tr!("查看函数定义") };
                        if ui.button(def_label).clicked() {
                            actions.push(SidebarAction::OpenTableSummary {
                                connection_id: node.connection_id.clone(),
                                database: node.database.clone().unwrap_or_default(),
                                schema: node.schema.clone(),
                                db_label: node.database.clone().unwrap_or_default(),
                                ddl_target: Some(node.clone()),
                            });
                            ui.close();
                        }
                        if ui.button(tr!("在新标签页中打开")).clicked() {
                            actions.push(SidebarAction::OpenRoutine { node: node.clone(), force_new_tab: true });
                            ui.close();
                        }
                        ui.separator();
                        let (label, shortcut) = if is_proc {
                            (tr!("在存储过程上新建查询"), format!("{}+Shift+D", MOD_KEY))
                        } else {
                            (tr!("在函数上新建查询"), format!("{}+Shift+D", MOD_KEY))
                        };
                        if menu_button_with_shortcut(ui, label, &shortcut) {
                            let db = node.database.clone();
                            let schema_prefix = match &node.schema {
                                Some(s) => format!("{s}."),
                                None => String::new(),
                            };
                            let sql = if is_proc {
                                format!("CALL {}{}();\n", schema_prefix, node.name)
                            } else {
                                format!("SELECT {}{}();\n", schema_prefix, node.name)
                            };
                            self.create_query_tab(Some(node.connection_id.clone()), db, Some(sql));
                            self.record_recent_tab();
                            ui.close();
                        }
                        ui.separator();
                        let del_label = if is_proc { tr!("删除存储过程") } else { tr!("删除函数") };
                        if ui.button(del_label).clicked() {
                            let kind = self.database_kind_for_connection(&node.connection_id);
                            actions.push(SidebarAction::DdlDelete(DdlPendingDelete {
                                title: del_label.into(),
                                name: node.name.clone(),
                                action: DdlAction::DropRoutine {
                                    connection_id: node.connection_id.clone(),
                                    database: node.database.clone().unwrap_or_default(),
                                    schema: node.schema.clone(),
                                    name: node.name.clone(),
                                    is_procedure: is_proc,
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
                    _ => {}
                }
                ui.separator();
                if menu_button_with_shortcut(ui, tr!("刷新"), &format!("{}+R", MOD_KEY)) {
                    actions.push(SidebarAction::RefreshNode(
                        node.connection_id.clone(),
                        node.clone(),
                    ));
                    ui.close();
                }
                if ui.button(tr!("复制名称")).clicked() {
                    let text = Self::sidebar_node_copy_text(node);
                    self.copy_sidebar_text(ui.ctx(), &text);
                    ui.close();
                }
            });
            if response.clicked() || response.secondary_clicked() {
                self.sidebar_has_focus = true;
                self.selected_connection = Some(node.connection_id.clone());
                self.selected_tree_item = Some(node.id.clone());
            }
            // Shift+单击表/视图名 → 直接看 DDL
            if response.clicked()
                && matches!(node.node_type, ExplorerNodeType::Table | ExplorerNodeType::View)
                && ui.input(|i| i.modifiers.shift)
            {
                actions.push(SidebarAction::OpenTableDdl { node: node.clone() });
            }
            // 按住 Shift 悬停表/视图时给出可点击提示
            if matches!(node.node_type, ExplorerNodeType::Table | ExplorerNodeType::View)
                && response.hovered()
                && ui.input(|i| i.modifiers.shift)
            {
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            if response.double_clicked()
                && !is_node_loading
                && !ui.input(|i| i.modifiers.shift)
            {
                if matches!(node.node_type, ExplorerNodeType::Table | ExplorerNodeType::View) {
                    actions.push(SidebarAction::OpenTable { node: node.clone(), load_data: true, force_new_tab: false });
                } else if matches!(node.node_type, ExplorerNodeType::Procedure | ExplorerNodeType::Function) {
                    actions.push(SidebarAction::OpenRoutine { node: node.clone(), force_new_tab: false });
                } else if node.expandable {
                    // 折叠（节点已展开）时只折叠，不打开表汇总
                    if !self.expanded_nodes.contains(&node.id) {
                        // Database/Schema 双击展开时同时打开表汇总
                        match node.node_type {
                            ExplorerNodeType::Database => {
                                actions.push(SidebarAction::OpenTableSummary {
                                    connection_id: node.connection_id.clone(),
                                    database: node.name.clone(),
                                    schema: None,
                                    db_label: node.name.clone(),
                                    ddl_target: None,
                                });
                            }
                            ExplorerNodeType::Schema => {
                                actions.push(SidebarAction::OpenTableSummary {
                                    connection_id: node.connection_id.clone(),
                                    database: node.database.clone().unwrap_or_default(),
                                    schema: Some(node.name.clone()),
                                    db_label: node.name.clone(),
                                    ddl_target: None,
                                });
                            }
                            _ => {}
                        }
                    }
                    actions.push(SidebarAction::ToggleNode(
                        node.connection_id.clone(),
                        node.clone(),
                    ));
                }
            }
            // 拖拽节点名称到 SQL 编辑器
            if response.drag_started() {
                if matches!(
                    node.node_type,
                    ExplorerNodeType::Database
                        | ExplorerNodeType::Schema
                        | ExplorerNodeType::Table
                        | ExplorerNodeType::View
                ) {
                    self.node_drag_source = Some(node.clone());
                }
            }
            } // end of else (non-renaming mode)
        });

        // ⊕ 定位：滚动到目标节点行
        if self.sidebar_locate_node.as_deref() == Some(&node.id) {
            if let Some(rect) = node_row_rect {
                ui.scroll_to_rect(rect, Some(egui::Align::Min));
            }
            self.sidebar_locate_node = None;
        }

        let explicitly_expanded = self.expanded_nodes.contains(&node.id);
        // 展开的节点显示子节点。
        // 用 remove + 还原代替 clone：大库有上千张表时，每帧克隆整份子节点列表
        // 会造成明显的分配开销和卡顿。
        if explicitly_expanded {
            if let Some(children) = self.children_by_node.remove(&node.id) {
                for child in &children {
                    self.render_node(ui, child, depth + 1, actions, false);
                }
                self.children_by_node.insert(node.id.clone(), children);
            }
        }
    }

pub(super) fn render_tabs(&mut self, ui: &mut egui::Ui) {
        // 当只有1个Dashboard标签时，不显示标签栏
        if self.tabs.len() == 1 && matches!(self.tabs[0], WorkspaceTab::Dashboard) {
            let palette = MacUiPalette::from(&self.theme);
            egui::Frame::new()
                .fill(palette.workspace_bg)
                .stroke(Stroke::NONE)
                .inner_margin(egui::Margin::same(0))
                .show(ui, |ui| {
                    self.render_dashboard_tab(ui);
                });
            return;
        }

        let palette = MacUiPalette::from(&self.theme);
        let mut pending_active_tab = None;
        let mut pending_close_tab = None;
        let mut pending_move_to_end = None;
        let mut pending_move_to_start = None;
        let mut pending_close_left = None;
        // Dashboard 固定占用第一个标签位，其余标签的“移动到最左侧”只能排到它之后
        let leftmost_slot = if matches!(self.tabs.first(), Some(WorkspaceTab::Dashboard)) {
            1
        } else {
            0
        };
        let mut drag_source = self.tab_drag_source;
        let mut drag_target = self.tab_drag_target;
        let mut drag_target_rect = None; // 保存拖拽目标的响应区域
        // macOS 折叠侧边栏时，标签栏让出左上角交通灯区域（约 70px 宽），
        // 否则折叠窄条（28px）外的标签会被交通灯遮住
        let traffic_light_pad: f32 = if cfg!(target_os = "macos") && self.sidebar_collapsed {
            70.0 - 28.0
        } else {
            0.0
        };
        // 计算标签栏的高度（padding + 标签高度 + padding + 滚动条高度）
        let tabs_height = 6.0 + 26.0 + 6.0 + 12.0; // 增加滚动条高度 inner_margin top + max tab height + inner_margin bottom + scrollbar
        let tabs_min_y = ui.cursor().top() - 2.0; // 增加上边距
        let tabs_max_y = tabs_min_y + tabs_height + 4.0; // 增加下边距
        // 获取标签栏的X范围
        let tabs_min_x = ui.cursor().left();
        let tabs_max_x = tabs_min_x + ui.available_width();
        let pointer_pos = ui.input(|i| i.pointer.hover_pos()).unwrap_or_default();
        let is_tabs_hovered = pointer_pos.y >= tabs_min_y
            && pointer_pos.y <= tabs_max_y
            && pointer_pos.x >= tabs_min_x
            && pointer_pos.x <= tabs_max_x;

        // 检测鼠标是否按住左键
        let is_pointer_down = ui.input(|i| i.pointer.primary_down());

        // 如果鼠标在标签栏区域内按住左键，标记为正在滚动
        if is_tabs_hovered && is_pointer_down {
            self.is_scrolling_tabs = true;
        }
        // 如果鼠标松开，重置滚动状态
        if !is_pointer_down {
            self.is_scrolling_tabs = false;
        }

        // 滚动条显示条件：鼠标在标签栏区域内，或者正在拖动滚动条
        let _show_scroll_bar = is_tabs_hovered || self.is_scrolling_tabs;

        // 新建标签页时自动滚动到最右边
        if self.scroll_tabs_to_end {
            self.tab_scroll_offset = 100000.0; // 足够大的值确保滚动到最右边
            self.scroll_tabs_to_end = false;
        }

        let frame_height = 6.0 + 26.0 + 6.0; // 上下边距 + 标签高度

        egui::Frame::new()
            .fill(palette.toolbar_bg)
            .stroke(Stroke::NONE)
            .inner_margin(egui::Margin { left: traffic_light_pad as i8, right: 0, top: 0, bottom: 0 })
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    // 向左滚动按钮
                    let can_scroll_left = self.tab_scroll_offset > 0.0;
                    let left_btn = ui.add_enabled_ui(can_scroll_left, |ui| {
                        ui.add_sized(
                            [20.0, frame_height],
                            egui::Button::new("◀")
                                .corner_radius(0.0)
                                .fill(palette.tab_idle_bg)
                                .stroke(Stroke::NONE)
                        )
                    }).inner;
                    // 点击或按住时滚动
                    if left_btn.clicked() || left_btn.is_pointer_button_down_on() {
                        self.tab_scroll_offset = (self.tab_scroll_offset - 200.0).max(0.0);
                    }

                    // 标签栏区域
                    let remaining_width = ui.available_width() - 20.0;
                    let mut scroll_offset_x = 0.0;
                    let mut max_scroll_x = 0.0;
                    ui.allocate_ui(egui::vec2(remaining_width, frame_height), |ui| {
                        egui::Frame::new()
                            .fill(palette.toolbar_bg)
                            .inner_margin(egui::Margin { left: 2, right: 8, top: 6, bottom: 6 })
                            .show(ui, |ui| {
                                let scroll_output = egui::ScrollArea::horizontal()
                                    .id_salt("workspace-tabs-scroll")
                                    .auto_shrink([false, true])
                                    .scroll_bar_visibility(egui::containers::scroll_area::ScrollBarVisibility::AlwaysHidden)
                                    .horizontal_scroll_offset(self.tab_scroll_offset)
                                    .show(ui, |ui| {
                                        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                                            let mut last_tab_rect: Option<egui::Rect> = None;
                                            for (index, tab) in self.tabs.iter().enumerate() {
                                                let (title, icon) = match tab {
                                                    WorkspaceTab::Query(tab) => (tab.title.as_str(), tab_icon_symbol(tab)),
                                                    WorkspaceTab::Table(tab) => (tab.title.as_str(), tab_icon_symbol(tab)),
                                                    WorkspaceTab::CreateTable(state) => {
                                                        let title = if state.database_kind == DatabaseKind::MongoDb {
                                                            tr!("新建集合")
                                                        } else {
                                                            tr!("新建表")
                                                        };
                                                        (title, "△")
                                                    },
                                                    WorkspaceTab::Dashboard => ("Dashboard", "◉"),
                                                    WorkspaceTab::TableSummary(tab) => (tab.title.as_str(), "☰"),
                                                    WorkspaceTab::SchemaSummary(tab) => (tab.title.as_str(), "☷"),
                                                    WorkspaceTab::Routine(tab) => {
                                                        let icon = if tab.routine.is_procedure { "λ" } else { "ƒ" };
                                                        (tab.title.as_str(), icon)
                                                    },
                                                    WorkspaceTab::SlowQuery(_) => (tr!("MySQL 慢查询分析"), "⏱"),
                                                };
                                                let interaction = tab_button(
                                                    ui, index, icon, title, self.active_tab == index,
                                                );
                                                if let WorkspaceTab::Query(query) = tab {
                                                    if let Some(path) = &query.file_path {
                                                        interaction.tab_response.clone().on_hover_text(
                                                            path.display().to_string(),
                                                        );
                                                    }
                                                }
                                                let tab_rect = interaction.tab_response.rect;
                                                if interaction.tab_response.dragged() {
                                                    drag_source = Some(index);
                                                }
                                                if interaction.tab_response.drag_started() {
                                                    pending_active_tab = Some(index);
                                                }
                                                if drag_source.is_some() && drag_source != Some(index) {
                                                    if let Some(pointer_pos) = ui.input(|i| i.pointer.hover_pos()) {
                                                        if tab_rect.contains(pointer_pos) {
                                                            drag_target = Some(index);
                                                            drag_target_rect = Some(tab_rect);
                                                        }
                                                    }
                                                }
                                                interaction.tab_response.context_menu(|ui| {
                                                    ctx_menu_style(ui);
                                                    if menu_button_with_shortcut(ui, tr!("关闭"), &format!("{}+W", MOD_KEY)) {
                                                        pending_close_tab = Some(index);
                                                        ui.close();
                                                    }
                                                    if ui.button(tr!("关闭其他")).clicked() {
                                                        pending_close_tab = Some(usize::MAX - 1);
                                                        pending_active_tab = Some(index);
                                                        ui.close();
                                                    }
                                                    if index > leftmost_slot && ui.button(tr!("关闭左侧标签")).clicked() {
                                                        pending_close_left = Some(index);
                                                        ui.close();
                                                    }
                                                    if ui.button(tr!("关闭右侧标签")).clicked() {
                                                        pending_close_tab = Some(index);
                                                        pending_active_tab = Some(index);
                                                        ui.close();
                                                    }
                                                    ui.separator();
                                                    if ui.button(tr!("关闭全部")).clicked() {
                                                        pending_close_tab = Some(usize::MAX);
                                                        pending_active_tab = Some(usize::MAX);
                                                        ui.close();
                                                    }
                                                    ui.separator();
                                                    if index > leftmost_slot && ui.button(tr!("移动到最左侧")).clicked() {
                                                        pending_move_to_start = Some(index);
                                                        ui.close();
                                                    }
                                                    if !matches!(tab, WorkspaceTab::Dashboard)
                                                        && ui.button(tr!("移动到最右侧")).clicked()
                                                    {
                                                        pending_move_to_end = Some(index);
                                                        ui.close();
                                                    }
                                                });
                                                if interaction.close_clicked {
                                                    pending_close_tab = Some(index);
                                                } else if interaction.tab_clicked {
                                                    pending_active_tab = Some(index);
                                                }
                                                // 记录最后一个标签的 rect，用于检测拖拽到最右边
                                                last_tab_rect = Some(tab_rect);
                                            }
                                            // 检测拖拽到最后一个标签右边
                                            if drag_source.is_some() {
                                                if let (Some(pointer_pos), Some(last_rect)) = (
                                                    ui.input(|i| i.pointer.hover_pos()),
                                                    last_tab_rect,
                                                ) {
                                                    if pointer_pos.x > last_rect.right() {
                                                        drag_target = Some(self.tabs.len());
                                                        // 使用最后一个标签右侧区域作为目标 rect
                                                        drag_target_rect = Some(egui::Rect::from_min_max(
                                                            egui::pos2(last_rect.right(), last_rect.top()),
                                                            egui::pos2(last_rect.right() + 30.0, last_rect.bottom()),
                                                        ));
                                                    }
                                                }
                                            }
                                            ui.add_space(8.0);
                                        });
                                    });
                                // 同步滚动位置（鼠标滚轮或按钮）
                                self.tab_scroll_offset = scroll_output.state.offset.x;
                                scroll_offset_x = scroll_output.state.offset.x;
                                max_scroll_x = (scroll_output.content_size.x - scroll_output.inner_rect.width()).max(0.0);
                            });
                    });

                    // 向右滚动按钮
                    let can_scroll_right = scroll_offset_x < max_scroll_x - 1.0;
                    let right_btn = ui.add_enabled_ui(can_scroll_right, |ui| {
                        ui.add_sized(
                            [20.0, frame_height],
                            egui::Button::new("▶")
                                .corner_radius(0.0)
                                .fill(palette.tab_idle_bg)
                                .stroke(Stroke::NONE)
                        )
                    }).inner;
                    // 点击或按住时滚动
                    if right_btn.clicked() || right_btn.is_pointer_button_down_on() {
                        self.tab_scroll_offset += 200.0;
                    }
                });
            });
        // Apply drag reorder on drop
        let drag_finished = ui.input(|input| {
            input.pointer.button_released(egui::PointerButton::Primary)
        });
        if drag_finished {
            if let (Some(src), Some(tgt)) = (drag_source, drag_target) {
                if src != tgt {
                    let tab = self.tabs.remove(src);
                    // 当 src < tgt 时，移除 src 后 tgt 位置会前移一位
                    let insert_at = if tgt > src { tgt - 1 } else { tgt };
                    self.tabs.insert(insert_at, tab);
                    // Update active_tab to follow the moved tab
                    if self.active_tab == src {
                        self.active_tab = insert_at;
                    } else if src < self.active_tab && insert_at >= self.active_tab {
                        self.active_tab -= 1;
                    } else if src > self.active_tab && insert_at <= self.active_tab {
                        self.active_tab += 1;
                    }
                    // Dashboard 不允许被拖到其他位置
                    self.pin_dashboard_first();
                }
            }
            drag_source = None;
            drag_target = None;
        }
        // 拖拽时显示幽灵标题
        if drag_source.is_some() {
            let pointer_pos = ui.input(|i| i.pointer.hover_pos()).unwrap_or_default();

            // 获取被拖拽标签的标题和图标
            let src = drag_source.unwrap();
            let (title, icon) = match &self.tabs[src] {
                WorkspaceTab::Query(tab) => (tab.title.clone(), tab_icon_symbol(tab)),
                WorkspaceTab::Table(tab) => (tab.title.clone(), tab_icon_symbol(tab)),
                WorkspaceTab::CreateTable(state) => {
                    let title = if state.database_kind == DatabaseKind::MongoDb {
                        tr!("新建集合")
                    } else {
                        tr!("新建表")
                    };
                    (title.to_string(), "△")
                },
                WorkspaceTab::Dashboard => ("Dashboard".to_string(), "◉"),
                WorkspaceTab::TableSummary(tab) => (tab.title.clone(), "☰"),
                WorkspaceTab::SchemaSummary(tab) => (tab.title.clone(), "☷"),
                WorkspaceTab::Routine(tab) => {
                    let icon = if tab.routine.is_procedure { "λ" } else { "ƒ" };
                    (tab.title.clone(), icon)
                },
                WorkspaceTab::SlowQuery(_) => (tr!("MySQL 慢查询分析").to_string(), "⏱"),
            };

            // 使用egui::Area绘制幽灵标题
            egui::Area::new("tab-drag-ghost".into())
                .order(egui::Order::Foreground)
                .fixed_pos(pointer_pos + egui::vec2(-20.0, -15.0))
                .interactable(false)
                .show(ui.ctx(), |ui| {
                    egui::Frame::new()
                        .fill(palette.selection_bg.gamma_multiply(0.3))
                        .stroke(Stroke::new(1.0, palette.selection_stroke))
                        .corner_radius(self.theme.colors.radius_lg)
                        .inner_margin(egui::Margin::symmetric(8, 4))
                        .show(ui, |ui| {
                            let display = truncate_ui_label_by_width(&title, 20);
                            ui.horizontal(|ui| {
                                ui.label(icon);
                                ui.label(display);
                            });
                        });
                });

            // 绘制目标位置指示器（竖线）
            if let Some(target_rect) = drag_target_rect {
                let indicator_x = target_rect.left();
                let indicator_rect = egui::Rect::from_min_max(
                    egui::pos2(indicator_x - 1.0, target_rect.top() + 2.0),
                    egui::pos2(indicator_x + 1.0, target_rect.bottom() - 2.0),
                );
                ui.painter().rect_filled(
                    indicator_rect,
                    1.0,
                    palette.selection_stroke,
                );
            }
        }
        self.tab_drag_source = drag_source;
        self.tab_drag_target = drag_target;
        // 批量关闭（全部/其他/右侧/左侧）不走 close_workspace_tab，会直接清空或截断
        // tabs；必须先把文件标签的编辑内容落盘，否则关闭前 <800ms 的编辑直接丢失。
        let mut flush_indices: Vec<usize> = Vec::new();
        match (pending_close_tab, pending_active_tab) {
            (Some(value), _) if value == usize::MAX => {
                flush_indices.extend(0..self.tabs.len());
            }
            (Some(value), Some(keep_index)) if value == usize::MAX - 1 => {
                flush_indices.extend((0..self.tabs.len()).filter(|index| *index != keep_index));
            }
            (Some(right_index), Some(keep_index)) if right_index == keep_index => {
                flush_indices.extend((keep_index + 1)..self.tabs.len());
            }
            _ => {}
        }
        if let Some(index) = pending_close_left {
            let start = leftmost_slot;
            if index > start {
                flush_indices.extend(start..index);
            }
        }
        for index in flush_indices {
            if !self.flush_file_tab_at(index) {
                self.status_level = StatusLevel::Error;
                self.status_message = tr!("文件尚未成功保存，已取消关闭").into();
                return;
            }
        }
        match (pending_close_tab, pending_active_tab) {
            (Some(usize::MAX), Some(usize::MAX)) => {
                // 关闭全部 → 回到 Dashboard
                for tab in self.tabs.iter_mut() {
                    if let WorkspaceTab::Query(q) = tab {
                        q.request_cancel();
                    }
                }
                let ids: Vec<String> = self.tabs.iter().filter_map(|t| t.tab_id().map(|s| s.to_owned())).collect();
                for id in &ids {
                    self.cleanup_pending_for_tab(id);
                    self.services.evict_session(id);
                }
                self.pending_query_executions.clear();
                self.tabs.clear();
                self.tabs.push(WorkspaceTab::Dashboard);
                self.scroll_tabs_to_end = true;
                self.active_tab = 0;
            }
            (Some(val), Some(keep_index)) if val == usize::MAX - 1 => {
                // 关闭其他: keep only the clicked tab
                for (i, tab) in self.tabs.iter_mut().enumerate() {
                    if i == keep_index { continue; }
                    if let WorkspaceTab::Query(q) = tab {
                        q.request_cancel();
                    }
                }
                let ids: Vec<String> = self.tabs.iter().enumerate()
                    .filter(|(i, _)| *i != keep_index)
                    .filter_map(|(_, t)| t.tab_id().map(|s| s.to_owned()))
                    .collect();
                for id in &ids {
                    self.cleanup_pending_for_tab(id);
                    self.services.evict_session(id);
                }
                // 用 remove 保留原标签页实例：clone 会重建 Vec，drop 原实例时
                // 会 abort 正在跑的 AI 任务，克隆体却仍停留在「生成中」。
                let kept = self.tabs.remove(keep_index);
                self.tabs.clear();
                self.tabs.push(kept);
                self.active_tab = 0;
            }
            (Some(right_index), Some(keep_index)) if right_index == keep_index => {
                // 关闭右侧标签: keep 0..=keep_index, remove all after
                for tab in self.tabs.iter_mut().skip(keep_index + 1) {
                    if let WorkspaceTab::Query(q) = tab {
                        q.request_cancel();
                    }
                }
                let ids: Vec<String> = self.tabs.iter().skip(keep_index + 1)
                    .filter_map(|t| t.tab_id().map(|s| s.to_owned()))
                    .collect();
                for id in &ids {
                    self.cleanup_pending_for_tab(id);
                    self.services.evict_session(id);
                }
                // 同样不要 clone：保留 0..=keep_index 的原实例
                self.tabs.truncate(keep_index + 1);
                if self.active_tab >= self.tabs.len() {
                    self.active_tab = self.tabs.len().saturating_sub(1);
                }
            }
            (Some(pending_close_tab), _) if pending_close_tab != usize::MAX => {
                self.close_workspace_tab(pending_close_tab);
            }
            (_, Some(index)) if index != usize::MAX => {
                self.navigate_to_tab(index);
            }
            _ => {}
        }
        // 关闭左侧标签：保留 index 及其右侧的标签；Dashboard 固定占第一个位置，不参与关闭
        if let Some(index) = pending_close_left {
            let start = leftmost_slot;
            if index > start {
                for tab in self.tabs.iter_mut().take(index).skip(start) {
                    if let WorkspaceTab::Query(q) = tab {
                        q.request_cancel();
                    }
                }
                let ids: Vec<String> = self.tabs.iter().take(index).skip(start)
                    .filter_map(|t| t.tab_id().map(|s| s.to_owned()))
                    .collect();
                for id in &ids {
                    self.cleanup_pending_for_tab(id);
                    self.services.evict_session(id);
                }
                let removed = index - start;
                self.tabs.drain(start..index);
                self.active_tab = if self.active_tab < index {
                    start
                } else {
                    self.active_tab - removed
                };
            }
        }
        // 移动到最左侧：把标签挪到最左（Dashboard 固定占第一个位置，其余标签排在其后）
        if let Some(index) = pending_move_to_start {
            if index > leftmost_slot {
                let tab = self.tabs.remove(index);
                self.tabs.insert(leftmost_slot, tab);
                if self.active_tab == index {
                    self.active_tab = leftmost_slot;
                } else if (leftmost_slot..index).contains(&self.active_tab) {
                    self.active_tab += 1;
                }
                self.tab_scroll_offset = 0.0;
            }
        }
        // 移动到最右侧：把标签挪到末尾并滚动到可见位置
        if let Some(index) = pending_move_to_end {
            if index + 1 < self.tabs.len() {
                let tab = self.tabs.remove(index);
                self.tabs.push(tab);
                if self.active_tab == index {
                    self.active_tab = self.tabs.len() - 1;
                } else if index < self.active_tab {
                    self.active_tab -= 1;
                }
                // Dashboard 不允许被挪到末尾
                self.pin_dashboard_first();
                self.scroll_tabs_to_end = true;
            }
        }
        ui.add_space(8.0);
        // 在渲染前确保当前查询页的元数据缓存已加载
        if let Some(WorkspaceTab::Query(tab)) = self.tabs.get(self.active_tab) {
            if let Some(ref cid) = tab.connection_id {
                let cid = cid.clone();
                self.ensure_metadata_cache(&cid);
            }
        }
        egui::Frame::new()
            .fill(palette.workspace_bg)
            .stroke(Stroke::NONE)
            .inner_margin(egui::Margin::same(0))
            .show(ui, |ui| {
                if let Some(tab) = self.tabs.get_mut(self.active_tab) {
                    let pending_query_batch_save = self.pending_query_batch_save;
                    let action = match tab {
                        WorkspaceTab::Query(tab) => Self::render_query_tab(
                            ui,
                            tab,
                            &self.connections,
                            &self.database_cache,
                            &self.services,
                            &self.schema_cache,
                            &mut self.autocomplete_usage,
                            &self.loading_autocomplete_columns,
                            pending_query_batch_save,
                            &self.theme.colors,
                            &self.theme.fonts,
                            &self.ai_model_store,
                            &self.runtime,
                        ),
                        WorkspaceTab::Table(tab) => Self::render_table_tab(ui, tab, self.pending_batch_save, &self.theme.colors, &self.theme.fonts),
                        WorkspaceTab::CreateTable(tab) => Self::render_create_table_tab(ui, tab, &self.theme.colors, &self.theme.fonts),
                        WorkspaceTab::Dashboard => {
                            self.render_dashboard_tab(ui);
                            TabUiAction::None
                        }
                        WorkspaceTab::TableSummary(tab) => {
                            Self::render_table_summary_tab(ui, tab, &self.theme.fonts)
                        }
                        WorkspaceTab::SchemaSummary(tab) => {
                            Self::render_schema_summary_tab(ui, tab, &self.theme.colors, &self.theme.fonts)
                        }
                        WorkspaceTab::Routine(tab) => {
                            let mut routine_action = TabUiAction::None;
                            if tab.loading {
                                ui.vertical_centered(|ui| { ui.label(tr!("正在加载定义...")); });
                            } else if let Some(definition) = &tab.definition {
                                if let Some(create_sql) = &definition.create_sql {
                                    if let Some(sql) = render_definition_sql_view(ui, &tab.title, create_sql, &self.theme.colors, &self.theme.fonts, tab.database_kind) {
                                        routine_action = TabUiAction::OpenSqlInNewQuery {
                                            connection_id: tab.routine.connection_id.clone(),
                                            database: tab.routine.database.clone(),
                                            sql,
                                        };
                                    }
                                } else {
                                    ui.label(tr!("当前对象没有可展示的 DDL"));
                                }
                            } else if let Some(error) = &tab.error {
                                ui.label(format!("{}: {}", tr!("加载失败"), error));
                            }
                            routine_action
                        }
                        WorkspaceTab::SlowQuery(state) => {
                            render_slow_query_tab(ui, state, &self.theme)
                        }
                    };
                    self.handle_tab_action(ui.ctx(), action);

                    // 检查 TableSummary 标签是否需要重新加载
                    if let Some(WorkspaceTab::TableSummary(tab)) = self.tabs.get_mut(self.active_tab) {
                        if tab.needs_reload {
                            let db_kind = tab.database_kind;
                            tab.needs_reload = false;
                            tab.loading = true;
                            tab.table_summaries.clear();
                            tab.pending_stats.clear();
                            tab.stats_loading = false;
                            tab.stats_sender = None;
                            tab.stats_receiver = None;
                            let connection_id = tab.connection_id.clone();
                            let database = tab.database.clone();
                            let schema = tab.schema.clone();
                            let tab_id = tab.id.clone();
                            let services = self.services.clone();
                            let handle = self.runtime.handle().clone();
                            let (sender, receiver) = mpsc::channel();
                            self.pending_table_summary.push((tab_id.clone(), receiver));
                            handle.spawn(async move {
                                let result = services.load_tables_summary(&connection_id, &database, schema.as_deref()).await;
                                let _ = sender.send(TableSummaryLoadResult {
                                    tab_id,
                                    result: result.map_err(|e| e.to_string()),
                                });
                            });
                            self.status_message = if db_kind == DatabaseKind::MongoDb { tr!("正在刷新集合信息...").into() } else { tr!("正在刷新表信息...").into() };
                        }
                    }

                    // 检查 SchemaSummary 标签是否需要重新加载
                    if let Some(WorkspaceTab::SchemaSummary(tab)) = self.tabs.get_mut(self.active_tab) {
                        if tab.needs_reload {
                            tab.needs_reload = false;
                            tab.loading = true;
                            tab.schemas.clear();
                            let connection_id = tab.connection_id.clone();
                            let database = tab.database.clone();
                            let tab_id = tab.id.clone();
                            let services = self.services.clone();
                            let handle = self.runtime.handle().clone();
                            let (sender, receiver) = mpsc::channel();
                            self.pending_schema_summary.push((tab_id.clone(), receiver));
                            handle.spawn(async move {
                                let result = services.load_schemas_summary(&connection_id, &database).await;
                                let _ = sender.send(SchemaSummaryLoadResult {
                                    tab_id,
                                    result: result.map_err(|e| e.to_string()),
                                });
                            });
                            self.status_message = tr!("正在刷新模式列表...").into();
                        }
                    }

                    // 处理双击打开表/视图/存储过程/函数
                    let pending_open = if let Some(WorkspaceTab::TableSummary(tab)) = self.tabs.get(self.active_tab) {
                        let items = Self::summary_display_items(tab);
                        tab.pending_open_table.and_then(|ri| items.get(ri).map(|s| {
                            let node = ExplorerNode {
                                id: format!("{}::{}", tab.connection_id, s.name),
                                connection_id: tab.connection_id.clone(),
                                name: s.name.clone(),
                                node_type: if s.table_type == "PROCEDURE" {
                                    ExplorerNodeType::Procedure
                                } else if s.table_type == "FUNCTION" {
                                    ExplorerNodeType::Function
                                } else if s.table_type == "VIEW" || s.table_type == "MATERIALIZED VIEW" {
                                    ExplorerNodeType::View
                                } else {
                                    ExplorerNodeType::Table
                                },
                                parent_id: Some(String::new()),
                                database: Some(tab.database.clone()),
                                schema: tab.schema.clone(),
                                expandable: false,
                                loaded: true,
                            };
                            node
                        }))
                    } else {
                        None
                    };
                    if let Some(WorkspaceTab::TableSummary(tab)) = self.tabs.get_mut(self.active_tab) {
                        tab.pending_open_table = None;
                    }
                    if let Some(node) = pending_open {
                        if matches!(node.node_type, ExplorerNodeType::Procedure | ExplorerNodeType::Function) {
                            self.open_routine_tab(&node, false);
                        } else {
                            self.open_table_tab(&node, true, false);
                        }
                    }

                    // 处理右键菜单动作
                    let actions: Vec<SummaryContextAction> = if let Some(WorkspaceTab::TableSummary(tab)) = self.tabs.get_mut(self.active_tab) {
                        std::mem::take(&mut tab.pending_actions)
                    } else {
                        Vec::new()
                    };
                    for action in actions {
                        match action {
                            SummaryContextAction::OpenTable { node, load_data, force_new_tab } => {
                                if matches!(node.node_type, ExplorerNodeType::Procedure | ExplorerNodeType::Function) {
                                    self.open_routine_tab(&node, force_new_tab);
                                } else {
                                    self.open_table_tab(&node, load_data, force_new_tab);
                                }
                            }
                            SummaryContextAction::NewQuery { connection_id, database, sql } => {
                                self.create_query_tab(Some(connection_id), database, Some(sql));
                                self.record_recent_tab();
                            }
                            SummaryContextAction::TriggerSqlDump { connection_id, database, schema, table, is_view, kind, include_data } => {
                                self.trigger_sql_dump(connection_id, database, schema, Some(table), is_view, kind, include_data);
                            }
                            SummaryContextAction::CopyTable { node, include_data } => {
                                self.execute_copy_table(&node, include_data);
                                if let Some(WorkspaceTab::TableSummary(tab)) = self.tabs.get_mut(self.active_tab) {
                                    tab.needs_reload = true;
                                }
                            }
                            SummaryContextAction::DdlDelete(pending) => {
                                self.ddl_pending_delete = Some(pending);
                            }
                            SummaryContextAction::RenameTable { connection_id, database, schema, old_name, new_name, is_view, kind } => {
                                let services = self.services.clone();
                                let handle = self.runtime.handle().clone();
                                let cid = connection_id.clone();
                                let db = database.clone();
                                let sc = schema.clone();
                                let old = old_name.clone();
                                let new_n = new_name.clone();
                                let (sender, receiver) = mpsc::channel();
                                handle.spawn(async move {
                                    let result = services.rename_table(&cid, &db, sc.as_deref(), &old, &new_n).await;
                                    let _ = sender.send(result.map_err(|e| e.to_string()));
                                });
                                self.ddl_pending_action = Some((
                                    new_name.clone(),
                                    DdlAction::RenameTable { connection_id, database, schema, old_name, is_view, kind },
                                    receiver,
                                ));
                            }
                            SummaryContextAction::NewTable { connection_id, database, schema } => {
                                let kind = self.database_kind_for_connection(&connection_id);
                                let state = CreateTableState {
                                    id: uuid::Uuid::new_v4().to_string(),
                                    connection_id,
                                    database,
                                    schema,
                                    database_kind: kind,
                                    table_name: String::new(),
                                    engine: "InnoDB".into(),
                                    charset: "utf8mb4".into(),
                                    table_comment: String::new(),
                                    columns: vec![
                                        EditableColumn {
                                            name: "id".into(),
                                            original_name: String::new(),
                                            data_type: if kind == DatabaseKind::Postgres {
                                                "SERIAL".into()
                                            } else {
                                                "INT".into()
                                            },
                                            nullable: false,
                                            primary_key: true,
                                            auto_increment: true,
                                            on_update_current_timestamp: false,
                                            default_value: String::new(),
                                            comment: tr!("主键").into(),
                                            is_new: true,
                                            is_dropped: false,
                                            needs_focus: false,
                                        },
                                    ],
                                    pending_indexes: Vec::new(),
                                    add_index_dialog_open: false,
                                    add_index_needs_focus: false,
                                    new_index_name: String::new(),
                                    new_index_columns: Vec::new(),
                                    new_index_unique: false,
                                    new_index_kind: default_index_kind(kind),
                                    new_index_method: default_index_method(kind),
                                    active_view: CreateTableView::Columns,
                                    error: None,
                                    needs_focus: true,
                                    loading: false,
                                    selected_column_index: None,
                                    index_col_widths: Vec::new(),
                                    index_resize_drag: None,
                                };
                                self.tabs.push(WorkspaceTab::CreateTable(state));
                                self.active_tab = self.tabs.len().saturating_sub(1);
                                self.scroll_tabs_to_end = true;
                                self.record_recent_tab();
                            }
                            SummaryContextAction::Reload => {
                                if let Some(WorkspaceTab::TableSummary(tab)) = self.tabs.get_mut(self.active_tab) {
                                    tab.needs_reload = true;
                                }
                            }
                            SummaryContextAction::ShowDdl { node } => {
                                let is_routine = matches!(node.node_type, ExplorerNodeType::Procedure | ExplorerNodeType::Function);
                                if let Some(WorkspaceTab::TableSummary(tab)) = self.tabs.get_mut(self.active_tab) {
                                    tab.ddl_panel_visible = true;
                                    tab.ddl_loading = true;
                                    tab.ddl_text = None;
                                    tab.ddl_error = None;
                                    tab.ddl_target = Some(if is_routine {
                                        DdlTarget::Routine(node.clone())
                                    } else {
                                        DdlTarget::Table(node.clone())
                                    });
                                    let tab_id = tab.id.clone();
                                    let connection_id = node.connection_id.clone();
                                    let database = node.database.clone();
                                    let schema = node.schema.clone();
                                    let name = node.name.clone();
                                    let services = self.services.clone();
                                    let (sender, receiver) = mpsc::channel();
                                    self.pending_ddl_load.insert(tab_id.clone(), receiver);
                                    let is_proc = matches!(node.node_type, ExplorerNodeType::Procedure);
                                    self.runtime.handle().spawn(async move {
                                        let result = if is_routine {
                                            let routine = core_domain::RoutineRef {
                                                connection_id,
                                                database,
                                                schema,
                                                name,
                                                is_procedure: is_proc,
                                            };
                                            services.load_routine_definition(&routine).await.map(|d| d.create_sql.unwrap_or_default())
                                        } else {
                                            let table = TableRef {
                                                connection_id,
                                                database,
                                                schema,
                                                table: name,
                                                is_view: matches!(node.node_type, ExplorerNodeType::View),
                                            };
                                            services.load_table_definition(&table).await.map(|d| d.create_sql.unwrap_or_default())
                                        };
                                        let _ = sender.send(DdlLoadResult {
                                            tab_id,
                                            result: result.map_err(|e| e.to_string()),
                                        });
                                    });
                                }
                            }
                            SummaryContextAction::LoadRoutines => {
                                if let Some(WorkspaceTab::TableSummary(tab)) = self.tabs.get_mut(self.active_tab) {
                                    tab.loading = true;
                                    let connection_id = tab.connection_id.clone();
                                    let database = tab.database.clone();
                                    let schema = tab.schema.clone();
                                    let tab_id = tab.id.clone();
                                    let services = self.services.clone();
                                    let handle = self.runtime.handle().clone();
                                    let (sender, receiver) = mpsc::channel();
                                    self.pending_routine_summary.push((tab_id.clone(), receiver));
                                    handle.spawn(async move {
                                        let result = services.load_routines_summary(&connection_id, &database, schema.as_deref()).await;
                                        let _ = sender.send(TableSummaryLoadResult {
                                            tab_id,
                                            result: result.map_err(|e| e.to_string()),
                                        });
                                    });
                                }
                            }
                            SummaryContextAction::LoadCollectionStats { connection_id, database, collections } => {
                                let services = self.services.clone();
                                let handle = self.runtime.handle().clone();
                                let cid = connection_id.clone();
                                let db = database.clone();
                                // 复用同一个 channel，首次调用时创建
                                let tx = if let Some(WorkspaceTab::TableSummary(tab)) = self.tabs.get_mut(self.active_tab) {
                                    if let Some(ref tx) = tab.stats_sender {
                                        tx.clone()
                                    } else {
                                        let (tx, rx) = mpsc::channel();
                                        tab.stats_sender = Some(tx.clone());
                                        tab.stats_receiver = Some(Arc::new(std::sync::Mutex::new(rx)));
                                        tx
                                    }
                                } else {
                                    continue;
                                };
                                // 并发加载所有集合统计信息（限制 10 并发）
                                let semaphore = Arc::new(tokio::sync::Semaphore::new(10));
                                for coll in collections {
                                    let services = services.clone();
                                    let cid = cid.clone();
                                    let db = db.clone();
                                    let tx = tx.clone();
                                    let sem = semaphore.clone();
                                    handle.spawn(async move {
                                        let _permit = sem.acquire().await.unwrap();
                                        let result = services.load_collection_stats(&cid, &db, &coll).await;
                                        match result {
                                            Ok(stats) => {
                                                let _ = tx.send((coll, Ok(stats)));
                                            }
                                            Err(e) => {
                                                tracing::warn!(collection = %coll, error = %e, "加载集合统计信息失败");
                                                let _ = tx.send((coll, Err(e.to_string())));
                                            }
                                        }
                                    });
                                }
                            }
                        }
                    }

                    // 处理 SchemaSummary 标签的右键菜单动作
                    let schema_actions: Vec<SchemaContextAction> = if let Some(WorkspaceTab::SchemaSummary(tab)) = self.tabs.get_mut(self.active_tab) {
                        std::mem::take(&mut tab.pending_actions)
                    } else {
                        Vec::new()
                    };
                    for action in schema_actions {
                        match action {
                            SchemaContextAction::OpenTableSummary { connection_id, database, schema, db_label } => {
                                // 内联 OpenTableSummary 逻辑（避免循环依赖）
                                let database_kind = self.database_kind_for_connection(&connection_id);
                                if let Some(idx) = self.tabs.iter().position(|t| {
                                    matches!(t, WorkspaceTab::TableSummary(ts) if
                                        ts.connection_id == connection_id
                                        && ts.database == database
                                        && ts.schema == Some(schema.clone())
                                    )
                                }) {
                                    let tab = self.tabs.remove(idx);
                                    self.tabs.push(tab);
                                    self.active_tab = self.tabs.len().saturating_sub(1);
                                    self.scroll_tabs_to_end = true;
                                } else {
                                    let tab_id = format!("table-summary-{}", uuid::Uuid::new_v4());
                                    let conn_name = self.connections.iter().find(|c| c.id == connection_id).map(|c| c.name.as_str()).unwrap_or(&connection_id);
                                    let label = tr!("{}@{} 表信息", db_label, conn_name);
                                    let state = TableSummaryTabState {
                                        id: tab_id.clone(),
                                        title: label,
                                        connection_id: connection_id.clone(),
                                        database: database.clone(),
                                        schema: Some(schema.clone()),
                                        database_kind,
                                        loading: true,
                                        table_summaries: Vec::new(),
                                        selected_indices: HashSet::new(),
                                        sort_column: None,
                                        sort_ascending: true,
                                        search_filter: String::new(),
                                        filter: SummaryFilter::Tables,
                                        routines_loaded: false,
                                        routine_summaries: Vec::new(),
                                        needs_reload: false,
                                        pending_open_table: None,
                                        pending_select_table: None,
                                        pending_scroll_row: None,
                                        pending_actions: Vec::new(),
                                        col_widths: Vec::new(),
                                        resize_drag: None,
                                        renaming_row: None,
                                        rename_edit: String::new(),
                                        rename_focus_requested: false,
                                        pending_stats: HashSet::new(),
                                        stats_loading: false,
                                        stats_sender: None,
                                        stats_receiver: None,
                                        cached_sorted_indices: Vec::new(),
                                        cached_filter: String::new(),
                                        cached_sort_col: None,
                                        cached_sort_asc: true,
                                        cached_data_len: 0,
                                        cached_summary_filter: SummaryFilter::Tables,
                                        ddl_panel_visible: self.ddl_panel_default_expanded,
                                        ddl_panel_width: 320.0,
                                        ddl_loading: false,
                                        ddl_target: None,
                                        ddl_text: None,
                                        ddl_error: None,
                                    };
                                    self.tabs.push(WorkspaceTab::TableSummary(state));
                                    self.active_tab = self.tabs.len().saturating_sub(1);
                                    self.scroll_tabs_to_end = true;
                                    self.record_recent_tab();
                                    let services = self.services.clone();
                                    let handle = self.runtime.handle().clone();
                                    let (sender, receiver) = mpsc::channel();
                                    self.pending_table_summary.push((tab_id.clone(), receiver));
                                    handle.spawn(async move {
                                        let result = services.load_tables_summary(&connection_id, &database, Some(schema.as_str())).await;
                                        let _ = sender.send(TableSummaryLoadResult {
                                            tab_id,
                                            result: result.map_err(|e| e.to_string()),
                                        });
                                    });
                                }
                            }
                        }
                    }
                }
            });
    }

pub(super) fn render_dashboard_tab(&self, ui: &mut egui::Ui) {
        let _visuals = ui.visuals();
        let palette = MacUiPalette::from(&self.theme);
        let bg = palette.workspace_bg;
        let text_color = palette.text;
        let sub_color = palette.weak_text;

        let title = RichText::new(tr!("欢迎使用 FreeDB"))
            .font(FontId::proportional(36.0))
            .color(text_color);
        let subtitle = RichText::new(tr!("从左侧选择一个数据库连接开始，或新建一个连接"))
            .font(FontId::proportional(14.0))
            .color(sub_color);

        // Paint background over entire available area first
        let available_size = ui.available_size_before_wrap();
        let rect = ui.max_rect();
        ui.painter().rect_filled(rect, 0.0, bg);

        let shortcuts = [
            (format!("{} + D", MOD_KEY), tr!("新建查询")),
            (format!("{} + R", MOD_KEY), tr!("执行查询")),
            (format!("{} + Enter", MOD_KEY), tr!("执行光标所在语句")),
            (format!("{} + S", MOD_KEY), tr!("保存查询")),
            (format!("{} + W", MOD_KEY), tr!("关闭标签页")),
            (format!("{} + [", MOD_KEY), tr!("标签页后退")),
            (format!("{} + ]", MOD_KEY), tr!("标签页前进")),
            (format!("{} + /", MOD_KEY), tr!("切换注释")),
            (format!("{} + J", MOD_KEY), tr!("自动补全")),
            (format!("{} + E", MOD_KEY), tr!("最近打开的标签页")),
            (format!("{} + P", MOD_KEY), tr!("历史筛选/排序")),
        ];

        let title_height = 48.0;
        let sub_height = 20.0;
        let gap = 12.0;
        let shortcuts_height = shortcuts.len() as f32 * 22.0 + 30.0;
        let total_height = title_height + gap + sub_height + gap + shortcuts_height;
        let top_margin = ((available_size.y - total_height) / 2.0).max(0.0);

        ui.add_space(top_margin);
        ui.vertical_centered(|ui| {
            ui.label(title);
            ui.add_space(gap);
            ui.label(subtitle);
            ui.add_space(gap * 2.0);

            for (key, desc) in &shortcuts {
                ui.horizontal(|ui| {
                    ui.add_space(ui.available_width() / 2.0 - 80.0);
                    ui.label(
                        RichText::new(key.clone())
                            .family(FontFamily::Monospace)
                            .size(self.theme.fonts.base)
                            .color(text_color),
                    );
                    ui.add_space(8.0);
                    ui.label(RichText::new(desc.clone()).size(self.theme.fonts.base).color(sub_color));
                });
            }
        });
    }

pub(super) fn render_status_bar(&mut self, ui: &mut egui::Ui) {
        let palette = MacUiPalette::from(&self.theme);
        ui.horizontal_wrapped(|ui| {
            // 优先显示选中连接的 last_error
            let error_text = self.selected_connection.as_ref().and_then(|conn_id| {
                self.services.connection_status(conn_id).last_error
            });
            if let Some(error) = error_text {
                ui.label(RichText::new(error).color(palette.danger));
            } else {
                let color = match self.status_level {
                    StatusLevel::Pending => palette.selection_text,
                    StatusLevel::Success => palette.success,
                    StatusLevel::Error => palette.danger,
                    StatusLevel::Normal => palette.weak_text,
                };
                ui.label(RichText::new(&self.status_message).color(color));
            }
            if let Some(connection_id) = &self.selected_connection {
                let conn_name = self.connection_name(connection_id);
                ui.separator();
                ui.label(RichText::new(tr!("当前连接: {}", conn_name)).color(palette.weak_text));
            }
        });
    }
}
