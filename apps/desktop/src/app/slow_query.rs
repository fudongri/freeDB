//! MySQL 慢查询分析：文件加载结果聚合、指纹表与原始日志表渲染。

use super::*;
use super::grid::*;
use i18n::tr;

/// 测量文本按给定列宽换行后的行高（下限与普通行一致），让长 SQL 完整显示而不被截断
pub(super) fn render_slow_query_tab(
    ui: &mut egui::Ui,
    state: &mut SlowQueryTabState,
    theme: &ui_theme::Theme,
) -> TabUiAction {
    let mut action = TabUiAction::None;
    let palette = mac_ui_palette_from_ui(ui);

    // ── 工具栏 ──
    egui::Frame::new()
        .fill(palette.toolbar_bg)
        .stroke(Stroke::NONE)
        .inner_margin(egui::Margin::symmetric(10, 6))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                // 导入日志文件按钮
                if state.loading_file {
                    ui.spinner();
                    ui.label(RichText::new(tr!("加载中...")).color(palette.weak_text));
                } else if toolbar_button(ui, tr!("导入日志文件"), primary_button_style(&theme.colors, theme.fonts.md)).clicked() {
                    if let Some(path) = rfd::FileDialog::new().pick_file()
                    {
                        action = TabUiAction::LoadFile(path);
                    }
                }

                // 已加载文件路径显示
                if let Some(ref path) = state.loaded_file_path {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(RichText::new(path.as_str()).size(palette.fonts.base).color(palette.weak_text));
                    });
                }
            });
        });

    // 错误消息
    if let Some(ref err) = state.error_message {
        ui.horizontal(|ui| {
            ui.label(RichText::new(err.as_str()).color(palette.danger));
        });
    }

    // ── 底部 Tab 切换 ──
    egui::Frame::new()
        .fill(palette.toolbar_bg)
        .stroke(Stroke::NONE)
        .inner_margin(egui::Margin::symmetric(8, 8))
        .corner_radius(palette.radius_sm)
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                for tab in [SlowQueryBottomTab::Aggregated, SlowQueryBottomTab::RawEntries] {
                    let selected = state.active_bottom_tab == tab;
                    if segment_button(ui, tab.label(), selected).clicked() {
                        state.active_bottom_tab = tab;
                    }
                }
            });
        });

    ui.add_space(4.0);

    // ── 子面板内容 ──
    let available = ui.available_height();
    egui::ScrollArea::vertical().max_height(available).show(ui, |ui| {
        match state.active_bottom_tab {
            SlowQueryBottomTab::Aggregated => {
                render_aggregated_tab(ui, state, &palette);
            }
            SlowQueryBottomTab::RawEntries => {
                render_raw_entries_tab(ui, state, &palette);
            }
        }
    });

    action
}

