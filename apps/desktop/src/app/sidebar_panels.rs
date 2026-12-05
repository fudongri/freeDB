//! 侧边栏面板：已保存查询树与其中的连接/库/查询行渲染。
//!
//! 从 app/mod.rs 拆出的纯渲染与树结构辅助函数。

use super::*;
use super::style::*;
use i18n::tr;

/// 已保存查询折叠面板
pub(super) fn render_saved_queries_panel(
    ui: &mut egui::Ui,
    tab: &mut QueryTabState,
    chrome: MacUiPalette,
    action: &mut TabUiAction,
    live_conn_name: &dyn Fn(&str) -> Option<String>,
) {
    let ep = editor_palette_from_ui(ui);
    let available_height = ui.available_height();
    egui::Frame::new()
        .fill(ep.editor_bg)
        .corner_radius(chrome.radius_xl)
        .inner_margin(egui::Margin { left: 8, right: 3, top: 8, bottom: 8 })
        .show(ui, |ui| {
            ui.set_min_height(available_height - 16.0); // 减去margin
            // 标题栏
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(tr!("已保存查询"))
                        .size(chrome.fonts.lg)
                        .color(chrome.weak_text),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    // 折叠按钮（复用侧边栏 layout.svg 图标），最右侧
                    let (rect, resp) = ui.allocate_exact_size(egui::vec2(24.0, 22.0), egui::Sense::click());
                    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
                    if resp.hovered() {
                        ui.painter().rect_filled(rect, chrome.radius_md, ui.visuals().widgets.hovered.weak_bg_fill);
                    }
                    egui::Image::new(egui::include_image!("../../assets/svg/layout.svg"))
                        .fit_to_exact_size(egui::vec2(16.0, 16.0))
                        .tint(chrome.weak_text)
                        .paint_at(ui, egui::Rect::from_center_size(rect.center() + egui::vec2(0.0, 1.0), egui::vec2(16.0, 16.0)));
                    if resp.clicked() {
                        tab.saved_queries_panel_visible = false;
                    }
                    // 收起全部（collapse-all.svg）
                    let (c_rect, c_resp) = ui.allocate_exact_size(egui::vec2(24.0, 22.0), egui::Sense::click());
                    let c_resp = c_resp
                        .on_hover_text(tr!("收起全部"))
                        .on_hover_cursor(egui::CursorIcon::PointingHand);
                    if c_resp.hovered() {
                        ui.painter().rect_filled(c_rect, chrome.radius_md, ui.visuals().widgets.hovered.weak_bg_fill);
                    }
                    egui::Image::new(egui::include_image!("../../assets/svg/collapse-all.svg"))
                        .fit_to_exact_size(egui::vec2(16.0, 16.0))
                        .tint(chrome.weak_text)
                        .paint_at(ui, egui::Rect::from_center_size(c_rect.center() + egui::vec2(0.0, 1.0), egui::vec2(16.0, 16.0)));
                    let some_expanded = tab.saved_query_tree_collapsed.len() < total_tree_keys(tab);
                    if c_resp.clicked() && some_expanded {
                        let mut keys = HashSet::new();
                        let tree = build_tree(&tab.all_saved_queries, live_conn_name, &tab.saved_query_tree_order);
                        all_tree_keys(&tree, &mut keys);
                        tab.saved_query_tree_collapsed = keys.clone();
                        *action = TabUiAction::SaveSavedQueryTreeState(keys.into_iter().collect());
                    }
                    // 展开全部（expand-all.svg），在折叠按钮左侧
                    let (e_rect, e_resp) = ui.allocate_exact_size(egui::vec2(24.0, 22.0), egui::Sense::click());
                    let e_resp = e_resp
                        .on_hover_text(tr!("展开全部"))
                        .on_hover_cursor(egui::CursorIcon::PointingHand);
                    if e_resp.hovered() {
                        ui.painter().rect_filled(e_rect, chrome.radius_md, ui.visuals().widgets.hovered.weak_bg_fill);
                    }
                    egui::Image::new(egui::include_image!("../../assets/svg/expand-all.svg"))
                        .fit_to_exact_size(egui::vec2(16.0, 16.0))
                        .tint(chrome.weak_text)
                        .paint_at(ui, egui::Rect::from_center_size(e_rect.center() + egui::vec2(0.0, 1.0), egui::vec2(16.0, 16.0)));
                    if e_resp.clicked() {
                        tab.saved_query_tree_collapsed.clear();
                        *action = TabUiAction::SaveSavedQueryTreeState(Vec::new());
                    }
                    // 定位当前打开/选中的保存查询（locate.svg），在展开全部左侧
                    let (l_rect, l_resp) = ui.allocate_exact_size(egui::vec2(24.0, 22.0), egui::Sense::click());
                    let l_resp = l_resp
                        .on_hover_text(tr!("定位当前查询"))
                        .on_hover_cursor(egui::CursorIcon::PointingHand);
                    if l_resp.hovered() {
                        ui.painter().rect_filled(l_rect, chrome.radius_md, ui.visuals().widgets.hovered.weak_bg_fill);
                    }
                    egui::Image::new(egui::include_image!("../../assets/svg/locate.svg"))
                        .fit_to_exact_size(egui::vec2(16.0, 16.0))
                        .tint(chrome.weak_text)
                        .paint_at(ui, egui::Rect::from_center_size(l_rect.center() + egui::vec2(0.0, 1.0), egui::vec2(16.0, 16.0)));
                    if l_resp.clicked() {
                        let target_entry = tab.selected_saved_query_id.as_deref().and_then(|id| {
                            tab.all_saved_queries.iter().find(|e| e.id == *id)
                        });
                        if let Some(entry) = target_entry {
                            let conn_key = conn_node_key(&entry.connection_id);
                            tab.saved_query_tree_collapsed.remove(&conn_key);
                            if let Some(db) = &entry.database {
                                tab.saved_query_tree_collapsed.remove(&db_node_key(&entry.connection_id, db));
                            }
                            // 展开祖先路径只写内存（不落盘展开状态），滚动完成后清空定位标记
                            tab.saved_query_locate_target = Some(format!("query:{}", entry.id));
                        }
                    }
                });
            });
            ui.add_space(6.0);

            let tree = build_tree(&tab.all_saved_queries, live_conn_name, &tab.saved_query_tree_order);
            egui::ScrollArea::both()
                .id_salt(format!("saved-queries-tree-{}", tab.id))
                .auto_shrink([false, false]) // 宽度固定为面板宽，内容超宽时出现水平滚动条
                .show(ui, |ui| {
                    if tree.is_empty() {
                        ui.vertical_centered(|ui| {
                            ui.add_space(24.0);
                            ui.small(
                                RichText::new(tr!("没有匹配的保存查询"))
                                    .color(chrome.weak_text),
                            );
                        });
                    } else {
                        for conn_node in &tree {
                            render_conn_node(ui, tab, chrome, action, conn_node);
                        }
                    }
                    // 拖拽释放处理：源信息从 saved_query_drag_source 取，目标从 saved_query_drag_target 取
                    let released = ui.input(|i| i.pointer.any_released());
                    if released {
                        let source = tab.saved_query_drag_source.take();
                        let target = tab.saved_query_drag_target.take();
                        if let Some(source) = source {
                            let from_entry = match &source {
                                SavedQueryDragSource::Query(id, _) => tab.all_saved_queries.iter().find(|e| &e.id == id).cloned(),
                                _ => None,
                            };
                            match (source, target) {
                                // ── 连接节点排序（一级）──
                                (SavedQueryDragSource::Conn(from_conn), Some(DropTarget::ConnBefore { before_conn_id, insert_after })) => {
                                    // 当前连接节点的所有兄弟 key 按当前树顺序
                                    let mut conn_keys: Vec<String> = build_tree(&tab.all_saved_queries, live_conn_name, &tab.saved_query_tree_order)
                                        .iter()
                                        .filter_map(|n| match n {
                                            QueryTreeNode::Connection { key, .. } => Some(key.clone()),
                                            _ => None,
                                        })
                                        .collect();
                                    if let Some(pos) = conn_keys.iter().position(|k| *k == conn_node_key(&from_conn)) {
                                        conn_keys.remove(pos);
                                    }
                                    let insert_at = match before_conn_id {
                                        Some(bcid) => {
                                            let idx = conn_keys.iter().position(|k| *k == conn_node_key(&bcid)).unwrap_or(conn_keys.len());
                                            (idx + usize::from(insert_after)).min(conn_keys.len())
                                        }
                                        None => conn_keys.len(),
                                    };
                                    conn_keys.insert(insert_at, conn_node_key(&from_conn));
                                    let updates: Vec<(String, i32)> = conn_keys.iter().enumerate()
                                        .map(|(i, k)| (k.clone(), i as i32))
                                        .collect();
                                    tab.saved_query_tree_order = order_map(&updates);
                                    *action = TabUiAction::SaveTreeOrder(updates);
                                }
                                // ── 库/无库查询节点排序（二级，同一连接内）──
                                (SavedQueryDragSource::Db(from_cid, from_db), Some(DropTarget::SiblingBefore { connection_id, before_key, insert_after })) => {
                                    if let Some(mut keys) = sibling_keys(&tab.all_saved_queries, &connection_id, &tab.saved_query_tree_order) {
                                        let from_key = format!("db:{from_cid}/{from_db}");
                                        if let Some(pos) = keys.iter().position(|k| *k == from_key) {
                                            keys.remove(pos);
                                        }
                                        let insert_at = match before_key {
                                            Some(bk) => {
                                                let idx = keys.iter().position(|k| *k == bk).unwrap_or(keys.len());
                                                (idx + usize::from(insert_after)).min(keys.len())
                                            }
                                            None => keys.len(),
                                        };
                                        keys.insert(insert_at, from_key);
                                        let updates: Vec<(String, i32)> = keys.iter().enumerate()
                                            .map(|(i, k)| (k.clone(), i as i32))
                                            .collect();
                                        tab.saved_query_tree_order = order_map(&updates);
                                        *action = TabUiAction::SaveTreeOrder(updates);
                                    }
                                }
                                // ── 无库查询拖到二级兄弟之间 → 二级排序 ──
                                (SavedQueryDragSource::Query(from_id, _), Some(DropTarget::SiblingBefore { connection_id, before_key, insert_after }))
                                    if from_entry.as_ref().map(|e| e.connection_id == connection_id && e.database.is_none()).unwrap_or(false) => {
                                    if let Some(mut keys) = sibling_keys(&tab.all_saved_queries, &connection_id, &tab.saved_query_tree_order) {
                                        let from_key = format!("query:{from_id}");
                                        if let Some(pos) = keys.iter().position(|k| *k == from_key) {
                                            keys.remove(pos);
                                        }
                                        let insert_at = match before_key {
                                            Some(bk) => {
                                                let idx = keys.iter().position(|k| *k == bk).unwrap_or(keys.len());
                                                (idx + usize::from(insert_after)).min(keys.len())
                                            }
                                            None => keys.len(),
                                        };
                                        keys.insert(insert_at, from_key);
                                        let updates: Vec<(String, i32)> = keys.iter().enumerate()
                                            .map(|(i, k)| (k.clone(), i as i32))
                                            .collect();
                                        tab.saved_query_tree_order = order_map(&updates);
                                        *action = TabUiAction::SaveTreeOrder(updates);
                                    }
                                }
                                // ── 查询 → 分组/查询（跨分组移动归属 + 组内重排，保持现状）──
                                (SavedQueryDragSource::Query(from_id, _), Some(target)) => {
                                    if let Some(from_entry) = from_entry {
                                        match target {
                                            DropTarget::Connection(cid) => {
                                                *action = TabUiAction::MoveSavedQuery {
                                                    id: from_id,
                                                    target_connection_id: cid,
                                                    target_database: None,
                                                };
                                            }
                                            DropTarget::Database(cid, db) => {
                                                *action = TabUiAction::MoveSavedQuery {
                                                    id: from_id,
                                                    target_connection_id: cid,
                                                    target_database: Some(db),
                                                };
                                            }
                                            DropTarget::QueryBefore { connection_id, database, before_id, insert_after } => {
                                                let same_group = from_entry.connection_id == connection_id
                                                    && from_entry.database == database;
                                                if same_group {
                                                    // 同分组重排：在 before_id 指向的行的 insert_after 侧插入
                                                    let mut group: Vec<&SavedQueryEntry> = tab.all_saved_queries
                                                        .iter()
                                                        .filter(|e| e.connection_id == connection_id && e.database == database)
                                                        .collect();
                                                    group.sort_by_key(|e| e.sort_order);
                                                    if let Some(pos) = group.iter().position(|e| e.id == from_id) {
                                                        group.remove(pos);
                                                    }
                                                    let insert_at = match before_id {
                                                        Some(bid) => {
                                                            let idx = group.iter().position(|e| e.id == bid).unwrap_or(group.len());
                                                            (idx + usize::from(insert_after)).min(group.len())
                                                        }
                                                        None => group.len(),
                                                    };
                                                    group.insert(insert_at, &from_entry);
                                                    let updates: Vec<(String, i32)> = group.iter().enumerate()
                                                        .map(|(i, e)| (e.id.clone(), i as i32))
                                                        .collect();
                                                    *action = TabUiAction::ReorderSavedQueries(updates);
                                                } else {
                                                    // 跨分组：移动归属
                                                    *action = TabUiAction::MoveSavedQuery {
                                                        id: from_id,
                                                        target_connection_id: connection_id,
                                                        target_database: database,
                                                    };
                                                }
                                            }
                                            _ => {}
                                        }
                                    }
                                }
                                _ => {}
                            }
                        }
                        tab.saved_query_drag_target = None;
                    }
                });
        });
}

pub(super) fn render_conn_node(
    ui: &mut egui::Ui,
    tab: &mut QueryTabState,
    chrome: MacUiPalette,
    action: &mut TabUiAction,
    node: &QueryTreeNode,
) {
    let QueryTreeNode::Connection { key, display_name, children } = node else { return };
    let expanded = is_expanded(tab, key);
    let row_height = 22.0;
    let label = display_name.clone();
    let conn_id = key_conn_id(key);
    let avail_right = ui.available_rect_before_wrap().right();
    let inner = ui.horizontal(|ui| {
        ui.add_space(2.0);
        let arrow_rect = egui::Rect::from_center_size(
            ui.cursor().min + egui::vec2(8.0, row_height / 2.0),
            egui::vec2(11.0, 11.0),
        );
        // 推进布局光标，把后续 label 挤到箭头右侧（pure 绘制不占布局位）
        ui.advance_cursor_after_rect(arrow_rect);
        let icon = if expanded {
            egui::include_image!("../../assets/svg/chevron-down.svg")
        } else {
            egui::include_image!("../../assets/svg/chevron-right.svg")
        };
        egui::Image::new(icon)
            .fit_to_exact_size(egui::vec2(11.0, 11.0))
            .tint(chrome.weak_text)
            .paint_at(ui, arrow_rect);
        // 标签（用按钮实现，悬停不显示文本 I-beam 光标）
        ui.add(
            egui::Button::new(
                RichText::new(&label).size(chrome.fonts.md).color(chrome.weak_text),
            )
            .fill(Color32::TRANSPARENT)
            .stroke(Stroke::NONE),
        );
    });
    // 行交互矩形扩展到面板全宽，整行（含右侧空白）可点击展开/收起
    let row_rect = egui::Rect::from_min_max(
        inner.response.rect.min,
        egui::pos2(avail_right, inner.response.rect.max.y),
    );
    // 拖拽源 + 点击：整行可拖动排序（SavedQueryDragSource::Conn），点击切换展开。
    // 注意：该 widget 位于箭头/标签之上，会接管其点击；箭头/标签点击行为本就是 toggle_expanded，故行为一致。
    let row_sense = ui.interact(
        row_rect,
        ui.id().with(("conn-row", key)),
        egui::Sense::click_and_drag(),
    )
    .on_hover_cursor(egui::CursorIcon::PointingHand);
    if row_sense.drag_started() {
        tab.saved_query_drag_source = Some(SavedQueryDragSource::Conn(conn_id.clone()));
    }
    if row_sense.clicked_by(egui::PointerButton::Primary) && !row_sense.double_clicked() {
        toggle_expanded(tab, key, action);
    }
    // 拖拽目标：
    // - 拖拽源是连接节点 → 行间插入排序（上半 → 该行前，下半 → 该行后）
    // - 拖拽源是查询行 → 落入连接节点，归属到该连接（保持原有行为）
    match &tab.saved_query_drag_source {
        Some(SavedQueryDragSource::Conn(from_conn)) => {
            if from_conn != &conn_id {
                let ptr_y = ui.input(|i| i.pointer.hover_pos().map(|p| p.y));
                if let Some(y) = ptr_y {
                    if y >= row_rect.top() && y < row_rect.center().y {
                        ui.painter().hline(
                            row_rect.x_range(),
                            row_rect.top(),
                            Stroke::new(2.0, chrome.selection_stroke),
                        );
                        tab.saved_query_drag_target = Some(DropTarget::ConnBefore { before_conn_id: Some(conn_id.clone()), insert_after: false });
                    } else if y >= row_rect.center().y && y < row_rect.bottom() {
                        ui.painter().hline(
                            row_rect.x_range(),
                            row_rect.bottom(),
                            Stroke::new(2.0, chrome.selection_stroke),
                        );
                        tab.saved_query_drag_target = Some(DropTarget::ConnBefore { before_conn_id: Some(conn_id.clone()), insert_after: true });
                    }
                }
            }
        }
        Some(SavedQueryDragSource::Query(_, _)) => {
            let resp = ui.interact(
                row_rect,
                ui.id().with(("conn-drop", key)),
                egui::Sense::hover(),
            );
            if resp.hovered() {
                ui.painter().rect_stroke(
                    row_rect,
                    chrome.radius_md,
                    Stroke::new(1.0, chrome.selection_stroke),
                    egui::StrokeKind::Inside,
                );
                tab.saved_query_drag_target = Some(DropTarget::Connection(conn_id.clone()));
            }
        }
        _ => {}
    }
    if expanded {
        // 子节点用 Frame 左缩进，保持纯垂直流（避免 horizontal 嵌套导致宽度测量扩张）
        egui::Frame::new()
            .inner_margin(egui::Margin { left: 14, right: 0, top: 0, bottom: 0 })
            .show(ui, |ui| {
                for child in children {
                    match child {
                        QueryTreeNode::Database { .. } => {
                            render_db_node(ui, tab, chrome, action, child);
                        }
                        QueryTreeNode::Query { .. } => {
                            render_query_row(ui, tab, chrome, action, child, 0);
                        }
                        _ => {}
                    }
                }
            });
    }
    ui.add_space(2.0);
}