pub(super) fn render_aggregated_tab(ui: &mut egui::Ui, state: &mut SlowQueryTabState, palette: &MacUiPalette) {
    if state.aggregated_stats.is_empty() {
        ui.centered_and_justified(|ui| {
            ui.label(RichText::new(tr!("点击「导入日志文件」加载 MySQL 慢查询日志")).color(palette.weak_text));
        });
        return;
    }

    let sortable_columns: &[(&str, Option<slowlog_parser::SortBy>)] = &[
        (tr!("#"), None),
        (tr!("执行语句"), None),
        (tr!("语句类型"), None),
        (tr!("sql执行次数"), Some(slowlog_parser::SortBy::Count)),
        (tr!("平均执行时间(s)"), Some(slowlog_parser::SortBy::AvgTime)),
        (tr!("平均等待锁的时间(s)"), Some(slowlog_parser::SortBy::AvgLockTime)),
        (tr!("平均结果行统计数量"), Some(slowlog_parser::SortBy::AvgRowsSent)),
        (tr!("平均扫描的行数量"), Some(slowlog_parser::SortBy::AvgRowsExamined)),
        (tr!("所属数据库"), None),
    ];
    egui::ScrollArea::horizontal()
        .id_salt("agg_hscroll")
        .auto_shrink([false, true])
        .show(ui, |ui| {
            let table = egui_extras::TableBuilder::new(ui)
                .striped(true)
                .resizable(true)
                .cell_layout(egui::Layout::left_to_right(egui::Align::Center))
                .column(egui_extras::Column::auto().at_least(40.0))
                .column(egui_extras::Column::remainder().at_least(240.0))
                .column(egui_extras::Column::auto().at_least(70.0))
                .column(egui_extras::Column::auto().at_least(80.0))
                .column(egui_extras::Column::auto().at_least(90.0))
                .column(egui_extras::Column::auto().at_least(110.0))
                .column(egui_extras::Column::auto().at_least(100.0))
                .column(egui_extras::Column::auto().at_least(100.0))
                .column(egui_extras::Column::auto().at_least(120.0));

            table.header(30.0, |mut header| {
                for &(label, sort_field) in sortable_columns {
                    header.col(|ui| {
                        let sort_state = sort_field.and_then(|f| {
                            if state.sort_by == f {
                                Some(!state.sort_ascending)
                            } else {
                                None
                            }
                        });
                        let (choice, _, _, _) = table_header_cell(
                            ui, palette, label, sort_field.is_some(), sort_state, false, false, None, false, false,
                        );
                        match choice {
                            Some(TableHeaderSortChoice::Ascending) => {
                                state.sort_by = sort_field.unwrap();
                                state.sort_ascending = true;
                                slowlog_parser::sort_stats_with_direction(&mut state.aggregated_stats, state.sort_by, true);
                            }
                            Some(TableHeaderSortChoice::Descending) => {
                                state.sort_by = sort_field.unwrap();
                                state.sort_ascending = false;
                                slowlog_parser::sort_stats_with_direction(&mut state.aggregated_stats, state.sort_by, false);
                            }
                            Some(TableHeaderSortChoice::Clear) => {}
                            None => {}
                        }
                    });
                }
            }).body(|body| {
                let stats = &state.aggregated_stats;
                // 与数据页一致：固定行高 + 虚拟化渲染，滚动条拖动时只布局可视区行
                body.rows(28.0, stats.len(), |mut row| {
                    let idx = row.index();
                    let s = &stats[idx];
                    let selected = state.selected_agg_index == Some(idx);
                    row.set_selected(selected);

                    row.col(|ui| { ui.label(RichText::new((idx + 1).to_string()).color(palette.weak_text)); });
                    // 执行语句：SQL 指纹截断为单行，hover 弹出完整 SQL 预览浮层；
                    // 浮层打开时关闭该行的 elided tooltip，避免与浮层重复
                    let sql_oneline = s.fingerprint.replace('\n', " ");
                    let (sql_cell_rect, sql_cell_resp) = row.col(|ui| {
                        ui.add(
                            egui::Label::new(RichText::new(&sql_oneline).color(palette.text))
                                .selectable(false)
                                .show_tooltip_when_elided(state.preview_agg_index != Some(idx))
                                .truncate(),
                        );
                    });
                    if sql_cell_resp.hovered() {
                        state.preview_agg_index = Some(idx);
                        state.preview_agg_cell_rect = Some(sql_cell_rect);
                    }
                    row.col(|ui| { ui.label(RichText::new(sql_statement_type(&s.fingerprint)).color(palette.text)); });
                    row.col(|ui| { ui.label(RichText::new(s.count.to_string()).color(palette.text)); });
                    row.col(|ui| { ui.label(RichText::new(format!("{:.6}", s.avg_time)).color(palette.text)); });
                    row.col(|ui| { ui.label(RichText::new(format!("{:.6}", s.avg_lock_time)).color(palette.text)); });
                    row.col(|ui| { ui.label(RichText::new(format!("{:.1}", s.avg_rows_sent)).color(palette.text)); });
                    row.col(|ui| { ui.label(RichText::new(format!("{:.1}", s.avg_rows_examined)).color(palette.text)); });
                    row.col(|ui| { ui.label(RichText::new(s.database.as_deref().unwrap_or("-")).color(palette.text)); });

                    if row.response().clicked() {
                        state.selected_agg_index = if selected { None } else { Some(idx) };
                    }
                });
            });
        });

    // 执行语句完整 SQL 预览浮层（样式参考数据页多行编辑弹窗，确认按钮改为复制）。
    // hover 触发：鼠标停留在执行语句单元格或浮层本身上时保持显示，两者都移开后关闭。
    if let (Some(idx), Some(cell_rect)) = (state.preview_agg_index, state.preview_agg_cell_rect) {
        if let Some(s) = state.aggregated_stats.get(idx) {
            let width = 460.0;
            // 浮层锚定在单元格左下方
            let pos = egui::pos2(
                cell_rect.left(),
                cell_rect.bottom(),
            );
            let area_resp = egui::Area::new(egui::Id::new("slowquery_sql_preview"))
                .fixed_pos(pos)
                .order(egui::Order::Foreground)
                .show(ui.ctx(), |ui| {
                    ui.set_min_width(width);
                    egui::Frame::new()
                        .fill(palette.workspace_bg)
                        .stroke(Stroke::new(1.0, palette.border))
                        .inner_margin(egui::Margin { left: 6, right: 0, top: 4, bottom: 4 })
                        .corner_radius(4.0)
                        .show(ui, |ui| {
                            egui::ScrollArea::vertical()
                                .max_height(200.0)
                                .auto_shrink([false, false])
                                .show(ui, |ui| {
                                    ui.label(
                                        RichText::new(&s.example_sql)
                                            .size(palette.fonts.base)
                                            .color(palette.text),
                                    );
                                });
                            ui.horizontal(|ui| {
                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    // 右侧留出间距，避免按钮贴右边框
                                    ui.add_space(8.0);
                                    let copy_style = ButtonStyle {
                                        fill: palette.primary_button_bg,
                                        text: palette.primary_button_text,
                                        stroke: Stroke::NONE,
                                        font_size: palette.fonts.sm,
                                        min_width: 0.0,
                                        min_height: 22.0,
                                        corner_radius: palette.radius_sm,
                                    };
                                    let cancel_style = ButtonStyle {
                                        fill: Color32::TRANSPARENT,
                                        text: palette.weak_text,
                                        stroke: Stroke::NONE,
                                        font_size: palette.fonts.sm,
                                        min_width: 0.0,
                                        min_height: 22.0,
                                        corner_radius: palette.radius_sm,
                                    };
                                    if mini_button(ui, tr!("复制"), copy_style).clicked() {
                                        ui.ctx().copy_text(s.example_sql.clone());
                                        state.preview_agg_index = None;
                                        state.preview_agg_cell_rect = None;
                                    }
                                    if mini_button(ui, tr!("取消"), cancel_style).clicked() {
                                        state.preview_agg_index = None;
                                        state.preview_agg_cell_rect = None;
                                    }
                                });
                            });
                        });
                });
            // hover 保持：鼠标仍停留在单元格或浮层上时保持显示，否则关闭
            let editor_rect = area_resp.response.rect;
            let pointer_pos = ui.ctx().pointer_latest_pos().unwrap_or(egui::Pos2::ZERO);
            let pointer_inside = cell_rect.contains(pointer_pos) || editor_rect.contains(pointer_pos);
            if !pointer_inside {
                state.preview_agg_index = None;
                state.preview_agg_cell_rect = None;
            }
        }
    }

    // 展开详情
    if let Some(idx) = state.selected_agg_index {
        if let Some(s) = state.aggregated_stats.get(idx) {
            ui.add_space(8.0);
            ui.label(RichText::new(tr!("示例 SQL:")).strong().color(palette.text));
            ui.add(egui::TextEdit::multiline(&mut s.example_sql.as_str())
                .font(egui::TextStyle::Monospace)
                .desired_rows(4)
                .desired_width(f32::INFINITY));
            ui.horizontal(|ui| {
                ui.label(RichText::new(format!("{}: {}", tr!("首次出现"), s.first_seen.as_deref().unwrap_or("-"))).color(palette.weak_text));
                ui.label(RichText::new(format!("{}: {}", tr!("最后出现"), s.last_seen.as_deref().unwrap_or("-"))).color(palette.weak_text));
                ui.label(RichText::new(format!("{}: {}", tr!("发送行数"), s.total_rows_sent)).color(palette.weak_text));
            });
        }
    }
}