pub(super) fn render_db_node(
    ui: &mut egui::Ui,
    tab: &mut QueryTabState,
    chrome: MacUiPalette,
    action: &mut TabUiAction,
    node: &QueryTreeNode,
) {
    let QueryTreeNode::Database { key, name, children } = node else { return };
    let expanded = is_expanded(tab, key);
    let row_height = 22.0;
    let label = name.clone();
    let (cid, db) = key_db_parts(key);
    // 库节点行：箭头 + 标签（纯水平流一行）
    let avail_right = ui.available_rect_before_wrap().right();
    let inner = ui.horizontal(|ui| {
        let arrow_rect = egui::Rect::from_center_size(
            ui.cursor().min + egui::vec2(8.0, row_height / 2.0),
            egui::vec2(11.0, 11.0),
        );
        // 推进布局光标，把后续 label 挤到箭头右侧（pure 绘制不占布局位）
        ui.advance_cursor_after_rect(arrow_rect);
        let icon = if expanded {
            egui::include_image!("../../assets/svg/chevron-down.svg")
        } else {
            egui::include_image!("../../assets/svg/chevron-right.svg")
        };
        egui::Image::new(icon)
            .fit_to_exact_size(egui::vec2(11.0, 11.0))
            .tint(chrome.weak_text)
            .paint_at(ui, arrow_rect);
        ui.add(
            egui::Button::new(
                RichText::new(&label).size(chrome.fonts.md).color(chrome.weak_text),
            )
            .fill(Color32::TRANSPARENT)
            .stroke(Stroke::NONE),
        );
    });
    // 行交互矩形扩展到面板全宽，整行（含右侧空白）可点击展开/收起
    let row_rect = egui::Rect::from_min_max(
        inner.response.rect.min,
        egui::pos2(avail_right, inner.response.rect.max.y),
    );
    // 拖拽源 + 点击：整行可拖动排序（SavedQueryDragSource::Db），点击切换展开。
    // 注意：该 widget 位于箭头/标签之上，会接管其点击；箭头/标签点击行为本就是 toggle_expanded，故行为一致。
    let row_sense = ui.interact(
        row_rect,
        ui.id().with(("db-row", key)),
        egui::Sense::click_and_drag(),
    )
    .on_hover_cursor(egui::CursorIcon::PointingHand);
    if row_sense.drag_started() {
        tab.saved_query_drag_source = Some(SavedQueryDragSource::Db(cid.clone(), db.clone()));
    }
    if row_sense.clicked_by(egui::PointerButton::Primary) && !row_sense.double_clicked() {
        toggle_expanded(tab, key, action);
    }
    // 拖拽目标：
    // - 拖拽源是同一连接的库节点 → 行间插入排序（SiblingBefore）
    // - 拖拽源是查询行 → 落入库节点，归属到该库（保持原有行为）
    match &tab.saved_query_drag_source {
        Some(SavedQueryDragSource::Db(from_cid, _)) => {
            if from_cid == &cid {
                let ptr_y = ui.input(|i| i.pointer.hover_pos().map(|p| p.y));
                if let Some(y) = ptr_y {
                    if y >= row_rect.top() && y < row_rect.center().y {
                        ui.painter().hline(
                            row_rect.x_range(),
                            row_rect.top(),
                            Stroke::new(2.0, chrome.selection_stroke),
                        );
                        tab.saved_query_drag_target = Some(DropTarget::SiblingBefore { connection_id: cid.clone(), before_key: Some(key.clone()), insert_after: false });
                    } else if y >= row_rect.center().y && y < row_rect.bottom() {
                        ui.painter().hline(
                            row_rect.x_range(),
                            row_rect.bottom(),
                            Stroke::new(2.0, chrome.selection_stroke),
                        );
                        tab.saved_query_drag_target = Some(DropTarget::SiblingBefore { connection_id: cid.clone(), before_key: Some(key.clone()), insert_after: true });
                    }
                }
            }
        }
        Some(SavedQueryDragSource::Query(_, _)) => {
            let resp = ui.interact(
                row_rect,
                ui.id().with(("db-drop", key)),
                egui::Sense::hover(),
            );
            if resp.hovered() {
                ui.painter().rect_stroke(
                    row_rect,
                    chrome.radius_md,
                    Stroke::new(1.0, chrome.selection_stroke),
                    egui::StrokeKind::Inside,
                );
                tab.saved_query_drag_target = Some(DropTarget::Database(cid.clone(), db.clone()));
            }
        }
        _ => {}
    }
    if expanded {
        // 子查询行用 Frame 左缩进，保持纯垂直流
        egui::Frame::new()
            .inner_margin(egui::Margin { left: 14, right: 0, top: 0, bottom: 0 })
            .show(ui, |ui| {
                for child in children {
                    render_query_row(ui, tab, chrome, action, child, 0);
                }
            });
    }
    ui.add_space(2.0);
}