pub(super) fn render_raw_entries_tab(ui: &mut egui::Ui, state: &mut SlowQueryTabState, palette: &MacUiPalette) {
    if state.raw_entries.as_ref().is_none_or(|e| e.is_empty()) {
        ui.centered_and_justified(|ui| {
            ui.label(RichText::new(tr!("无日志数据，请先导入文件")).color(palette.weak_text));
        });
        return;
    }

    ui.label(RichText::new(format!("{}: {}", tr!("共"), state.raw_entries.as_ref().unwrap().len())).color(palette.weak_text));

    let sortable_columns: &[(&str, Option<RawEntrySortKey>)] = &[
        (tr!("#"), None),
        (tr!("执行语句"), None),
        (tr!("语句类型"), Some(RawEntrySortKey::StatementType)),
        (tr!("发生时间"), Some(RawEntrySortKey::Timestamp)),
        (tr!("执行时间(s)"), Some(RawEntrySortKey::QueryTime)),
        (tr!("等待锁时间"), Some(RawEntrySortKey::LockTime)),
        (tr!("结果行数"), Some(RawEntrySortKey::RowsSent)),
        (tr!("扫描行数"), Some(RawEntrySortKey::RowsExamined)),
        (tr!("所属数据库"), Some(RawEntrySortKey::Database)),
        (tr!("账号"), Some(RawEntrySortKey::User)),
        (tr!("IP地址"), Some(RawEntrySortKey::Host)),
    ];

    egui::ScrollArea::horizontal()
        .id_salt("raw_entries_hscroll")
        .auto_shrink([false, true])
        .show(ui, |ui| {
            let table = egui_extras::TableBuilder::new(ui)
                .striped(true)
                .resizable(true)
                .cell_layout(egui::Layout::left_to_right(egui::Align::Center))
                .column(egui_extras::Column::auto().at_least(40.0))
                .column(egui_extras::Column::remainder().at_least(240.0))
                .column(egui_extras::Column::auto().at_least(64.0))
                .column(egui_extras::Column::auto().at_least(150.0))
                .column(egui_extras::Column::auto().at_least(70.0))
                .column(egui_extras::Column::auto().at_least(70.0))
                .column(egui_extras::Column::auto().at_least(64.0))
                .column(egui_extras::Column::auto().at_least(64.0))
                .column(egui_extras::Column::auto().at_least(100.0))
                .column(egui_extras::Column::auto().at_least(80.0))
                .column(egui_extras::Column::auto().at_least(120.0));

            table.header(30.0, |mut header| {
                for &(label, key) in sortable_columns {
                    header.col(|ui| {
                        let sort_state = key.and_then(|k| {
                            if state.raw_sort_key == Some(k) {
                                Some(!state.raw_sort_ascending)
                            } else {
                                None
                            }
                        });
                        let (choice, _, _, _) = table_header_cell(
                            ui, palette, label, key.is_some(), sort_state, false, false, None, false, false,
                        );
                        match choice {
                            Some(TableHeaderSortChoice::Ascending) => {
                                state.raw_sort_key = Some(key.unwrap());
                                state.raw_sort_ascending = true;
                                apply_raw_sort(state, key.unwrap(), true);
                            }
                            Some(TableHeaderSortChoice::Descending) => {
                                state.raw_sort_key = Some(key.unwrap());
                                state.raw_sort_ascending = false;
                                apply_raw_sort(state, key.unwrap(), false);
                            }
                            _ => {}
                        }
                    });
                }
            }).body(|body| {
                // 与数据页一致：固定行高 + 虚拟化渲染，滚动条拖动时只布局可视区行。
                // SQL 截断为单行，Label::truncate 内置 tooltip 会在截断时显示完整文本。
                let entries = state.raw_entries.as_ref().unwrap();
                let sorted = &state.raw_sorted_indices;
                body.rows(28.0, entries.len(), |mut row| {
                    let row_idx = row.index();
                    // 有排序时按排序后的行序取条目，未排序时退回自然顺序
                    let idx = sorted.get(row_idx).copied().unwrap_or(row_idx);
                    let e = &entries[idx];
                    row.col(|ui| { ui.label(RichText::new((row_idx + 1).to_string()).color(palette.weak_text)); });
                    let sql_oneline = e.sql.replace('\n', " ");
                    row.col(|ui| {
                        ui.add(
                            egui::Label::new(RichText::new(&sql_oneline).color(palette.text))
                                .truncate(),
                        );
                    });
                    row.col(|ui| { ui.label(RichText::new(sql_statement_type(&e.sql)).color(palette.text)); });
                    row.col(|ui| { ui.label(RichText::new(e.timestamp.as_deref().unwrap_or("-")).color(palette.text)); });
                    row.col(|ui| { ui.label(RichText::new(format!("{:.6}", e.query_time_secs)).color(palette.text)); });
                    row.col(|ui| { ui.label(RichText::new(format!("{:.6}", e.lock_time_secs)).color(palette.text)); });
                    row.col(|ui| { ui.label(RichText::new(e.rows_sent.to_string()).color(palette.text)); });
                    row.col(|ui| { ui.label(RichText::new(e.rows_examined.to_string()).color(palette.text)); });
                    row.col(|ui| { ui.label(RichText::new(e.database.as_deref().unwrap_or("-")).color(palette.text)); });
                    row.col(|ui| { ui.label(RichText::new(e.user.as_deref().unwrap_or("-")).color(palette.text)); });
                    row.col(|ui| { ui.label(RichText::new(e.host.as_deref().unwrap_or("-")).color(palette.text)); });
                });
            });
        });
}

/// 对原始日志条目按指定字段排序，结果写入 state.raw_sorted_indices（行索引数组）
pub(super) fn apply_raw_sort(state: &mut SlowQueryTabState, key: RawEntrySortKey, ascending: bool) {
    let Some(entries) = &state.raw_entries else { return; };
    let mut idxs: Vec<usize> = (0..entries.len()).collect();
    idxs.sort_by(|&a, &b| {
        let ord = cmp_raw_entry(&entries[a], &entries[b], key);
        if ascending { ord } else { ord.reverse() }
    });
    state.raw_sorted_indices = idxs;
}

/// 原始日志条目两两比较
pub(super) fn cmp_raw_entry(
    a: &slowlog_parser::SlowQueryEntry,
    b: &slowlog_parser::SlowQueryEntry,
    key: RawEntrySortKey,
) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    match key {
        RawEntrySortKey::StatementType => sql_statement_type(&a.sql).cmp(&sql_statement_type(&b.sql)),
        RawEntrySortKey::Timestamp => a.timestamp.cmp(&b.timestamp),
        RawEntrySortKey::QueryTime => a.query_time_secs.partial_cmp(&b.query_time_secs).unwrap_or(Ordering::Equal),
        RawEntrySortKey::LockTime => a.lock_time_secs.partial_cmp(&b.lock_time_secs).unwrap_or(Ordering::Equal),
        RawEntrySortKey::RowsSent => a.rows_sent.cmp(&b.rows_sent),
        RawEntrySortKey::RowsExamined => a.rows_examined.cmp(&b.rows_examined),
        RawEntrySortKey::Database => a.database.cmp(&b.database),
        RawEntrySortKey::User => a.user.cmp(&b.user),
        RawEntrySortKey::Host => a.host.cmp(&b.host),
    }
}