pub(super) fn render_query_row(
    ui: &mut egui::Ui,
    tab: &mut QueryTabState,
    chrome: MacUiPalette,
    action: &mut TabUiAction,
    node: &QueryTreeNode,
    _depth: usize,
) {
    let QueryTreeNode::Query { entry_id, title, connection_id, database, sql_text } = node else { return };
    let panel_palette = mac_ui_palette_from_ui(ui);
    let full_title = title.as_str();

    let is_selected = tab.selected_saved_query_id.as_deref() == Some(entry_id.as_str());
    // 内容被改变：编辑器中的 SQL/连接/库 与选中保存查询的基准不一致
    let is_modified = is_selected
        && tab.selected_saved_query_sql.as_deref().map(|orig| tab.sql != orig).unwrap_or(false);
    let text_color = if is_selected {
        panel_palette.selection_text
    } else {
        chrome.weak_text
    };
    // 完整标题宽度 + 左右 padding；超宽时超出面板，ScrollArea 产生水平滚动条
    let font = FontId::new(chrome.fonts.md, FontFamily::Monospace);
    let text_width = ui.painter().layout_no_wrap(full_title.to_string(), font.clone(), text_color).size().x;
    let btn_width = (text_width + 16.0).max(ui.available_width());

    // 定位目标：渲染到该行时滚动到可见并清空标记（不分配 widget，避免推进布局光标）
    if tab.saved_query_locate_target.as_deref() == Some(&format!("query:{entry_id}")) {
        let target_rect = egui::Rect::from_min_size(ui.cursor().min, egui::vec2(1.0, 1.0));
        ui.scroll_to_rect(target_rect, Some(egui::Align::Center));
        tab.saved_query_locate_target = None;
    }

    ui.horizontal(|ui| {
        let (rect, item_response) = ui.allocate_exact_size(
            egui::vec2(btn_width, 22.0),
            egui::Sense::click_and_drag(),
        );
        let item_response = item_response.on_hover_cursor(egui::CursorIcon::PointingHand);
        let item_rect_center_y = rect.center().y;
        let item_rect_bottom = rect.bottom();
        if item_response.drag_started() {
            tab.saved_query_drag_source = Some(SavedQueryDragSource::Query(entry_id.clone(), title.clone()));
        }
        // 纯文本查询行（无边框、无删除按钮，操作统一走右键菜单）
        let text_pos = egui::pos2(rect.left() + 8.0, rect.center().y);
        ui.painter().text(
            text_pos,
            egui::Align2::LEFT_CENTER,
            &full_title,
            font,
            text_color,
        );
        // 选中行高亮：被修改时红色整行，否则蓝色整行（不再单独绘制名称前的指示器）
        if is_selected {
            let highlight = if is_modified {
                chrome.danger
            } else {
                panel_palette.selection_stroke
            };
            ui.painter().rect_filled(rect, 2.0, highlight.gamma_multiply(0.12));
            ui.painter().vline(
                rect.left() + 2.0,
                rect.center().y - 7.0..=rect.center().y + 7.0,
                Stroke::new(2.0, highlight),
            );
        }
        // 单击：选中并加载展示内容
        if item_response.clicked() {
            tab.sql = sql_text.clone();
            tab.connection_id = Some(connection_id.clone());
            tab.database = database.clone();
            tab.title = title.clone();
            tab.selected_saved_query_id = Some(entry_id.clone());
            tab.selected_saved_query_sql = Some(sql_text.clone());
            tab.selected_saved_query_connection_id = Some(connection_id.clone());
            tab.selected_saved_query_database = database.clone();
            *action = TabUiAction::LoadSavedQuery(connection_id.clone());
        }
        // 右键菜单：统一入口（重命名 / 删除 / 加载）
        item_response.context_menu(|ui| {
            ctx_menu_style(ui);
            if ui.button(tr!("加载")).clicked() {
                tab.sql = sql_text.clone();
                tab.connection_id = Some(connection_id.clone());
                tab.database = database.clone();
                tab.title = title.clone();
                tab.selected_saved_query_id = Some(entry_id.clone());
                tab.selected_saved_query_sql = Some(sql_text.clone());
                tab.selected_saved_query_connection_id = Some(connection_id.clone());
                tab.selected_saved_query_database = database.clone();
                *action = TabUiAction::LoadSavedQuery(connection_id.clone());
                ui.close();
            }
            if ui.button(tr!("重命名")).clicked() {
                *action = TabUiAction::OpenRenameSavedQueryDialog(make_entry(entry_id, connection_id, database, title, sql_text));
                ui.close();
            }
            if ui.button(tr!("删除")).clicked() {
                *action = TabUiAction::PromptDeleteSavedQuery(make_entry(entry_id, connection_id, database, title, sql_text));
                ui.close();
            }
        });
        // 拖拽目标：查询行间重排（排除拖拽源行自身，避免 self-drop 静默移到末尾）
        if let Some(SavedQueryDragSource::Query(drag_source_id, _)) = &tab.saved_query_drag_source {
            let ptr_y = ui.input(|i| i.pointer.hover_pos().map(|p| p.y));
            if drag_source_id != entry_id {
                // 无库查询作为二级排序节点：源与目标都是同连接下的无库查询行 → SiblingBefore
                let source_is_flat_of_this_conn = tab.all_saved_queries.iter().any(
                    |e| &e.id == drag_source_id && e.connection_id == *connection_id && e.database.is_none(),
                );
                let target_is_flat = database.is_none();
                if source_is_flat_of_this_conn && target_is_flat {
                    if let Some(y) = ptr_y {
                        if y >= item_rect_center_y && y < item_rect_bottom {
                            ui.painter().hline(
                                rect.x_range(),
                                rect.bottom(),
                                Stroke::new(2.0, panel_palette.selection_stroke),
                            );
                            tab.saved_query_drag_target = Some(DropTarget::SiblingBefore {
                                connection_id: connection_id.clone(),
                                before_key: Some(format!("query:{entry_id}")),
                                insert_after: true,
                            });
                        } else if y >= rect.top() && y < item_rect_center_y {
                            ui.painter().hline(
                                rect.x_range(),
                                rect.top(),
                                Stroke::new(2.0, panel_palette.selection_stroke),
                            );
                            tab.saved_query_drag_target = Some(DropTarget::SiblingBefore {
                                connection_id: connection_id.clone(),
                                before_key: Some(format!("query:{entry_id}")),
                                insert_after: false,
                            });
                        }
                    }
                } else if let Some(y) = ptr_y {
                    if y >= item_rect_center_y && y < item_rect_bottom {
                        ui.painter().hline(
                            rect.x_range(),
                            rect.bottom(),
                            Stroke::new(2.0, panel_palette.selection_stroke),
                        );
                        tab.saved_query_drag_target = Some(DropTarget::QueryBefore {
                            connection_id: connection_id.clone(),
                            database: database.clone(),
                            before_id: Some(entry_id.clone()),
                            insert_after: true,
                        });
                    } else if y >= rect.top() && y < item_rect_center_y {
                        ui.painter().hline(
                            rect.x_range(),
                            rect.top(),
                            Stroke::new(2.0, panel_palette.selection_stroke),
                        );
                        tab.saved_query_drag_target = Some(DropTarget::QueryBefore {
                            connection_id: connection_id.clone(),
                            database: database.clone(),
                            before_id: Some(entry_id.clone()),
                            insert_after: false,
                        });
                    }
                }
            } else {
                // 仅当指针确实悬停在源行自身时才清空目标，避免覆盖更早渲染的上方行/节点目标
                if let Some(y) = ptr_y {
                    if y >= rect.top() && y < rect.bottom() {
                        tab.saved_query_drag_target = None;
                    }
                }
            }
        }
    });
    ui.add_space(2.0);
}