pub(super) fn debug_report(run_id: &str, hypothesis_id: &str, location: &str, msg: &str, data: String) {
    let env_path = ".dbg/startup-spinner.env";
    let env_content = std::fs::read_to_string(env_path).unwrap_or_default();
    let server_url = env_content
        .lines()
        .find_map(|line| line.strip_prefix("DEBUG_SERVER_URL="))
        .unwrap_or("http://127.0.0.1:7777/event");
    let session_id = env_content
        .lines()
        .find_map(|line| line.strip_prefix("DEBUG_SESSION_ID="))
        .unwrap_or("startup-spinner");
    let body = format!(
        "{{\"sessionId\":\"{}\",\"runId\":\"{}\",\"hypothesisId\":\"{}\",\"location\":\"{}\",\"msg\":\"{}\",\"data\":\"{}\",\"ts\":{}}}",
        debug_escape_json(session_id),
        debug_escape_json(run_id),
        debug_escape_json(hypothesis_id),
        debug_escape_json(location),
        debug_escape_json(msg),
        debug_escape_json(&data),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|value| value.as_millis())
            .unwrap_or_default()
    );
    if let Some((host, port, path)) = debug_parse_http_url(server_url) {
        use std::io::Write as _;
        use std::net::TcpStream;
        if let Ok(mut stream) = TcpStream::connect((host.as_str(), port)) {
            let request = format!(
                "POST {} HTTP/1.1\r\nHost: {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                path,
                host,
                body.len(),
                body
            );
            let _ = stream.write_all(request.as_bytes());
        }
    }
}

pub(super) fn debug_parse_http_url(url: &str) -> Option<(String, u16, String)> {
    let raw = url.strip_prefix("http://")?;
    let (host_port, path) = match raw.split_once('/') {
        Some((host_port, path)) => (host_port, format!("/{}", path)),
        None => (raw, "/event".to_string()),
    };
    let (host, port) = match host_port.split_once(':') {
        Some((host, port)) => (host.to_string(), port.parse().ok()?),
        None => (host_port.to_string(), 80),
    };
    Some((host, port, path))
}

pub(super) fn debug_escape_json(value: &str) -> String {
    value
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n")
        .replace('\r', "\\r")
}