/// 从连接节点 key（"conn:<id>"）提取连接 id
pub(super) fn key_conn_id(key: &str) -> String {
    key.strip_prefix("conn:").unwrap_or(key).to_string()
}

/// 拆分库节点 key（"db:<conn>/<db>"）→ (连接 id, 库名)。conn 为定长 36 字符 UUID。
pub(super) fn key_db_parts(key: &str) -> (String, String) {
    let rest = key.strip_prefix("db:").unwrap_or(key);
    match rest.get(36..) {
        Some(db_part) if rest.as_bytes().get(36) == Some(&b'/') && !db_part.is_empty() => {
            (rest[..36].to_string(), db_part.to_string())
        }
        _ => (rest.to_string(), String::new()),
    }
}

/// 从全量 (key, order) 列表构建 order map
pub(super) fn order_map(updates: &[(String, i32)]) -> HashMap<String, i32> {
    updates.iter().cloned().collect()
}

/// 收集指定连接下二级节点的 key 列表（库 + 无库查询），按当前树顺序
pub(super) fn sibling_keys(entries: &[SavedQueryEntry], connection_id: &str, order: &HashMap<String, i32>) -> Option<Vec<String>> {
    let live = |_: &str| -> Option<String> { None };
    let tree = build_tree(entries, &live, order);
    tree.iter().find_map(|n| match n {
        QueryTreeNode::Connection { key, children, .. } if key == &conn_node_key(connection_id) => {
            let mut keys = Vec::new();
            collect_level2_keys(children, &mut keys);
            Some(keys)
        }
        _ => None,
    })
}

/// 收集连接节点下所有二级节点 key（库 → db:<cid>/<db>，无库查询 → query:<id>）
pub(super) fn collect_level2_keys(children: &[QueryTreeNode], acc: &mut Vec<String>) {
    for child in children {
        match child {
            QueryTreeNode::Database { key, .. } => acc.push(key.clone()),
            QueryTreeNode::Query { entry_id, .. } => acc.push(format!("query:{entry_id}")),
            _ => {}
        }
    }
}

pub(super) fn is_expanded(tab: &QueryTabState, key: &str) -> bool {
    // 集合存"收起"的 key：空 = 全展开（默认）
    !tab.saved_query_tree_collapsed.contains(key)
}

pub(super) fn toggle_expanded(tab: &mut QueryTabState, key: &str, action: &mut TabUiAction) {
    if tab.saved_query_tree_collapsed.contains(key) {
        tab.saved_query_tree_collapsed.remove(key);
    } else {
        tab.saved_query_tree_collapsed.insert(key.to_string());
    }
    let keys: Vec<String> = tab.saved_query_tree_collapsed.iter().cloned().collect();
    *action = TabUiAction::SaveSavedQueryTreeState(keys);
}

pub(super) fn make_entry(
    entry_id: &str,
    connection_id: &str,
    database: &Option<String>,
    title: &str,
    sql_text: &str,
) -> SavedQueryEntry {
    SavedQueryEntry {
        id: entry_id.to_string(),
        connection_id: connection_id.to_string(),
        database: database.clone(),
        title: title.to_string(),
        sql_text: sql_text.to_string(),
        saved_at: chrono::Utc::now(),
        sort_order: 0,
        connection_name: None,
    }
}

pub(super) fn all_tree_keys(tree: &[QueryTreeNode], acc: &mut HashSet<String>) {
    for node in tree {
        match node {
            QueryTreeNode::Connection { key, children, .. } => {
                acc.insert(key.clone());
                all_tree_keys(children, acc);
            }
            QueryTreeNode::Database { key, children, .. } => {
                acc.insert(key.clone());
                all_tree_keys(children, acc);
            }
            QueryTreeNode::Query { .. } => {}
        }
    }
}

pub(super) fn total_tree_keys(tab: &QueryTabState) -> usize {
    let tree = build_tree(&tab.all_saved_queries, &|_: &str| None, &tab.saved_query_tree_order);
    let mut acc = HashSet::new();
    all_tree_keys(&tree, &mut acc);
    acc.len()
}
