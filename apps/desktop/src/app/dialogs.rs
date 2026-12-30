//! 各类弹窗渲染：连接、删除确认、保存查询、DDL、快捷键、日志、最近标签等。
//!
//! 从 app/mod.rs 拆出；通过 `use super::*` 访问 DesktopApp 的状态与私有方法。

use super::*;
use super::sql_build::*;
use super::style::*;
use super::grid::*;
use i18n::tr;

impl DesktopApp {
fn path_picker_row(ui: &mut egui::Ui, label: &str, value: &mut String, style: ButtonStyle) {
    ui.label(RichText::new(label).color(ui.visuals().weak_text_color()));
    ui.horizontal(|ui| {
        ui.add_sized(
            [300.0, 30.0],
            TextEdit::singleline(value)
                .margin(egui::Margin::symmetric(10, 4))
                .vertical_align(egui::Align::Center),
        );
        if mini_button(ui, tr!("浏览..."), style).clicked()
            && let Some(path) = rfd::FileDialog::new().pick_file()
        {
            *value = path.display().to_string();
        }
    });
    ui.end_row();
}

pub(super) fn render_connection_dialog(&mut self, ctx: &egui::Context) {
        if !self.is_connection_dialog_open {
            return;
        }
        let mut open = self.is_connection_dialog_open;
        let mut should_close = false;
        let title = if self.editing_connection_id.is_some() {
            tr!("编辑连接")
        } else {
            tr!("新建连接")
        };
        let palette = MacDialogPalette::from(&self.theme.colors);
        let browse_btn_style = mini_subtle_style(&self.theme.colors, self.theme.fonts.sm);
        egui::Window::new(if self.editing_connection_id.is_some() {
            tr!("编辑连接")
        } else {
            tr!("新建连接")
        })
        .collapsible(false)
        .resizable(false)
        .movable(false)
        .title_bar(false)
        .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
        .fixed_size([660.0, 480.0])
        .frame(
            egui::Frame::new()
                .fill(palette.window_bg)
                .stroke(Stroke::new(1.0, palette.border))
                .corner_radius(self.theme.colors.radius_xxl)
                .inner_margin(egui::Margin { left: 22, right: 22, top: 14, bottom: 12 }),
        )
        .open(&mut open)
        .show(ctx, |ui| {
            ui.scope(|ui| {
                apply_mac_dialog_style(ui, palette);
                let small_radius = egui::CornerRadius::same(4);
                ui.style_mut().visuals.widgets.inactive.corner_radius = small_radius;
                ui.style_mut().visuals.widgets.hovered.corner_radius = small_radius;
                ui.style_mut().visuals.widgets.active.corner_radius = small_radius;
                ui.style_mut().visuals.widgets.open.corner_radius = small_radius;
                ui.set_width(620.0);
                // 固定内容最小高度，切换基础/高级配置时弹窗高度不跳动
                ui.set_min_height(458.0);
                ui.spacing_mut().item_spacing = egui::vec2(14.0, 10.0);

                ui.horizontal(|ui| {
                    ui.label(RichText::new(title).size(self.theme.fonts.heading).strong().color(palette.title));
                    ui.add_space(14.0);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if mini_button(ui, tr!("关闭"), mini_hide_style(&self.theme.colors, self.theme.fonts.sm)).clicked() {
                            should_close = true;
                        }
                    });
                });
                ui.add_space(4.0);

                // 基础 / 高级配置切换
                ui.horizontal(|ui| {
                    if segment_button(ui, tr!("基础配置"), !self.connection_form.advanced_tab).clicked() {
                        self.connection_form.advanced_tab = false;
                    }
                    if segment_button(ui, tr!("高级配置"), self.connection_form.advanced_tab).clicked() {
                        self.connection_form.advanced_tab = true;
                    }
                });
                ui.add_space(4.0);

                egui::Frame::new()
                    .inner_margin(egui::Margin::symmetric(16, 12))
                    .show(ui, |ui| {
                        // 内容区固定高度，避免切换选项卡时底部按钮上下移动
                        ui.set_min_height(276.0);
                        let prev_inactive = ui.style().visuals.widgets.inactive.bg_stroke;
                        let prev_non_bg = ui.style().visuals.widgets.noninteractive.bg_fill;
                        let prev_non_stroke = ui.style().visuals.widgets.noninteractive.bg_stroke;
                        ui.style_mut().visuals.widgets.noninteractive.bg_fill = Color32::TRANSPARENT;
                        ui.style_mut().visuals.widgets.noninteractive.bg_stroke = Stroke::NONE;

                        if !self.connection_form.advanced_tab {
                            // ── 基础配置 ──
                            egui::Grid::new("connection-form-grid")
                                .num_columns(2)
                                .spacing([16.0, 8.0])
                                .min_col_width(108.0)
                                .show(ui, |ui| {
                                    form_grid_row(ui, tr!("数据库"), |ui| {
                                        let kind_label = match self.connection_form.kind {
                                            DatabaseKind::MySql => "MySQL",
                                            DatabaseKind::Postgres => "PostgreSQL",
                                            DatabaseKind::MongoDb => "MongoDB",
                                            DatabaseKind::Sqlite => "SQLite",
                                        };
                                        let kind_items = [
                                            ("MySQL", matches!(self.connection_form.kind, DatabaseKind::MySql)),
                                            ("PostgreSQL", matches!(self.connection_form.kind, DatabaseKind::Postgres)),
                                            ("MongoDB", matches!(self.connection_form.kind, DatabaseKind::MongoDb)),
                                            ("SQLite", matches!(self.connection_form.kind, DatabaseKind::Sqlite)),
                                        ];
                                        if let Some(sel) = toolbar_dropdown_sized(
                                            ui,
                                            egui::Id::new("connection-db-kind"),
                                            kind_label,
                                            380.0,
                                            &kind_items,
                                            30.0,
                                            4.0,
                                        ) {
                                            match sel {
                                                0 => {
                                                    self.connection_form.kind = DatabaseKind::MySql;
                                                    self.connection_form.port = "3306".into();
                                                    self.connection_form.direct_connection = false;
                                                }
                                                1 => {
                                                    self.connection_form.kind = DatabaseKind::Postgres;
                                                    self.connection_form.port = "5432".into();
                                                    self.connection_form.direct_connection = false;
                                                }
                                                3 => {
                                                    self.connection_form.kind = DatabaseKind::Sqlite;
                                                    self.connection_form.port = "0".into();
                                                    self.connection_form.direct_connection = false;
                                                }
                                                _ => {
                                                    self.connection_form.kind = DatabaseKind::MongoDb;
                                                    self.connection_form.port = "27017".into();
                                                    self.connection_form.direct_connection = true;
                                                }
                                            }
                                        }
                                    });
                                    if self.connection_form.kind == DatabaseKind::Sqlite {
                                        form_grid_row(ui, tr!("文件路径"), |ui| {
                                            ui.horizontal(|ui| {
                                                ui.add_sized(
                                                    [280.0, 30.0],
                                                    TextEdit::singleline(&mut self.connection_form.file_path).margin(egui::Margin::symmetric(10, 4)).vertical_align(egui::Align::Center),
                                                );
                                                if mini_button(ui, tr!("浏览..."), mini_subtle_style(&self.theme.colors, self.theme.fonts.sm)).clicked() {
                                                    if let Some(path) = rfd::FileDialog::new()
                                                        .add_filter("SQLite", &["db", "sqlite", "sqlite3"])
                                                        .pick_file()
                                                    {
                                                        self.connection_form.file_path = path.display().to_string();
                                                    }
                                                }
                                                let new_db_btn = mini_button(ui, tr!("新建空库"), mini_subtle_style(&self.theme.colors, self.theme.fonts.sm));
                                                if new_db_btn
                                                    .on_hover_text(tr!("新建空库：选择保存位置即可创建新的 SQLite 数据库文件"))
                                                    .clicked()
                                                {
                                                    if let Some(path) = rfd::FileDialog::new()
                                                        .add_filter("SQLite", &["db", "sqlite", "sqlite3"])
                                                        .set_file_name("new.db")
                                                        .save_file()
                                                    {
                                                        self.connection_form.file_path = path.display().to_string();
                                                    }
                                                }
                                            });
                                        });
                                    }
                                    form_row(ui, tr!("名称"), &mut self.connection_form.name);
                                    if self.connection_form.kind != DatabaseKind::Sqlite {
                                        form_row(ui, tr!("主机"), &mut self.connection_form.host);
                                        form_row(ui, tr!("端口"), &mut self.connection_form.port);
                                        form_row(ui, tr!("用户名"), &mut self.connection_form.username);
                                        form_grid_row(ui, tr!("密码"), |ui| {
                                            ui.add_sized(
                                                [380.0, 30.0],
                                                TextEdit::singleline(&mut self.connection_form.password).password(true).margin(egui::Margin::symmetric(10, 4)).vertical_align(egui::Align::Center),
                                            );
                                        });
                                        match self.connection_form.kind {
                                            DatabaseKind::Postgres => {
                                                form_grid_row(ui, tr!("默认数据库"), |ui| {
                                                    ui.add_sized(
                                                        [380.0, 30.0],
                                                        TextEdit::singleline(&mut self.connection_form.default_database).margin(egui::Margin::symmetric(10, 4)).vertical_align(egui::Align::Center),
                                                    );
                                                });
                                            }
                                            DatabaseKind::MongoDb => {
                                                form_grid_row(ui, tr!("验证数据库"), |ui| {
                                                    ui.add_sized(
                                                        [380.0, 30.0],
                                                        TextEdit::singleline(&mut self.connection_form.default_database).margin(egui::Margin::symmetric(10, 4)).vertical_align(egui::Align::Center),
                                                    );
                                                });
                                            }
                                            _ => {}
                                        }
                                    }
                                });
                            ui.add_space(4.0);
                            ui.horizontal(|ui| {
                                if self.connection_form.kind != DatabaseKind::Sqlite {
                                    ui.checkbox(&mut self.connection_form.save_password, tr!("保存密码"));
                                }
                                if self.connection_form.kind == DatabaseKind::MongoDb {
                                    ui.add_space(16.0);
                                    ui.checkbox(&mut self.connection_form.direct_connection, tr!("直接连接"));
                                }
                            });
                        } else {
                            // ── 高级配置：按类别分子页，避免字段混排 ──
                            if self.connection_form.kind == DatabaseKind::Sqlite {
                                ui.add_space(120.0);
                                ui.vertical_centered(|ui| {
                                    ui.label(RichText::new(tr!("SQLite 为本地文件数据库，无需高级网络配置")).color(palette.subtitle));
                                });
                            } else {
                                if self.connection_form.advanced_section == 3
                                    && self.connection_form.kind != DatabaseKind::MongoDb
                                {
                                    self.connection_form.advanced_section = 0;
                                }
                                ui.horizontal(|ui| {
                                    if segment_button(ui, "TLS", self.connection_form.advanced_section == 0).clicked() {
                                        self.connection_form.advanced_section = 0;
                                    }
                                    if segment_button(ui, tr!("SSH 隧道"), self.connection_form.advanced_section == 1).clicked() {
                                        self.connection_form.advanced_section = 1;
                                    }
                                    if segment_button(ui, tr!("代理"), self.connection_form.advanced_section == 2).clicked() {
                                        self.connection_form.advanced_section = 2;
                                    }
                                    if self.connection_form.kind == DatabaseKind::MongoDb
                                        && segment_button(ui, "MongoDB", self.connection_form.advanced_section == 3).clicked()
                                    {
                                        self.connection_form.advanced_section = 3;
                                    }
                                });
                                ui.add_space(6.0);
                                let section = self.connection_form.advanced_section;
                                let form = &mut self.connection_form;
                                match section {
                                    0 => {
                                        egui::Grid::new("advanced-tls-grid")
                                            .num_columns(2)
                                            .spacing([16.0, 8.0])
                                            .min_col_width(108.0)
                                            .show(ui, |ui| {
                                                form_grid_row(ui, "TLS", |ui| {
                                                    let ssl_label = match form.ssl_mode {
                                                        SslMode::Disable => tr!("禁用"),
                                                        SslMode::Prefer => tr!("优先"),
                                                        SslMode::Require => tr!("必须"),
                                                        SslMode::VerifyCa => tr!("验证 CA"),
                                                        SslMode::VerifyFull => tr!("完全验证"),
                                                    };
                                                    let ssl_items = [
                                                        (tr!("禁用"), form.ssl_mode == SslMode::Disable),
                                                        (tr!("优先"), form.ssl_mode == SslMode::Prefer),
                                                        (tr!("必须"), form.ssl_mode == SslMode::Require),
                                                        (tr!("验证 CA"), form.ssl_mode == SslMode::VerifyCa),
                                                        (tr!("完全验证"), form.ssl_mode == SslMode::VerifyFull),
                                                    ];
                                                    if let Some(sel) = toolbar_dropdown_sized(
                                                        ui,
                                                        egui::Id::new("connection-ssl-mode"),
                                                        ssl_label,
                                                        380.0,
                                                        &ssl_items,
                                                        30.0,
                                                        4.0,
                                                    ) {
                                                        form.ssl_mode = match sel {
                                                            0 => SslMode::Disable,
                                                            1 => SslMode::Prefer,
                                                            2 => SslMode::Require,
                                                            3 => SslMode::VerifyCa,
                                                            _ => SslMode::VerifyFull,
                                                        };
                                                    }
                                                });
                                                if form.ssl_mode != SslMode::Disable {
                                                    Self::path_picker_row(ui, tr!("CA 证书路径"), &mut form.ssl_ca_cert, browse_btn_style);
                                                    if form.kind == DatabaseKind::MongoDb {
                                                        Self::path_picker_row(ui, tr!("客户端证书/私钥（PEM）"), &mut form.ssl_client_cert, browse_btn_style);
                                                    } else {
                                                        Self::path_picker_row(ui, tr!("客户端证书路径"), &mut form.ssl_client_cert, browse_btn_style);
                                                        Self::path_picker_row(ui, tr!("客户端私钥路径"), &mut form.ssl_client_key, browse_btn_style);
                                                    }
                                                }
                                            });
                                    }
                                    1 => {
                                        ui.checkbox(&mut form.ssh_tunnel_enabled, tr!("使用 SSH 隧道"));
                                        if form.ssh_tunnel_enabled {
                                            egui::Grid::new("advanced-ssh-grid")
                                                .num_columns(2)
                                                .spacing([16.0, 8.0])
                                                .min_col_width(108.0)
                                                .show(ui, |ui| {
                                                    form_row(ui, tr!("SSH 主机"), &mut form.ssh_host);
                                                    form_row(ui, tr!("SSH 端口"), &mut form.ssh_port);
                                                    form_row(ui, tr!("SSH 用户名"), &mut form.ssh_username);
                                                    form_grid_row(ui, tr!("SSH 认证方式"), |ui| {
                                                        let current = form.ssh_auth_method;
                                                        let label = match current {
                                                            SshAuthMethod::Password => tr!("密码"),
                                                            SshAuthMethod::PrivateKey => tr!("私钥"),
                                                            SshAuthMethod::Agent => tr!("SSH Agent"),
                                                        };
                                                        let items = [
                                                            (tr!("密码"), current == SshAuthMethod::Password),
                                                            (tr!("私钥"), current == SshAuthMethod::PrivateKey),
                                                            (tr!("SSH Agent"), current == SshAuthMethod::Agent),
                                                        ];
                                                        if let Some(sel) = toolbar_dropdown_sized(
                                                            ui,
                                                            egui::Id::new("connection-ssh-auth"),
                                                            label,
                                                            380.0,
                                                            &items,
                                                            30.0,
                                                            4.0,
                                                        ) {
                                                            form.ssh_auth_method = match sel {
                                                                0 => SshAuthMethod::Password,
                                                                1 => SshAuthMethod::PrivateKey,
                                                                _ => SshAuthMethod::Agent,
                                                            };
                                                        }
                                                    });
                                                    match form.ssh_auth_method {
                                                        SshAuthMethod::Password => {
                                                            form_grid_row(ui, tr!("SSH 密码"), |ui| {
                                                                ui.add_sized(
                                                                    [380.0, 30.0],
                                                                    TextEdit::singleline(&mut form.ssh_password).password(true).margin(egui::Margin::symmetric(10, 4)).vertical_align(egui::Align::Center),
                                                                );
                                                            });
                                                        }
                                                        SshAuthMethod::PrivateKey => {
                                                            Self::path_picker_row(ui, tr!("私钥文件"), &mut form.ssh_private_key_path, browse_btn_style);
                                                            form_grid_row(ui, tr!("私钥密码"), |ui| {
                                                                ui.add_sized(
                                                                    [380.0, 30.0],
                                                                    TextEdit::singleline(&mut form.ssh_passphrase).password(true).margin(egui::Margin::symmetric(10, 4)).vertical_align(egui::Align::Center),
                                                                );
                                                            });
                                                        }
                                                        SshAuthMethod::Agent => {
                                                            ui.label(RichText::new(tr!("使用 SSH_AUTH_SOCK / Pageant 中的密钥")).color(palette.subtitle));
                                                            ui.end_row();
                                                        }
                                                    }
                                                });
                                        } else {
                                            ui.label(RichText::new(tr!("勾选后通过 SSH 跳板机连接数据库")).color(palette.subtitle));
                                        }
                                        if form.ssh_tunnel_enabled && form.proxy_enabled {
                                            ui.small(RichText::new(tr!("SSH 隧道优先于代理")).color(palette.subtitle));
                                        }
                                    }
                                    2 => {
                                        ui.checkbox(&mut form.proxy_enabled, tr!("使用代理"));
                                        if form.proxy_enabled {
                                            egui::Grid::new("advanced-proxy-grid")
                                                .num_columns(2)
                                                .spacing([16.0, 8.0])
                                                .min_col_width(108.0)
                                                .show(ui, |ui| {
                                                    form_grid_row(ui, tr!("代理类型"), |ui| {
                                                        let current = form.proxy_type;
                                                        let label = match current {
                                                            ProxyType::Socks5 => "SOCKS5",
                                                            ProxyType::Http => "HTTP",
                                                        };
                                                        let items = [
                                                            ("SOCKS5", current == ProxyType::Socks5),
                                                            ("HTTP", current == ProxyType::Http),
                                                        ];
                                                        if let Some(sel) = toolbar_dropdown_sized(
                                                            ui,
                                                            egui::Id::new("connection-proxy-type"),
                                                            label,
                                                            380.0,
                                                            &items,
                                                            30.0,
                                                            4.0,
                                                        ) {
                                                            form.proxy_type = if sel == 0 { ProxyType::Socks5 } else { ProxyType::Http };
                                                        }
                                                    });
                                                    form_row(ui, tr!("代理主机"), &mut form.proxy_host);
                                                    form_row(ui, tr!("代理端口"), &mut form.proxy_port);
                                                    form_row(ui, tr!("代理用户名"), &mut form.proxy_username);
                                                    form_grid_row(ui, tr!("代理密码"), |ui| {
                                                        ui.add_sized(
                                                            [380.0, 30.0],
                                                            TextEdit::singleline(&mut form.proxy_password).password(true).margin(egui::Margin::symmetric(10, 4)).vertical_align(egui::Align::Center),
                                                        );
                                                    });
                                                });
                                        } else {
                                            ui.label(RichText::new(tr!("勾选后通过 SOCKS5 / HTTP 代理连接数据库")).color(palette.subtitle));
                                        }
                                        if form.ssh_tunnel_enabled && form.proxy_enabled {
                                            ui.small(RichText::new(tr!("SSH 隧道优先于代理")).color(palette.subtitle));
                                        }
                                    }
                                    _ => {
                                        egui::Grid::new("advanced-mongo-grid")
                                            .num_columns(2)
                                            .spacing([16.0, 8.0])
                                            .min_col_width(108.0)
                                            .show(ui, |ui| {
                                                form_row(ui, tr!("认证数据库"), &mut form.mongo_auth_source);
                                                form_grid_row(ui, tr!("读取偏好"), |ui| {
                                                    let items: Vec<(&str, bool)> = [
                                                        (tr!("默认"), ""),
                                                        ("Primary", "primary"),
                                                        ("PrimaryPreferred", "primarypreferred"),
                                                        ("Secondary", "secondary"),
                                                        ("SecondaryPreferred", "secondarypreferred"),
                                                        ("Nearest", "nearest"),
                                                    ]
                                                    .iter()
                                                    .map(|(label, value)| (*label, form.mongo_read_preference.eq_ignore_ascii_case(value)))
                                                    .collect();
                                                    let current_label = items
                                                        .iter()
                                                        .find(|(_, selected)| *selected)
                                                        .map(|(label, _)| *label)
                                                        .unwrap_or_else(|| tr!("默认"));
                                                    if let Some(sel) = toolbar_dropdown_sized(
                                                        ui,
                                                        egui::Id::new("connection-mongo-read-pref"),
                                                        current_label,
                                                        380.0,
                                                        &items,
                                                        30.0,
                                                        4.0,
                                                    ) {
                                                        form.mongo_read_preference =
                                                            ["", "primary", "primarypreferred", "secondary", "secondarypreferred", "nearest"][sel].to_string();
                                                    }
                                                });
                                                form_row(ui, tr!("副本集名称"), &mut form.replica_set);
                                                form_row(ui, tr!("自定义 URI"), &mut form.connection_uri);
                                            });
                                        ui.add_space(4.0);
                                        ui.small(
                                            RichText::new(tr!("填写 URI 后将忽略主机/端口/用户等字段，可直接粘贴 mongodb+srv:// 连接字符串"))
                                                .color(palette.subtitle),
                                        );
                                    }
                                }
                            }
                        }
                        ui.style_mut().visuals.widgets.inactive.bg_stroke = prev_inactive;
                        ui.style_mut().visuals.widgets.noninteractive.bg_fill = prev_non_bg;
                        ui.style_mut().visuals.widgets.noninteractive.bg_stroke = prev_non_stroke;
                    });

                ui.add_space(8.0);
                if let Some(rx) = self.pending_test_connection.take() {
                    match rx.try_recv() {
                        Ok(result) => {
                            self.connection_test_result = Some(result);
                        }
                        Err(std::sync::mpsc::TryRecvError::Empty) => {
                            self.pending_test_connection = Some(rx);
                            ui.spinner();
                        }
                        Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                            self.connection_test_result = Some((false, tr!("连接测试失败: 后台任务异常终止").into()));
                        }
                    }
                }
                if let Some((success, msg)) = &self.connection_test_result {
                    let ui_palette = MacUiPalette::from(&self.theme);
                    let color = if *success { ui_palette.success } else { ui_palette.danger };
                    ui.label(RichText::new(msg).color(color).size(self.theme.fonts.base));
                }
                let bottom_reserved = 36.0;
                let push = (ui.available_height() - bottom_reserved).max(0.0);
                ui.add_space(push);
                ui.horizontal(|ui| {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if mini_button(ui, tr!("保存连接"), mini_primary_style(&self.theme.colors, self.theme.fonts.sm)).clicked() {
                            self.save_connection_form();
                        }
                        ui.add_space(8.0);
                        if mini_button(ui, tr!("测试连接"), mini_subtle_style(&self.theme.colors, self.theme.fonts.sm)).clicked() {
                            self.test_connection_form();
                        }
                    });
                });
            });
        });
        if should_close || !self.is_connection_dialog_open {
            self.is_connection_dialog_open = false;
            self.connection_test_result = None;
            self.pending_test_connection = None;
        }
    }

    pub(super) fn render_delete_confirm_dialog(&mut self, ctx: &egui::Context) {
        let saved_query_pending = self.pending_saved_query_delete.clone();
        let table_rows_pending = self.pending_delete_confirmation.clone();
        let is_saved_query_delete = saved_query_pending.is_some();
        let is_table_rows_delete = table_rows_pending.is_some();
        if !is_saved_query_delete && !is_table_rows_delete {
            return;
        }

        // 为表行删除生成 SQL 预览
        let mut delete_sql: Option<String> = None;
        let mut delete_count = 0;
        if let Some(ref pending) = table_rows_pending {
            delete_count = pending.row_indices.len();
            if self.active_tab == pending.active_tab {
                if let Some((database_kind, table, definition, rows)) =
                    self.active_table_row_contexts(&pending.row_indices)
                {
                    if database_kind == DatabaseKind::MongoDb {
                        let match_docs: Option<Vec<String>> = rows
                            .iter()
                            .map(|row| build_mongo_row_match_doc(definition.as_ref(), row))
                            .collect();
                        if let Some(docs) = match_docs {
                            if docs.len() == 1 {
                                delete_sql = Some(format!("db.{}.deleteOne({{ {} }})", table.table, docs[0]));
                            } else {
                                let or_list = docs.iter()
                                    .map(|d| format!("{{ {d} }}"))
                                    .collect::<Vec<_>>()
                                    .join(",\n  ");
                                delete_sql = Some(format!("db.{}.deleteMany({{\n  $or: [{or_list}]\n}})", table.table));
                            }
                        }
                    } else {
                        let pk_columns: Vec<String> = definition.as_ref()
                            .map(|def| def.columns.iter().filter(|c| c.primary_key).map(|c| c.name.clone()).collect())
                            .unwrap_or_default();
                        if pk_columns.len() == 1 {
                            let pk_name = &pk_columns[0];
                            let pk_values: Vec<String> = rows.iter()
                                .filter_map(|row| row.get(pk_name.as_str()))
                                .map(|v| match v {
                                QueryCellValue::Bytes(bytes) => binary_sql_literal(bytes, database_kind),
                                _ => sql_string_literal(v.as_text().unwrap_or_default(), database_kind),
                            })
                                .collect();
                            delete_sql = Some(format!(
                                "DELETE FROM {}\nWHERE {} IN ({})",
                                qualified_table_name(database_kind, &table),
                                quote_identifier(database_kind, pk_name),
                                pk_values.join(", ")
                            ));
                        } else {
                            let where_clauses = rows.iter()
                                .map(|row| build_table_row_match_clause(database_kind, definition.as_ref(), row, &table))
                                .collect::<Option<Vec<_>>>();
                            if let Some(clauses) = where_clauses {
                                let joined = clauses.iter()
                                    .map(|c| format!("({c})"))
                                    .collect::<Vec<_>>()
                                    .join("\n   OR ");
                                delete_sql = Some(format!(
                                    "DELETE FROM {}\nWHERE {}",
                                    qualified_table_name(database_kind, &table),
                                    joined
                                ));
                            }
                        }
                    }
                }
            }
        }

        let palette = MacDialogPalette::from(&self.theme.colors);
        let mut should_close = false;
        let mut should_confirm = false;

        let message = if is_saved_query_delete {
            tr!("确认要删除「{}」吗？", saved_query_pending.as_ref().unwrap().title)
        } else {
            tr!("确认要删除 {} 条记录吗？", delete_count)
        };

        let can_confirm_on_enter = saved_query_pending.as_ref().map(|p| p.confirm_on_enter)
            .or_else(|| table_rows_pending.as_ref().map(|p| p.confirm_on_enter))
            .unwrap_or(false);

        // Esc 关闭
        ctx.input_mut(|input| {
            if input.key_pressed(egui::Key::Escape) {
                should_close = true;
            }
        });

        // Enter 确认
        if can_confirm_on_enter {
            ctx.input_mut(|input| {
                if input.key_pressed(egui::Key::Enter) {
                    should_confirm = true;
                    should_close = true;
                }
            });
        }

        // 半透明遮罩
        let screen = ctx.content_rect();
        let colors = &self.theme.colors;
        let backdrop_color = colors.dialog_backdrop;
        let mut backdrop_clicked = false;
        let overlay_response = egui::Area::new("delete-confirm-backdrop".into())
            .order(egui::Order::Background)
            .fixed_pos(screen.left_top())
            .show(ctx, |ui| {
                ui.allocate_response(screen.size(), egui::Sense::click());
                ui.painter().rect_filled(screen, 0.0, backdrop_color);
            });
        if overlay_response.response.clicked() {
            backdrop_clicked = true;
        }

        let has_sql = delete_sql.is_some();
        let card_w = if has_sql { 580.0 } else { 340.0 };
        let header_h = if has_sql { 48.0 } else { 62.0 };
        let footer_h = 26.0;
        let sql_h = if has_sql { 112.0 } else { 0.0 };
        let gap_header_to_sql = if has_sql { 12.0 } else { 0.0 };
        let gap_sql_to_footer = if has_sql { 16.0 } else { 0.0 };
        let card_h = if has_sql {
            20.0 + header_h + gap_header_to_sql + sql_h + gap_sql_to_footer + footer_h + 20.0
        } else {
            20.0 + header_h + 10.0 + footer_h + 20.0
        };

        egui::Area::new("delete-confirm".into())
            .order(egui::Order::Foreground)
            .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
            .interactable(true)
            .show(ctx, |ui| {
                apply_mac_dialog_style(ui, palette);
                let max_rect = ui.max_rect();
                let card_rect =
                    egui::Rect::from_center_size(max_rect.center(), egui::vec2(card_w, card_h));

                ui.scope_builder(egui::UiBuilder::new().max_rect(card_rect), |ui| {
                    let r = colors.radius_xxl;
                    let bg = colors.dialog_card_bg;
                    let shadow_color = colors.dialog_card_shadow;
                    ui.painter().rect_filled(
                        ui.max_rect().translate(egui::vec2(0.0, 8.0)),
                        r,
                        shadow_color,
                    );
                    ui.painter().rect_filled(ui.max_rect(), r, bg);
                    ui.painter().rect_stroke(
                        ui.max_rect(), r,
                        Stroke::new(1.0, palette.border),
                        egui::StrokeKind::Outside,
                    );

                    let inner = ui.max_rect().shrink2(egui::vec2(24.0, 20.0));
                    ui.scope_builder(egui::UiBuilder::new().max_rect(inner), |ui| {
                        let inner_rect = ui.max_rect();
                        let header_rect = egui::Rect::from_min_size(
                            inner_rect.min,
                            egui::vec2(inner_rect.width(), header_h),
                        );
                        let footer_rect = egui::Rect::from_min_size(
                            egui::pos2(inner_rect.min.x, inner_rect.max.y - footer_h),
                            egui::vec2(inner_rect.width(), footer_h),
                        );

                        ui.scope_builder(egui::UiBuilder::new().max_rect(header_rect), |ui| {
                            ui.spacing_mut().item_spacing = egui::vec2(0.0, 6.0);
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing = egui::vec2(8.0, 0.0);
                                ui.label(RichText::new("⚠").size(self.theme.fonts.heading).color(colors.warning_icon));
                                ui.label(
                                    RichText::new(tr!("删除确认"))
                                        .size(self.theme.fonts.xl).color(palette.title).strong(),
                                );
                            });
                            ui.label(
                                RichText::new(&message)
                                    .size(self.theme.fonts.md).color(palette.text),
                            );
                        });

                        if let Some(ref sql) = delete_sql {
                            let mono_font = FontId::new(self.theme.fonts.mono, FontFamily::Monospace);
                            let sql_rect = egui::Rect::from_min_size(
                                egui::pos2(inner_rect.min.x, header_rect.max.y + gap_header_to_sql),
                                egui::vec2(inner_rect.width(), sql_h),
                            );
                            ui.scope_builder(egui::UiBuilder::new().max_rect(sql_rect), |ui| {
                                let sql_bg = colors.dialog_sql_block_bg;
                                egui::ScrollArea::vertical()
                                    .max_height(sql_rect.height())
                                    .show(ui, |ui| {
                                        egui::Frame::new()
                                            .fill(sql_bg)
                                            .corner_radius(egui::CornerRadius::same(self.theme.colors.radius_lg as u8))
                                            .inner_margin(egui::Margin::symmetric(10, 8))
                                            .show(ui, |ui| {
                                                ui.set_width(card_w - 68.0);
                                                let job = egui::text::LayoutJob::simple(
                                                    sql.clone(),
                                                    mono_font.clone(),
                                                    palette.text,
                                                    ui.available_width(),
                                                );
                                                ui.add(egui::Label::new(job).wrap());
                                            });
                                    });
                            });
                        }

                        ui.scope_builder(egui::UiBuilder::new().max_rect(footer_rect), |ui| {
                            ui.horizontal(|ui| {
                                ui.set_width(ui.available_width());
                                ui.add_space(ui.available_width());
                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    ui.spacing_mut().item_spacing = egui::vec2(8.0, 0.0);
                                    let danger_style = ButtonStyle { min_width: 44.0, min_height: 26.0, ..mini_danger_style(&self.theme.colors, self.theme.fonts.sm) };
                                    let subtle_style = ButtonStyle { min_width: 44.0, min_height: 26.0, ..mini_subtle_style(&self.theme.colors, self.theme.fonts.sm) };

                                    if mini_button(ui, tr!("删除"), danger_style).clicked() {
                                        should_confirm = true;
                                        should_close = true;
                                    }

                                    if mini_button(ui, tr!("取消"), subtle_style).clicked() {
                                        should_close = true;
                                    }
                                });
                            });
                        });
                    });
                });
            });

        if backdrop_clicked {
            should_close = true;
        }

        // Enable Enter confirmation for subsequent frames
        if let Some(ref mut p) = self.pending_saved_query_delete {
            p.confirm_on_enter = true;
        }
        if let Some(ref mut p) = self.pending_delete_confirmation {
            p.confirm_on_enter = true;
        }

        if should_confirm {
            if is_saved_query_delete {
                self.confirm_delete_saved_query();
            } else {
                self.confirm_pending_delete_rows();
                self.pending_delete_confirmation = None;
            }
        } else if should_close {
            self.pending_saved_query_delete = None;
            self.pending_delete_confirmation = None;
        }
    }

    pub(super) fn render_batch_save_confirm_dialog(&mut self, ctx: &egui::Context) {
        if !self.pending_batch_save {
            return;
        }
        let has_current_edit;
        let mut sql_statements: Vec<String> = Vec::new();
        let mut cell_count: usize = 0;

        if let Some(WorkspaceTab::Table(tab)) = self.tabs.get(self.active_tab) {
            let mut changes_by_row: std::collections::BTreeMap<usize, Vec<(&String, &PendingCellChange)>> = std::collections::BTreeMap::new();
            for ((row_idx, col), change) in &tab.pending_cell_changes {
                changes_by_row.entry(*row_idx).or_default().push((col, change));
                cell_count += 1;
            }
            // 加上当前编辑中的单元格
            has_current_edit = if let Some(edit) = tab.editing_cell.as_ref() {
                edit.value != edit.original_value || edit.is_null != edit.original_is_null
            } else { false };

            let database_kind = tab.database_kind;
            let qualified_table_name = qualified_table_name(database_kind, &tab.table);
            let definition = tab.definition.clone();
            let rows = tab.preview.as_ref().map(|p| p.rows.clone()).unwrap_or_default();
            let pk_columns: Vec<String> = definition.as_ref()
                .map(|def| def.columns.iter().filter(|c| c.primary_key).map(|c| c.name.clone()).collect())
                .unwrap_or_default();

            if database_kind == DatabaseKind::MongoDb {
                for (row_index, cols) in &changes_by_row {
                    if let Some(row) = rows.get(*row_index) {
                        if let Some(match_doc) = build_mongo_row_match_doc(definition.as_ref(), row) {
                            let field_entries: Vec<String> = cols.iter().map(|(col, chg)| {
                                let value_literal = if chg.new_is_null {
                                    "null".to_string()
                                } else {
                                    format!("\"{}\"", chg.new_value.replace('\\', "\\\\").replace('"', "\\\""))
                                };
                                format!("{}: {}", col, value_literal)
                            }).collect();
                            sql_statements.push(format!(
                                "db.{}.updateOne({{ {} }}, {{ $set: {{ {} }} }})",
                                tab.table.table, match_doc, field_entries.join(", ")
                            ));
                        }
                    }
                }
            } else if pk_columns.len() == 1 {
                let pk_name = &pk_columns[0];
                let mut row_info: Vec<(String, String)> = Vec::new();
                for (row_index, cols) in &changes_by_row {
                    if let Some(row) = rows.get(*row_index) {
                        let set_clauses: Vec<String> = cols.iter().map(|(col, chg)| {
                            format!("{} = {}",
                                quote_identifier(database_kind, col),
                                sql_editor_value_literal(&chg.new_value, chg.new_is_null, database_kind))
                        }).collect();
                        let pk_val = row.get(pk_name.as_str())
                            .map(|v| match v {
                                QueryCellValue::Bytes(bytes) => binary_sql_literal(bytes, database_kind),
                                _ => sql_string_literal(v.as_text().unwrap_or_default(), database_kind),
                            })
                            .unwrap_or_else(|| "NULL".to_string());
                        row_info.push((set_clauses.join(",\n    "), pk_val));
                    }
                }
                let mut groups: std::collections::BTreeMap<String, Vec<String>> = std::collections::BTreeMap::new();
                for (set_sql, pk_val) in row_info {
                    groups.entry(set_sql).or_default().push(pk_val);
                }
                let pk_quoted = quote_identifier(database_kind, pk_name);
                for (set_sql, pk_values) in &groups {
                    sql_statements.push(format!(
                        "UPDATE {}\nSET {}\nWHERE {} IN ({})",
                        qualified_table_name, set_sql, pk_quoted, pk_values.join(", ")
                    ));
                }
            } else {
                for (row_index, cols) in &changes_by_row {
                    if let Some(row) = rows.get(*row_index) {
                        if let Some(where_clause) = build_table_row_match_clause(database_kind, definition.as_ref(), row, &tab.table) {
                            let set_clauses: Vec<String> = cols.iter().map(|(col, chg)| {
                                format!("{} = {}",
                                    quote_identifier(database_kind, col),
                                    sql_editor_value_literal(&chg.new_value, chg.new_is_null, database_kind))
                            }).collect();
                            sql_statements.push(format!(
                                "UPDATE {}\nSET {}\nWHERE {}",
                                qualified_table_name, set_clauses.join(",\n    "), where_clause
                            ));
                        }
                    }
                }
            }
        } else {
            has_current_edit = false;
        }

        let palette = MacDialogPalette::from(&self.theme.colors);
        let saving = self.batch_save_saving;
        let mut should_close = false;
        let mut should_confirm = false;

        ctx.input_mut(|input| {
            if input.key_pressed(egui::Key::Escape) {
                should_close = true;
            }
        });

        // 半透明遮罩
        let screen = ctx.content_rect();
        let colors = &self.theme.colors;
        let backdrop_color = colors.dialog_backdrop;
        let mut backdrop_clicked = false;
        let overlay_response = egui::Area::new("batch-save-backdrop".into())
            .order(egui::Order::Background)
            .fixed_pos(screen.left_top())
            .show(ctx, |ui| {
                ui.allocate_response(screen.size(), egui::Sense::click());
                ui.painter().rect_filled(screen, 0.0, backdrop_color);
            });
        if overlay_response.response.clicked() {
            backdrop_clicked = true;
        }

        // Enter confirms (after first frame), disabled during saving
        if self.pending_batch_save && !saving {
            ctx.input_mut(|input| {
                if input.key_pressed(egui::Key::Enter) {
                    should_confirm = true;
                    should_close = true;
                }
            });
        }

        // Esc : saving
        if saving {
            ctx.input_mut(|input| {
                input.consume_key(egui::Modifiers::NONE, egui::Key::Escape);
            });
        }

        let total_sql = sql_statements.len();
        let card_w = 680.0;
        let header_h = 48.0;
        let footer_h = 26.0;
        let sql_h = 124.0;
        let gap_header_to_sql = 12.0;
        let gap_sql_to_footer = 18.0;
        let card_h = if saving {
            132.0
        } else {
            20.0 + header_h + gap_header_to_sql + sql_h + gap_sql_to_footer + footer_h + 20.0
        };

        egui::Area::new("batch-save-confirm".into())
            .order(egui::Order::Foreground)
            .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
            .interactable(true)
            .show(ctx, |ui| {
                apply_mac_dialog_style(ui, palette);
                let max_rect = ui.max_rect();
                let card_rect =
                    egui::Rect::from_center_size(max_rect.center(), egui::vec2(card_w, card_h));

                ui.scope_builder(egui::UiBuilder::new().max_rect(card_rect), |ui| {
                        let r = colors.radius_xxl;
                        let bg = colors.dialog_card_bg;
                        let shadow_color = colors.dialog_card_shadow;
                        ui.painter().rect_filled(
                            ui.max_rect().translate(egui::vec2(0.0, 8.0)),
                            r,
                            shadow_color,
                        );
                        ui.painter().rect_filled(ui.max_rect(), r, bg);
                        ui.painter().rect_stroke(
                            ui.max_rect(), r,
                            Stroke::new(1.0, palette.border),
                            egui::StrokeKind::Outside,
                        );

                        let inner = ui.max_rect().shrink2(egui::vec2(24.0, 20.0));
                        ui.scope_builder(egui::UiBuilder::new().max_rect(inner), |ui| {
                                ui.spacing_mut().item_spacing = egui::vec2(0.0, 10.0);

                                if saving {
                                    ui.vertical_centered(|ui| {
                                        ui.add_space(12.0);
                                        ui.spinner();
                                        ui.add_space(8.0);
                                        ui.label(
                                            RichText::new(tr!("正在保存 {} 处修改到数据库，请稍候...", cell_count))
                                                .size(self.theme.fonts.lg).color(palette.text),
                                        );
                                    });
                                } else {
                                    let mono_font = FontId::new(self.theme.fonts.mono, FontFamily::Monospace);
                                    let inner_rect = ui.max_rect();
                                    let header_rect = egui::Rect::from_min_size(
                                        inner_rect.min,
                                        egui::vec2(inner_rect.width(), header_h),
                                    );
                                    let sql_rect = egui::Rect::from_min_size(
                                        egui::pos2(inner_rect.min.x, header_rect.max.y + gap_header_to_sql),
                                        egui::vec2(inner_rect.width(), sql_h),
                                    );
                                    let footer_rect = egui::Rect::from_min_size(
                                        egui::pos2(inner_rect.min.x, inner_rect.max.y - footer_h),
                                        egui::vec2(inner_rect.width(), footer_h),
                                    );

                                    ui.scope_builder(egui::UiBuilder::new().max_rect(header_rect), |ui| {
                                        ui.spacing_mut().item_spacing = egui::vec2(0.0, 8.0);
                                        ui.horizontal(|ui| {
                                            ui.spacing_mut().item_spacing = egui::vec2(8.0, 0.0);
                                            ui.label(RichText::new("✓").size(self.theme.fonts.heading).color(colors.success));
                                            ui.label(
                                                RichText::new(tr!("确认保存"))
                                                    .size(self.theme.fonts.xl).color(palette.title).strong(),
                                            );
                                        });
                                        ui.label(
                                            RichText::new(tr!("即将执行 {} 条 SQL，修改 {} 个单元格：", total_sql, cell_count))
                                                .size(self.theme.fonts.md).color(palette.text),
                                        );
                                    });

                                    ui.scope_builder(egui::UiBuilder::new().max_rect(sql_rect), |ui| {
                                        let sql_bg = colors.dialog_sql_block_bg;
                                        egui::ScrollArea::vertical()
                                            .max_height(sql_rect.height())
                                            .show(ui, |ui| {
                                                ui.spacing_mut().item_spacing = egui::vec2(0.0, 6.0);
                                                for stmt in &sql_statements {
                                                    egui::Frame::new()
                                                        .fill(sql_bg)
                                                        .corner_radius(egui::CornerRadius::same(self.theme.colors.radius_lg as u8))
                                                        .inner_margin(egui::Margin::symmetric(10, 8))
                                                        .show(ui, |ui| {
                                                            ui.set_width(card_w - 68.0);
                                                            let job = egui::text::LayoutJob::simple(
                                                                stmt.clone(),
                                                                mono_font.clone(),
                                                                palette.text,
                                                                ui.available_width(),
                                                            );
                                                            ui.add(egui::Label::new(job).wrap());
                                                        });
                                                }
                                            });
                                    });

                                    ui.scope_builder(egui::UiBuilder::new().max_rect(footer_rect), |ui| {
                                        ui.horizontal(|ui| {
                                            ui.set_width(ui.available_width());
                                            ui.add_space(ui.available_width());
                                            ui.with_layout(
                                                egui::Layout::right_to_left(egui::Align::Center),
                                                |ui| {
                                                    ui.spacing_mut().item_spacing = egui::vec2(8.0, 0.0);
                                                    let ok_style = ButtonStyle { min_width: 44.0, min_height: 26.0, ..mini_primary_style(&self.theme.colors, self.theme.fonts.sm) };
                                                    let cancel_style = ButtonStyle { min_width: 44.0, min_height: 26.0, ..mini_subtle_style(&self.theme.colors, self.theme.fonts.sm) };

                                                    if mini_button(ui, tr!("确认"), ok_style).clicked() {
                                                        should_confirm = true;
                                                        should_close = true;
                                                    }

                                                    if mini_button(ui, tr!("取消"), cancel_style).clicked() {
                                                        should_close = true;
                                                    }
                                                },
                                            );
                                        });
                                    });
                                }
                            },
                        );
                    },
                );
            });
        if backdrop_clicked && !saving {
            should_close = true;
        }

        // On confirm: commit current edit if changed, enter saving state
        if should_confirm {
            if has_current_edit {
                if let Some(WorkspaceTab::Table(tab)) = self.tabs.get_mut(self.active_tab) {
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
                                        inserts
                                            .insert(edit.column.clone(), QueryCellValue::Null);
                                    } else {
                                        inserts.insert(
                                            edit.column.clone(),
                                            QueryCellValue::Text(edit.value),
                                        );
                                    }
                                }
                            }
                        }
                    }
                }
            }
            // 收集保存所需数据，spawn 异步执行
            let (save_data, services, runtime_handle) = self.prepare_batch_save_data();
            if let Some(save_data) = save_data {
                let (sender, receiver) = mpsc::channel();
                self.pending_batch_save_result.push(receiver);
                self.batch_save_saving = true;
                self.pending_batch_save = true;
                runtime_handle.spawn(async move {
                    let result = execute_batch_save(save_data, services).await;
                    let _ = sender.send(result);
                });
            } else {
                // 没有待保存的数据，直接关闭
                self.pending_batch_save = false;
            }
        } else if should_close {
            self.pending_batch_save = false;
            self.batch_save_error = None;
        }
    }


    pub(super) fn render_query_batch_save_confirm_dialog(&mut self, ctx: &egui::Context) {
        let colors = &self.theme.colors;
        if !self.pending_query_batch_save {
            return;
        }
        // 按行聚合生成 SQL 语句（与数据页逻辑一致）
        let mut sql_statements: Vec<String> = Vec::new();
        let mut cell_count: usize = 0;
        if let Some(WorkspaceTab::Query(tab)) = self.tabs.get(self.active_tab) {
            if let Some(ref edit_ctx) = tab.edit_context {
                let database_kind = edit_ctx.database_kind;
                let table = edit_ctx.table_ref.clone();
                let definition = edit_ctx.definition.clone();
                let rows = tab.result.as_ref().map(|r| r.rows.clone()).unwrap_or_default();
                let pk_columns: Vec<String> = definition.as_ref()
                    .map(|def| def.columns.iter().filter(|c| c.primary_key).map(|c| c.name.clone()).collect())
                    .unwrap_or_default();

                // 按行分组
                let mut changes_by_row: std::collections::BTreeMap<usize, Vec<(&String, &PendingCellChange)>> = std::collections::BTreeMap::new();
                for ((row_idx, col), change) in &edit_ctx.pending_cell_changes {
                    changes_by_row.entry(*row_idx).or_default().push((col, change));
                    cell_count += 1;
                }

                if database_kind == DatabaseKind::MongoDb {
                    for (row_index, cols) in &changes_by_row {
                        if let Some(row) = rows.get(*row_index) {
                            if let Some(match_doc) = build_mongo_row_match_doc(definition.as_ref(), row) {
                                let field_entries: Vec<String> = cols.iter().map(|(col, chg)| {
                                    let mongo_type = tab.result.as_ref()
                                        .and_then(|r| r.mongo_types.get(&(*row_index, (*col).clone()))
                                            .or_else(|| r.mongo_types.get(&(0, (*col).clone())))
                                            .copied());
                                    let value_literal = if chg.new_is_null {
                                        "null".to_string()
                                    } else {
                                        mongo_cell_literal(&QueryCellValue::Text(chg.new_value.clone()), mongo_type)
                                    };
                                    format!("{}: {}", col, value_literal)
                                }).collect();
                                sql_statements.push(format!(
                                    "db.{}.updateOne({{ {} }}, {{ $set: {{ {} }} }})",
                                    table.table, match_doc, field_entries.join(", ")
                                ));
                            }
                        }
                    }
                } else if pk_columns.len() == 1 {
                    let pk_name = &pk_columns[0];
                    let mut row_info: Vec<(String, String)> = Vec::new();
                    for (row_index, cols) in &changes_by_row {
                        if let Some(row) = rows.get(*row_index) {
                            let set_clauses: Vec<String> = cols.iter().map(|(col, chg)| {
                                format!("{} = {}",
                                    quote_identifier(database_kind, col),
                                    sql_editor_value_literal(&chg.new_value, chg.new_is_null, database_kind))
                            }).collect();
                            let pk_val = row.get(pk_name.as_str())
                                .map(|v| match v {
                                QueryCellValue::Bytes(bytes) => binary_sql_literal(bytes, database_kind),
                                _ => sql_string_literal(v.as_text().unwrap_or_default(), database_kind),
                            })
                                .unwrap_or_else(|| "NULL".to_string());
                            row_info.push((set_clauses.join(",\n    "), pk_val));
                        }
                    }
                    let mut groups: std::collections::BTreeMap<String, Vec<String>> = std::collections::BTreeMap::new();
                    for (set_sql, pk_val) in row_info {
                        groups.entry(set_sql).or_default().push(pk_val);
                    }
                    let pk_quoted = quote_identifier(database_kind, pk_name);
                    for (set_sql, pk_values) in &groups {
                        sql_statements.push(format!(
                            "UPDATE {}\nSET {}\nWHERE {} IN ({})",
                            qualified_table_name(database_kind, &table), set_sql, pk_quoted, pk_values.join(", ")
                        ));
                    }
                } else {
                    for (row_index, cols) in &changes_by_row {
                        if let Some(row) = rows.get(*row_index) {
                            if let Some(where_clause) = build_table_row_match_clause(database_kind, definition.as_ref(), row, &table) {
                                let set_clauses: Vec<String> = cols.iter().map(|(col, chg)| {
                                    format!("{} = {}",
                                        quote_identifier(database_kind, col),
                                        sql_editor_value_literal(&chg.new_value, chg.new_is_null, database_kind))
                                }).collect();
                                sql_statements.push(format!(
                                    "UPDATE {}\nSET {}\nWHERE {}",
                                    qualified_table_name(database_kind, &table), set_clauses.join(",\n    "), where_clause
                                ));
                            }
                        }
                    }
                }
            }
        }
        let total_sql = sql_statements.len();
        let palette = MacDialogPalette::from(&self.theme.colors);
        let mut should_close = false;
        let mut should_confirm = false;

        ctx.input_mut(|input| {
            if input.key_pressed(egui::Key::Escape) {
                should_close = true;
            }
        });

        let screen = ctx.content_rect();
        let backdrop_color = self.theme.colors.dialog_backdrop;
        let mut backdrop_clicked = false;
        let overlay_response = egui::Area::new("query-batch-save-backdrop".into())
            .order(egui::Order::Background)
            .fixed_pos(screen.left_top())
            .show(ctx, |ui| {
                ui.allocate_response(screen.size(), egui::Sense::click());
                ui.painter().rect_filled(screen, 0.0, backdrop_color);
            });
        if overlay_response.response.clicked() {
            backdrop_clicked = true;
        }

        if self.pending_query_batch_save {
            ctx.input_mut(|input| {
                if input.key_pressed(egui::Key::Enter) {
                    should_confirm = true;
                    should_close = true;
                }
            });
        }

        let card_w = 680.0;
        let header_h = 48.0;
        let footer_h = 26.0;
        let sql_h = 124.0;
        let gap_header_to_sql = 12.0;
        let gap_sql_to_footer = 18.0;
        let card_h = 20.0 + header_h + gap_header_to_sql + sql_h + gap_sql_to_footer + footer_h + 20.0;

        egui::Area::new("query-batch-save-confirm".into())
            .order(egui::Order::Foreground)
            .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
            .interactable(true)
            .show(ctx, |ui| {
                apply_mac_dialog_style(ui, palette);
                let max_rect = ui.max_rect();
                let card_rect =
                    egui::Rect::from_center_size(max_rect.center(), egui::vec2(card_w, card_h));

                ui.scope_builder(egui::UiBuilder::new().max_rect(card_rect), |ui| {
                    let r = colors.radius_xxl;
                    let bg = colors.dialog_card_bg;
                    let shadow_color = colors.dialog_card_shadow;
                    ui.painter().rect_filled(
                        ui.max_rect().translate(egui::vec2(0.0, 8.0)),
                        r,
                        shadow_color,
                    );
                    ui.painter().rect_filled(ui.max_rect(), r, bg);
                    ui.painter().rect_stroke(ui.max_rect(), r, Stroke::new(1.0, palette.border), egui::StrokeKind::Outside);

                    let inner = ui.max_rect().shrink2(egui::vec2(24.0, 20.0));
                    ui.scope_builder(egui::UiBuilder::new().max_rect(inner), |ui| {
                        let mono_font = FontId::new(self.theme.fonts.mono, FontFamily::Monospace);
                        let inner_rect = ui.max_rect();
                        let header_rect = egui::Rect::from_min_size(
                            inner_rect.min,
                            egui::vec2(inner_rect.width(), header_h),
                        );
                        let sql_rect = egui::Rect::from_min_size(
                            egui::pos2(inner_rect.min.x, header_rect.max.y + gap_header_to_sql),
                            egui::vec2(inner_rect.width(), sql_h),
                        );
                        let footer_rect = egui::Rect::from_min_size(
                            egui::pos2(inner_rect.min.x, inner_rect.max.y - footer_h),
                            egui::vec2(inner_rect.width(), footer_h),
                        );

                        ui.scope_builder(egui::UiBuilder::new().max_rect(header_rect), |ui| {
                            ui.spacing_mut().item_spacing = egui::vec2(0.0, 8.0);
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing = egui::vec2(8.0, 0.0);
                                ui.label(RichText::new("✓").size(self.theme.fonts.heading).color(colors.success));
                                ui.label(
                                    RichText::new(tr!("确认保存"))
                                        .size(self.theme.fonts.xl).color(palette.title).strong(),
                                );
                            });
                            ui.label(
                                RichText::new(tr!("即将执行 {} 条 SQL，修改 {} 个单元格：", total_sql, cell_count))
                                    .size(self.theme.fonts.md).color(palette.text),
                            );
                        });

                        ui.scope_builder(egui::UiBuilder::new().max_rect(sql_rect), |ui| {
                            let sql_bg = self.theme.colors.dialog_sql_block_bg;
                            egui::ScrollArea::vertical()
                                .max_height(sql_rect.height())
                                .show(ui, |ui| {
                                    ui.spacing_mut().item_spacing = egui::vec2(0.0, 6.0);
                                    for stmt in &sql_statements {
                                        egui::Frame::new()
                                            .fill(sql_bg)
                                            .corner_radius(egui::CornerRadius::same(self.theme.colors.radius_lg as u8))
                                            .inner_margin(egui::Margin::symmetric(10, 8))
                                            .show(ui, |ui| {
                                                ui.set_width(card_w - 68.0);
                                                let job = egui::text::LayoutJob::simple(
                                                    stmt.clone(),
                                                    mono_font.clone(),
                                                    palette.text,
                                                    ui.available_width(),
                                                );
                                                ui.add(egui::Label::new(job).wrap());
                                            });
                                    }
                                });
                        });

                        ui.scope_builder(egui::UiBuilder::new().max_rect(footer_rect), |ui| {
                            ui.horizontal(|ui| {
                                ui.set_width(ui.available_width());
                                ui.add_space(ui.available_width());
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        ui.spacing_mut().item_spacing = egui::vec2(8.0, 0.0);
                                        let ok_style = ButtonStyle { min_width: 44.0, min_height: 26.0, ..mini_primary_style(&self.theme.colors, self.theme.fonts.sm) };
                                        let cancel_style = ButtonStyle { min_width: 44.0, min_height: 26.0, ..mini_subtle_style(&self.theme.colors, self.theme.fonts.sm) };

                                        if mini_button(ui, tr!("执行"), ok_style).clicked() {
                                            should_confirm = true;
                                            should_close = true;
                                        }

                                        if mini_button(ui, tr!("取消"), cancel_style).clicked() {
                                            should_close = true;
                                        }
                                    },
                                );
                            });
                        });
                    });
                });
            });
        if backdrop_clicked {
            should_close = true;
        }

        if should_confirm {
            self.save_query_tab_cell_changes();
            self.pending_query_batch_save = false;
        } else if should_close {
            self.pending_query_batch_save = false;
        }
    }

    pub(super) fn render_ddl_input_dialog(&mut self, ctx: &egui::Context) {
        let colors = &self.theme.colors;
        let (is_create_db, db_kind, dialog_title, dialog_placeholder, dialog_second_placeholder, dialog_confirm_on_enter, _dialog_action) = {
            let Some(ref dialog) = self.ddl_input_dialog else { return };
            let is_create_db = matches!(dialog.action, DdlAction::CreateDatabase { .. });
            let connection_id = match &dialog.action {
                DdlAction::CreateDatabase { connection_id } => Some(connection_id.clone()),
                _ => None,
            };
            let db_kind = connection_id
                .as_ref()
                .map(|cid| self.database_kind_for_connection(cid))
                .unwrap_or(DatabaseKind::MySql);
            (is_create_db, db_kind, dialog.title.clone(), dialog.placeholder.clone(), dialog.second_placeholder.clone(), dialog.confirm_on_enter, dialog.action.clone())
        };
        let palette = MacDialogPalette::from(&self.theme.colors);
        let _is_dark = ctx.style().visuals.dark_mode;
        let mut should_close = false;
        let mut should_confirm = false;

        ctx.input_mut(|input| {
            if input.key_pressed(egui::Key::Escape) { should_close = true; }
        });
        if dialog_confirm_on_enter {
            ctx.input_mut(|input| {
                if input.key_pressed(egui::Key::Enter) { should_confirm = true; should_close = true; }
            });
        }

        let screen = ctx.content_rect();
        let backdrop_color = self.theme.colors.dialog_backdrop;
        let mut backdrop_clicked = false;
        let overlay = egui::Area::new("ddl-input-backdrop".into())
            .order(egui::Order::Background)
            .fixed_pos(screen.left_top())
            .show(ctx, |ui| {
                ui.allocate_response(screen.size(), egui::Sense::click());
                ui.painter().rect_filled(screen, 0.0, backdrop_color);
            });
        if overlay.response.clicked() { backdrop_clicked = true; }

        let title = dialog_title;
        let placeholder = dialog_placeholder;
        let mut value = self.ddl_input_dialog.as_ref().map(|d| d.value.clone()).unwrap_or_default();
        let mut charset = self.ddl_input_dialog.as_ref().map(|d| d.charset.clone()).unwrap_or_default();
        let mut collation = self.ddl_input_dialog.as_ref().map(|d| d.collation.clone()).unwrap_or_default();
        let mut second_value = self.ddl_input_dialog.as_ref().map(|d| d.second_value.clone()).unwrap_or_default();

        egui::Area::new("ddl-input-dialog".into())
            .order(egui::Order::Foreground)
            .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
            .interactable(true)
            .show(ctx, |ui| {
                apply_mac_dialog_style(ui, palette);
                let show_charset = is_create_db && matches!(db_kind, DatabaseKind::MySql | DatabaseKind::Postgres);
                let is_mongo_create = is_create_db && db_kind == DatabaseKind::MongoDb;
                let card_w = if show_charset { 500.0 } else { 360.0 };
                let header_h = 30.0;
                let form_h = 30.0;
                let grid_h = if show_charset { 74.0 } else if is_mongo_create { 42.0 } else { 0.0 };
                let footer_h = 26.0;
                let card_h = 20.0 + header_h + 12.0 + form_h + 12.0 + grid_h + 12.0 + footer_h + 20.0;
                let card_rect = egui::Rect::from_center_size(ui.max_rect().center(), egui::vec2(card_w, card_h));
                ui.scope_builder(egui::UiBuilder::new().max_rect(card_rect), |ui| {
                    let r = colors.radius_xl;
                    let bg = colors.dialog_card_bg;
                    let shadow_color = colors.dialog_card_shadow;
                    ui.painter().rect_filled(ui.max_rect().translate(egui::vec2(0.0, 8.0)), r, shadow_color);
                    ui.painter().rect_filled(ui.max_rect(), r, bg);
                    ui.painter().rect_stroke(ui.max_rect(), r, Stroke::new(1.0, palette.border), egui::StrokeKind::Outside);

                    let inner = ui.max_rect().shrink2(egui::vec2(24.0, 20.0));
                    ui.scope_builder(egui::UiBuilder::new().max_rect(inner), |ui| {
                        let inner_rect = ui.max_rect();
                        let header_rect = egui::Rect::from_min_size(
                            inner_rect.min,
                            egui::vec2(inner_rect.width(), header_h),
                        );
                        let form_rect = egui::Rect::from_min_size(
                            egui::pos2(inner_rect.min.x, header_rect.max.y + 12.0),
                            egui::vec2(inner_rect.width(), form_h),
                        );
                        let grid_rect = egui::Rect::from_min_size(
                            egui::pos2(inner_rect.min.x, form_rect.max.y + 12.0),
                            egui::vec2(inner_rect.width(), grid_h),
                        );
                        let footer_rect = egui::Rect::from_min_size(
                            egui::pos2(inner_rect.min.x, inner_rect.max.y - footer_h),
                            egui::vec2(inner_rect.width(), footer_h),
                        );

                        // 表单控件用更小的圆角（与其它弹窗一致）
                        let small_radius = egui::CornerRadius::same(4);
                        ui.style_mut().visuals.widgets.inactive.corner_radius = small_radius;
                        ui.style_mut().visuals.widgets.hovered.corner_radius = small_radius;
                        ui.style_mut().visuals.widgets.active.corner_radius = small_radius;
                        ui.style_mut().visuals.widgets.open.corner_radius = small_radius;

                        ui.scope_builder(egui::UiBuilder::new().max_rect(header_rect), |ui| {
                            ui.label(RichText::new(&title).size(self.theme.fonts.xl).color(palette.title).strong());
                        });

                        ui.scope_builder(egui::UiBuilder::new().max_rect(form_rect), |ui| {
                            ui.spacing_mut().item_spacing = egui::vec2(0.0, 12.0);
                            let resp = ui.add_sized(
                                [ui.available_width(), 30.0],
                                TextEdit::singleline(&mut value)
                                    .hint_text(RichText::new(&placeholder).color(ui.visuals().weak_text_color()))
                                    .font(FontId::new(self.theme.fonts.md, FontFamily::Proportional))
                                    .margin(egui::Margin::symmetric(10, 4))
                                    .vertical_align(egui::Align::Center),
                            );
                            // 首帧聚焦输入框
                            if !dialog_confirm_on_enter { resp.request_focus(); }
                            if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                                should_confirm = true;
                                should_close = true;
                            }
                        });
                        // 新建数据库时显示字符集/排序规则下拉
                        if show_charset {
                            ui.scope_builder(egui::UiBuilder::new().max_rect(grid_rect), |ui| {
                                let charset_items: &[&str] = match db_kind {
                                    DatabaseKind::MySql => &[
                                        "armscii8", "ascii", "big5", "binary", "cp1250", "cp1251", "cp1256",
                                        "cp1257", "cp850", "cp852", "cp866", "cp932", "dec8", "eucjpms",
                                        "euckr", "gb18030", "gb2312", "gbk", "geostd8", "greek", "hebrew",
                                        "hp8", "keybcs2", "koi8r", "koi8u", "latin1", "latin2", "latin5",
                                        "latin7", "macce", "macroman", "sjis", "swe7", "tis620", "ucs2",
                                        "ujis", "utf16", "utf16le", "utf32", "utf8", "utf8mb4",
                                    ],
                                    DatabaseKind::Postgres => &[
                                        "BIG5", "EUC_CN", "EUC_JP", "EUC_JIS_2004", "EUC_KR", "EUC_TW",
                                        "GB18030", "GBK", "ISO_8859_5", "ISO_8859_6", "ISO_8859_7",
                                        "ISO_8859_8", "JOHAB", "KOI8R", "KOI8U", "LATIN1", "LATIN2",
                                        "LATIN3", "LATIN4", "LATIN5", "LATIN6", "LATIN7", "LATIN8",
                                        "LATIN9", "LATIN10", "MULE_INTERNAL", "SJIS", "SHIFT_JIS_2004",
                                        "SQL_ASCII", "UHC", "UTF8", "WIN866", "WIN874", "WIN1250",
                                        "WIN1251", "WIN1252", "WIN1253", "WIN1254", "WIN1255", "WIN1256",
                                        "WIN1257", "WIN1258",
                                    ],
                                    DatabaseKind::MongoDb => &[],
                                    DatabaseKind::Sqlite => &[],
                                };
                                let charset_combo_id = egui::Id::new("ddl-charset-dropdown");
                                let collation_combo_id = egui::Id::new("ddl-collation-dropdown");
                                // 打开一个下拉时关闭另一个
                                let charset_open = ui.data_mut(|d| d.get_temp::<bool>(charset_combo_id).unwrap_or(false));
                                let collation_open = ui.data_mut(|d| d.get_temp::<bool>(collation_combo_id).unwrap_or(false));
                                if charset_open && collation_open {
                                    ui.data_mut(|d| d.insert_temp(collation_combo_id, false));
                                }
                                let charset_sel_items: Vec<(&str, bool)> = charset_items
                                    .iter()
                                    .map(|&c| (c, charset == c))
                                    .collect();
                                // 使用 Grid 对齐标签和下拉
                                egui::Grid::new("ddl-charset-collation-grid")
                                    .num_columns(2)
                                    .spacing([16.0, 14.0])
                                    .min_col_width(56.0)
                                    .show(ui, |ui| {
                                        // 字符集行
                                        ui.label(RichText::new(tr!("字符集")).size(self.theme.fonts.lg).color(palette.text));
                                        if let Some(sel) = toolbar_dropdown_sized(
                                            ui,
                                            charset_combo_id,
                                            &charset,
                                            380.0,
                                            &charset_sel_items,
                                            30.0,
                                            4.0,
                                        ) {
                                            charset = charset_items[sel].to_string();
                                            collation = String::new();
                                        }
                                        ui.end_row();
                                        // 排序规则行（根据字符集联动）
                                        ui.label(RichText::new(tr!("排序规则")).size(self.theme.fonts.lg).color(palette.text));
                                        let collation_choices: Vec<&str> = match db_kind {
                                            DatabaseKind::MySql => get_mysql_collations(&charset),
                                            DatabaseKind::Postgres => get_pg_collations(&charset),
                                            DatabaseKind::MongoDb => Vec::new(),
                                            DatabaseKind::Sqlite => Vec::new(),
                                        };
                                        let collation_display = if collation.is_empty() {
                                            tr!("（默认）").to_string()
                                        } else {
                                            collation.clone()
                                        };
                                        let mut collation_sel_items: Vec<(&str, bool)> = vec![
                                            (tr!("（默认）"), collation.is_empty()),
                                        ];
                                        for &c in &collation_choices {
                                            collation_sel_items.push((c, collation == c));
                                        }
                                        if let Some(sel) = toolbar_dropdown_sized(
                                            ui,
                                            collation_combo_id,
                                            &collation_display,
                                            380.0,
                                            &collation_sel_items,
                                            30.0,
                                            4.0,
                                        ) {
                                            if sel == 0 {
                                                collation = String::new();
                                            } else if let Some(&item) = collation_choices.get(sel - 1) {
                                                collation = item.to_string();
                                            }
                                        }
                                        ui.end_row();
                                    });
                            });
                        }
                        if is_mongo_create && !dialog_second_placeholder.is_empty() {
                            ui.scope_builder(egui::UiBuilder::new().max_rect(grid_rect), |ui| {
                                let resp = ui.add_sized(
                                    [ui.available_width(), 30.0],
                                    TextEdit::singleline(&mut second_value)
                                        .hint_text(RichText::new(&dialog_second_placeholder).color(ui.visuals().weak_text_color()))
                                        .font(FontId::new(self.theme.fonts.md, FontFamily::Proportional))
                                        .margin(egui::Margin::symmetric(10, 4))
                                        .vertical_align(egui::Align::Center),
                                );
                                if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                                    should_confirm = true;
                                    should_close = true;
                                }
                            });
                        }
                        // 底部操作按钮
                        ui.scope_builder(egui::UiBuilder::new().max_rect(footer_rect), |ui| {
                            ui.horizontal(|ui| {
                                ui.set_width(ui.available_width());
                                ui.add_space(ui.available_width());
                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    ui.spacing_mut().item_spacing = egui::vec2(8.0, 0.0);
                                    let ok_style = ButtonStyle { min_width: 44.0, min_height: 26.0, ..mini_primary_style(&self.theme.colors, self.theme.fonts.sm) };
                                    let cancel_style = ButtonStyle { min_width: 44.0, min_height: 26.0, ..mini_subtle_style(&self.theme.colors, self.theme.fonts.sm) };
                                    if mini_button(ui, tr!("确定"), ok_style).clicked() { should_confirm = true; should_close = true; }
                                    if mini_button(ui, tr!("取消"), cancel_style).clicked() { should_close = true; }
                                });
                            });
                        });
                    });
                });
            });

        if backdrop_clicked { should_close = true; }
        if let Some(ref mut d) = self.ddl_input_dialog { d.confirm_on_enter = true; d.value = value; d.charset = charset; d.collation = collation; d.second_value = second_value; }

        if should_confirm {
            if let Some(dialog) = self.ddl_input_dialog.take() {
                let trimmed = dialog.value.trim().to_string();
                let second = dialog.second_value.trim().to_string();
                if !trimmed.is_empty() && (dialog.second_placeholder.is_empty() || !second.is_empty()) {
                    self.spawn_ddl_action(dialog.action, trimmed, dialog.charset, dialog.collation, second);
                }
            }
        } else if should_close {
            self.ddl_input_dialog = None;
        }
    }

    pub(super) fn render_config_passphrase_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut dialog) = self.config_passphrase_dialog.take() else { return; };
        let palette = MacDialogPalette::from(&self.theme.colors);
        let title = match dialog.mode {
            ConfigPassphraseMode::Export => tr!("导出配置"),
            ConfigPassphraseMode::Import => tr!("导入配置"),
        };
        let hint = match dialog.mode {
            ConfigPassphraseMode::Export => tr!("设置导出密码，用于加密连接口令（至少 1 位）"),
            ConfigPassphraseMode::Import => tr!("输入导出时设置的密码（文件未加密可留空）"),
        };
        let mut confirm = false;
        let mut cancel = false;
        ctx.input_mut(|input| {
            if input.key_pressed(egui::Key::Escape) {
                cancel = true;
            }
        });
        if ctx.input(|input| input.key_pressed(egui::Key::Enter)) {
            confirm = true;
        }
        egui::Window::new("config-passphrase-window")
            .title_bar(false)
            .collapsible(false)
            .resizable(false)
            .movable(false)
            .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
            .fixed_size([420.0, 210.0])
            .frame(
                egui::Frame::new()
                    .fill(palette.window_bg)
                    .stroke(Stroke::new(1.0, palette.border))
                    .corner_radius(self.theme.colors.radius_xxl)
                    .inner_margin(egui::Margin::symmetric(20, 16)),
            )
            .show(ctx, |ui| {
                ui.scope(|ui| {
                    apply_mac_dialog_style(ui, palette);
                    ui.set_width(380.0);
                    ui.label(RichText::new(title).size(self.theme.fonts.heading).strong().color(palette.title));
                    ui.add_space(12.0);
                    ui.label(RichText::new(hint).size(self.theme.fonts.base).color(palette.subtitle));
                    ui.add_space(10.0);
                    ui.add_sized(
                        [380.0, 30.0],
                        TextEdit::singleline(&mut dialog.passphrase)
                            .password(true)
                            .margin(egui::Margin::symmetric(10, 4))
                            .vertical_align(egui::Align::Center),
                    );
                    ui.add_space(16.0);
                    ui.horizontal(|ui| {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if mini_button(ui, tr!("确定"), mini_primary_style(&self.theme.colors, self.theme.fonts.sm)).clicked() {
                                confirm = true;
                            }
                            ui.add_space(8.0);
                            if mini_button(ui, tr!("取消"), mini_subtle_style(&self.theme.colors, self.theme.fonts.sm)).clicked() {
                                cancel = true;
                            }
                        });
                    });
                });
            });
        if cancel {
            return;
        }
        if confirm {
            match dialog.mode {
                ConfigPassphraseMode::Export => {
                    if dialog.passphrase.trim().is_empty() {
                        self.config_passphrase_dialog = Some(dialog);
                        self.status_message = tr!("导出密码不能为空").into();
                        self.status_level = StatusLevel::Error;
                        return;
                    }
                    match self.services.export_config(&dialog.path, &dialog.passphrase) {
                        Ok(()) => {
                            self.status_message = tr!("已导出配置到 {}（密码已加密）", dialog.path.display());
                            self.status_level = StatusLevel::Success;
                        }
                        Err(error) => {
                            self.status_message = tr!("导出配置失败: {}", error);
                            self.status_level = StatusLevel::Error;
                        }
                    }
                }
                ConfigPassphraseMode::Import => {
                    match self.services.import_config(&dialog.path, &dialog.passphrase) {
                        Ok(result) => {
                            self.refresh_connections();
                            self.status_message = import_result_message(&result);
                            self.status_level = StatusLevel::Success;
                        }
                        Err(error) => {
                            self.status_message = tr!("导入失败: {}", error);
                            self.status_level = StatusLevel::Error;
                        }
                    }
                }
            }
        } else {
            self.config_passphrase_dialog = Some(dialog);
        }
    }

    pub(super) fn render_ddl_delete_dialog(&mut self, ctx: &egui::Context) {
        let colors = &self.theme.colors;
        let Some(ref pending) = self.ddl_pending_delete else { return };
        let palette = MacDialogPalette::from(&self.theme.colors);
        let _is_dark = ctx.style().visuals.dark_mode;
        let mut should_close = false;
        let mut should_confirm = false;

        ctx.input_mut(|input| {
            if input.key_pressed(egui::Key::Escape) { should_close = true; }
        });
        if pending.confirm_on_enter {
            ctx.input_mut(|input| {
                if input.key_pressed(egui::Key::Enter) { should_confirm = true; should_close = true; }
            });
        }

        let screen = ctx.content_rect();
        let backdrop_color = self.theme.colors.dialog_backdrop;
        let mut backdrop_clicked = false;
        let overlay = egui::Area::new("ddl-delete-backdrop".into())
            .order(egui::Order::Background)
            .fixed_pos(screen.left_top())
            .show(ctx, |ui| {
                ui.allocate_response(screen.size(), egui::Sense::click());
                ui.painter().rect_filled(screen, 0.0, backdrop_color);
            });
        if overlay.response.clicked() { backdrop_clicked = true; }

        let title = pending.title.clone();
        let name = pending.name.clone();

        egui::Area::new("ddl-delete-dialog".into())
            .order(egui::Order::Foreground)
            .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
            .interactable(true)
            .show(ctx, |ui| {
                apply_mac_dialog_style(ui, palette);
                let card_w = 348.0;
                let header_h = 74.0;
                let footer_h = 26.0;
                let card_h = 20.0 + header_h + 10.0 + footer_h + 20.0;
                let card_rect = egui::Rect::from_center_size(ui.max_rect().center(), egui::vec2(card_w, card_h));
                ui.scope_builder(egui::UiBuilder::new().max_rect(card_rect), |ui| {
                    let r = colors.radius_xxl;
                    let bg = colors.dialog_card_bg;
                    let shadow_color = colors.dialog_card_shadow;
                    ui.painter().rect_filled(ui.max_rect().translate(egui::vec2(0.0, 8.0)), r, shadow_color);
                    ui.painter().rect_filled(ui.max_rect(), r, bg);
                    ui.painter().rect_stroke(ui.max_rect(), r, Stroke::new(1.0, palette.border), egui::StrokeKind::Outside);

                    let inner = ui.max_rect().shrink2(egui::vec2(24.0, 20.0));
                    ui.scope_builder(egui::UiBuilder::new().max_rect(inner), |ui| {
                        let inner_rect = ui.max_rect();
                        let header_rect = egui::Rect::from_min_size(
                            inner_rect.min,
                            egui::vec2(inner_rect.width(), header_h),
                        );
                        let footer_rect = egui::Rect::from_min_size(
                            egui::pos2(inner_rect.min.x, inner_rect.max.y - footer_h),
                            egui::vec2(inner_rect.width(), footer_h),
                        );

                        ui.scope_builder(egui::UiBuilder::new().max_rect(header_rect), |ui| {
                            ui.spacing_mut().item_spacing = egui::vec2(0.0, 10.0);
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing = egui::vec2(8.0, 0.0);
                                ui.label(RichText::new("⚠").size(self.theme.fonts.heading).color(colors.warning_icon));
                                ui.label(RichText::new(&title).size(self.theme.fonts.xl).color(palette.title).strong());
                            });
                            if pending.batch_count > 1 {
                                if pending.is_truncate {
                                    ui.label(RichText::new(tr!("确认要清空 {} 个表吗？此操作不可撤销。", pending.batch_count)).size(self.theme.fonts.md).color(palette.text));
                                } else {
                                    ui.label(RichText::new(tr!("确认要删除 {} 个表吗？此操作不可撤销。", pending.batch_count)).size(self.theme.fonts.md).color(palette.text));
                                }
                            } else if pending.is_truncate {
                                ui.label(RichText::new(tr!("确认要清空「{}」吗？此操作不可撤销。", name)).size(self.theme.fonts.md).color(palette.text));
                            } else {
                                ui.label(RichText::new(tr!("确认要删除「{}」吗？此操作不可撤销。", name)).size(self.theme.fonts.md).color(palette.text));
                            }
                        });

                        ui.scope_builder(egui::UiBuilder::new().max_rect(footer_rect), |ui| {
                            ui.horizontal(|ui| {
                                ui.set_width(ui.available_width());
                                ui.add_space(ui.available_width());
                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    ui.spacing_mut().item_spacing = egui::vec2(8.0, 0.0);
                                    let btn_label = if pending.is_truncate { tr!("清空") } else { tr!("删除") };
                                    let danger_style = ButtonStyle { min_width: 44.0, min_height: 26.0, ..mini_danger_style(&self.theme.colors, self.theme.fonts.sm) };
                                    let subtle_style = ButtonStyle { min_width: 44.0, min_height: 26.0, ..mini_subtle_style(&self.theme.colors, self.theme.fonts.sm) };
                                    if mini_button(ui, btn_label, danger_style).clicked() {
                                        should_confirm = true;
                                        should_close = true;
                                    }
                                    if mini_button(ui, tr!("取消"), subtle_style).clicked() {
                                        should_close = true;
                                    }
                                });
                            });
                        });
                    });
                });
            });

        if backdrop_clicked { should_close = true; }
        if let Some(ref mut p) = self.ddl_pending_delete { p.confirm_on_enter = true; }

        if should_confirm {
            if let Some(pending) = self.ddl_pending_delete.take() {
                if pending.batch_count > 1 {
                    // 批量操作：为每个表名创建独立的 DDL action
                    let action = &pending.action;
                    for name in &pending.names {
                        let item_action = match action {
                            DdlAction::TruncateTable { connection_id, database, schema, kind, .. } => {
                                DdlAction::TruncateTable {
                                    connection_id: connection_id.clone(),
                                    database: database.clone(),
                                    schema: schema.clone(),
                                    name: name.clone(),
                                    kind: *kind,
                                }
                            }
                            DdlAction::DropTable { connection_id, database, schema, is_view, kind, .. } => {
                                DdlAction::DropTable {
                                    connection_id: connection_id.clone(),
                                    database: database.clone(),
                                    schema: schema.clone(),
                                    name: name.clone(),
                                    is_view: *is_view,
                                    kind: *kind,
                                }
                            }
                            _ => continue,
                        };
                        self.spawn_ddl_action(item_action, String::new(), String::new(), String::new(), String::new());
                    }
                    // 清空选中状态
                    if let Some(WorkspaceTab::TableSummary(tab)) = self.tabs.get_mut(self.active_tab) {
                        tab.selected_indices.clear();
                    }
                } else {
                    self.spawn_ddl_action(pending.action, String::new(), String::new(), String::new(), String::new());
                }
            }
        } else if should_close {
            self.ddl_pending_delete = None;
        }
    }


    pub(super) fn render_delete_connection_dialog(&mut self, ctx: &egui::Context) {
        let colors = &self.theme.colors;
        let Some((ref conn_id, confirm_on_enter)) = self.pending_delete_connection else { return };
        let conn_name = self.connection_name(conn_id);
        let conn_id = conn_id.clone();
        let palette = MacDialogPalette::from(&self.theme.colors);
        let _is_dark = ctx.style().visuals.dark_mode;
        let mut should_close = false;
        let mut should_confirm = false;

        ctx.input_mut(|input| {
            if input.key_pressed(egui::Key::Escape) { should_close = true; }
        });
        if confirm_on_enter {
            ctx.input_mut(|input| {
                if input.key_pressed(egui::Key::Enter) { should_confirm = true; should_close = true; }
            });
        }

        let screen = ctx.content_rect();
        let backdrop_color = self.theme.colors.dialog_backdrop;
        let mut backdrop_clicked = false;
        let overlay = egui::Area::new("delete-conn-backdrop".into())
            .order(egui::Order::Background)
            .fixed_pos(screen.left_top())
            .show(ctx, |ui| {
                ui.allocate_response(screen.size(), egui::Sense::click());
                ui.painter().rect_filled(screen, 0.0, backdrop_color);
            });
        if overlay.response.clicked() { backdrop_clicked = true; }

        egui::Area::new("delete-conn-dialog".into())
            .order(egui::Order::Foreground)
            .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
            .interactable(true)
            .show(ctx, |ui| {
                apply_mac_dialog_style(ui, palette);
                let card_w = 348.0;
                let header_h = 74.0;
                let footer_h = 26.0;
                let card_h = 20.0 + header_h + 10.0 + footer_h + 20.0;
                let card_rect = egui::Rect::from_center_size(ui.max_rect().center(), egui::vec2(card_w, card_h));
                ui.scope_builder(egui::UiBuilder::new().max_rect(card_rect), |ui| {
                    let r = colors.radius_xxl;
                    let bg = colors.dialog_card_bg;
                    let shadow_color = colors.dialog_card_shadow;
                    ui.painter().rect_filled(ui.max_rect().translate(egui::vec2(0.0, 8.0)), r, shadow_color);
                    ui.painter().rect_filled(ui.max_rect(), r, bg);
                    ui.painter().rect_stroke(ui.max_rect(), r, Stroke::new(1.0, palette.border), egui::StrokeKind::Outside);

                    let inner = ui.max_rect().shrink2(egui::vec2(24.0, 20.0));
                    ui.scope_builder(egui::UiBuilder::new().max_rect(inner), |ui| {
                        let inner_rect = ui.max_rect();
                        let header_rect = egui::Rect::from_min_size(
                            inner_rect.min,
                            egui::vec2(inner_rect.width(), header_h),
                        );
                        let footer_rect = egui::Rect::from_min_size(
                            egui::pos2(inner_rect.min.x, inner_rect.max.y - footer_h),
                            egui::vec2(inner_rect.width(), footer_h),
                        );

                        ui.scope_builder(egui::UiBuilder::new().max_rect(header_rect), |ui| {
                            ui.spacing_mut().item_spacing = egui::vec2(0.0, 10.0);
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing = egui::vec2(8.0, 0.0);
                                ui.label(RichText::new("⚠").size(self.theme.fonts.heading).color(colors.warning_icon));
                                ui.label(RichText::new(tr!("删除连接")).size(self.theme.fonts.xl).color(palette.title).strong());
                            });
                            ui.label(RichText::new(tr!("确认要删除「{}」吗？此操作不可撤销。", conn_name)).size(self.theme.fonts.md).color(palette.text));
                        });

                        ui.scope_builder(egui::UiBuilder::new().max_rect(footer_rect), |ui| {
                            ui.horizontal(|ui| {
                                ui.set_width(ui.available_width());
                                ui.add_space(ui.available_width());
                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    ui.spacing_mut().item_spacing = egui::vec2(8.0, 0.0);
                                    let danger_style = ButtonStyle { min_width: 44.0, min_height: 26.0, ..mini_danger_style(&self.theme.colors, self.theme.fonts.sm) };
                                    let subtle_style = ButtonStyle { min_width: 44.0, min_height: 26.0, ..mini_subtle_style(&self.theme.colors, self.theme.fonts.sm) };
                                    if mini_button(ui, tr!("删除"), danger_style).clicked() {
                                        should_confirm = true;
                                        should_close = true;
                                    }
                                    if mini_button(ui, tr!("取消"), subtle_style).clicked() {
                                        should_close = true;
                                    }
                                });
                            });
                        });
                    });
                });
            });

        if backdrop_clicked { should_close = true; }
        if let Some(ref mut p) = self.pending_delete_connection { p.1 = true; }

        if should_confirm {
            self.pending_delete_connection = None;
            self.disconnect_connection(&conn_id);
            if let Err(e) = self.services.delete_connection(&conn_id) {
                self.status_message = tr!("删除连接失败: {}", e);
                self.status_level = StatusLevel::Error;
            } else {
                self.refresh_connections();
                self.status_message = tr!("连接已删除").into();
            }
        } else if should_close {
            self.pending_delete_connection = None;
        }
    }

    pub(super) fn render_saved_query_dialog(&mut self, ctx: &egui::Context) {
        let Some(dialog) = self.pending_saved_query_dialog.as_mut() else {
            return;
        };
        let palette = MacDialogPalette::from(&self.theme.colors);
        let mut should_close = false;
        let mut confirmed = false;

        // Dismiss on Escape
        ctx.input_mut(|input| {
            if input.key_pressed(egui::Key::Escape) {
                should_close = true;
            }
        });

        let dialog_title = match dialog.mode {
            SavedQueryDialogMode::Save => tr!("保存查询"),
            SavedQueryDialogMode::Update { .. } => tr!("更新查询"),
            SavedQueryDialogMode::Rename { .. } => tr!("重命名查询"),
        };
        let button_label = match dialog.mode {
            SavedQueryDialogMode::Save => tr!("保存"),
            SavedQueryDialogMode::Update { .. } => tr!("更新"),
            SavedQueryDialogMode::Rename { .. } => tr!("重命名"),
        };
        let connection_id = dialog.connection_id.clone();
        let mode = dialog.mode.clone();

        egui::Window::new(dialog_title)
            .collapsible(false)
            .resizable(false)
            .movable(false)
            .title_bar(false)
            .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
            .default_width(400.0)
            .min_width(400.0)
            .frame(
                egui::Frame::new()
                    .fill(palette.window_bg)
                    .stroke(Stroke::new(1.0, palette.border))
                    .corner_radius(self.theme.colors.radius_xxl)
                    .inner_margin(egui::Margin::symmetric(22, 20)),
            )
            .open(&mut true)
            .show(ctx, |ui| {
                ui.scope(|ui| {
                    apply_mac_dialog_style(ui, palette);
                    // 与其它弹窗一致：表单控件用更小的圆角
                    let small_radius = egui::CornerRadius::same(4);
                    ui.style_mut().visuals.widgets.inactive.corner_radius = small_radius;
                    ui.style_mut().visuals.widgets.hovered.corner_radius = small_radius;
                    ui.style_mut().visuals.widgets.active.corner_radius = small_radius;
                    ui.style_mut().visuals.widgets.open.corner_radius = small_radius;
                    ui.set_width(400.0);
                    ui.spacing_mut().item_spacing = egui::vec2(14.0, 12.0);

                    ui.horizontal(|ui| {
                        ui.label(RichText::new(dialog_title).size(self.theme.fonts.heading).strong().color(palette.title));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if mini_button(ui, tr!("关闭"), mini_hide_style(&self.theme.colors, self.theme.fonts.sm)).clicked() {
                                should_close = true;
                            }
                        });
                    });
                    ui.add_space(10.0);

                    // 一级节点：连接名
                    ui.horizontal(|ui| {
                        ui.add_space(2.0);
                        ui.label(RichText::new(dialog.connection_name.clone()).size(self.theme.fonts.md).color(palette.weak_text));
                    });
                    // 二级节点：数据库名（若存在）
                    if let Some(ref db) = dialog.database {
                        if !db.trim().is_empty() {
                            ui.horizontal(|ui| {
                                ui.add_space(20.0);
                                ui.label(RichText::new(db).size(self.theme.fonts.md).color(palette.weak_text));
                            });
                        }
                    }
                    ui.add_space(10.0);

                    let input_response = ui.add_sized(
                        [ui.available_width(), 30.0],
                        egui::TextEdit::singleline(&mut dialog.title_input)
                            .hint_text(RichText::new(tr!("输入查询名称")).color(ui.visuals().weak_text_color()))
                            .font(FontId::new(self.theme.fonts.md, FontFamily::Proportional))
                            .margin(egui::Margin::symmetric(10, 4))
                            .vertical_align(egui::Align::Center),
                    );
                    input_response.request_focus();

                    ui.add_space(12.0);

                    ui.horizontal(|ui| {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if mini_button(ui, button_label, mini_primary_style(&self.theme.colors, self.theme.fonts.sm)).clicked() {
                                confirmed = true;
                                should_close = true;
                            }
                            ui.add_space(8.0);
                            if mini_button(ui, tr!("取消"), mini_subtle_style(&self.theme.colors, self.theme.fonts.sm)).clicked() {
                                should_close = true;
                            }
                        });
                    });

                    if ui.input(|input| input.key_pressed(egui::Key::Enter)) {
                        confirmed = true;
                        should_close = true;
                    }
                });
            });

        // Clone title before dropping the mutable borrow
        let confirmed_title = dialog.title_input.trim().to_string();
        if should_close {
            self.pending_saved_query_dialog = None;
        }

        if confirmed {
            if confirmed_title.is_empty() {
                self.status_message = tr!("查询名称不能为空").into();
                if let Some(WorkspaceTab::Query(tab)) = self.tabs.get_mut(self.active_tab) {
                    tab.messages.push(tr!("保存失败：查询名称不能为空").into());
                    tab.active_bottom_tab = QueryBottomTab::Messages;
                }
            } else {
                match mode {
                    SavedQueryDialogMode::Save => {
                        self.save_active_query(&connection_id, &confirmed_title);
                    }
                    SavedQueryDialogMode::Update { .. } => {
                        self.save_active_query(&connection_id, &confirmed_title);
                    }
                    SavedQueryDialogMode::Rename { entry_id } => {
                        self.rename_saved_query(&entry_id, &connection_id, &confirmed_title);
                    }
                }
            }
        }
    }


    pub(super) fn render_shortcuts_dialog(&mut self, ctx: &egui::Context) {
        if !self.is_shortcuts_open {
            return;
        }
        let mut open = self.is_shortcuts_open;
        egui::Window::new(tr!("快捷键速查表"))
            .open(&mut open)
            .resizable(true)
            .default_width(420.0)
            .show(ctx, |ui| {
                egui::Grid::new("shortcuts_grid")
                    .num_columns(2)
                    .spacing([20.0, 6.0])
                    .striped(true)
                    .show(ui, |ui| {
                        let shortcuts: Vec<(String, &str)> = vec![
                            (format!("{}+D", MOD_KEY), tr!("新建查询")),
                            (format!("{}+Shift+D", MOD_KEY), tr!("在选中对象上新建查询")),
                            (format!("{}+Shift+H", MOD_KEY), tr!("查找+替换")),
                            (format!("{}+W", MOD_KEY), tr!("关闭标签页")),
                            (format!("{}+Shift+W", MOD_KEY), tr!("关闭所有标签页")),
                            (format!("{}+1", MOD_KEY), tr!("切换侧边栏")),
                            (format!("{}+2", MOD_KEY), tr!("切换 DDL 面板")),
                            (format!("{}+[", MOD_KEY), tr!("标签页后退")),
                            (format!("{}+]", MOD_KEY), tr!("标签页前进")),
                            (format!("{}+R", MOD_KEY), tr!("执行查询")),
                            (format!("{}+Enter", MOD_KEY), tr!("执行光标所在语句")),
                            (format!("{}+E", MOD_KEY), tr!("最近打开的标签页")),
                            (format!("{}+Shift+E", MOD_KEY), tr!("Explain 查询")),
                            (format!("{}+S", MOD_KEY), tr!("保存查询")),
                            (format!("{}+/", MOD_KEY), tr!("切换行注释")),
                            (format!("{}+C", MOD_KEY), tr!("复制")),
                            (format!("{}+F", MOD_KEY), tr!("查找（编辑器/结果）")),
                            (format!("{}+=", MOD_KEY), tr!("放大")),
                            (format!("{}+-", MOD_KEY), tr!("缩小")),
                            (format!("{}+0", MOD_KEY), tr!("重置缩放")),
                            (format!("{}+J", MOD_KEY).into(), tr!("触发自动补全")),
                            ("Shift+Click".into(), tr!("表名：查看 DDL")),
                            (format!("{}+Click", MOD_KEY), tr!("SQL 表名：打开表")),
                            ("Escape".into(), tr!("关闭搜索/取消选择")),
                        ];
                        for (key, desc) in &shortcuts {
                            ui.label(
                                RichText::new(key.as_str())
                                    .family(FontFamily::Monospace)
                                    .size(self.theme.fonts.base),
                            );
                            ui.label(*desc);
                            ui.end_row();
                        }
                    });
            });
        self.is_shortcuts_open = open;
    }


    pub(super) fn render_log_window(&mut self, ctx: &egui::Context) {
        if !self.is_log_window_open {
            return;
        }
        let mut open = self.is_log_window_open;
        egui::Window::new(tr!("运行日志"))
            .open(&mut open)
            .resizable(true)
            .default_width(600.0)
            .default_height(400.0)
            .show(ctx, |ui| {
                // 工具栏按钮
                ui.horizontal(|ui| {
                    if toolbar_button(ui, tr!("清空"), danger_button_style(&self.theme.colors, self.theme.fonts.md)).clicked() {
                        if let Ok(mut buf) = self.log_buffer.lock() {
                            buf.clear();
                        }
                    }
                    if toolbar_button(ui, tr!("复制全部"), subtle_button_style(&self.theme.colors, self.theme.fonts.md)).clicked() {
                        let text = if let Ok(buf) = self.log_buffer.lock() {
                            buf.join("\n")
                        } else {
                            String::new()
                        };
                        ctx.copy_text(text);
                    }
                    let count = self.log_buffer.lock().map(|b| b.len()).unwrap_or(0);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(
                            RichText::new(tr!("{} 条日志", count))
                                .size(self.theme.fonts.xs)
                                .color(ui.visuals().weak_text_color()),
                        );
                    });
                });
                ui.separator();
                // 日志内容
                let logs = if let Ok(buf) = self.log_buffer.lock() {
                    buf.clone()
                } else {
                    Vec::new()
                };
                let text_style = egui::TextStyle::Monospace;
                let row_height = ui.text_style_height(&text_style);
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .stick_to_bottom(true)
                    .show_rows(ui, row_height, logs.len(), |ui, row_range| {
                        for i in row_range {
                            ui.label(
                                RichText::new(&logs[i])
                                    .family(FontFamily::Monospace)
                                    .size(self.theme.fonts.xs),
                            );
                        }
                    });
            });
        self.is_log_window_open = open;
    }


    /// 大库转储进度：非模态浮层，带字节数、耗时和取消按钮。
    pub(super) fn render_sql_dump_progress(&mut self, ctx: &egui::Context) {
        let Some(task) = self.sql_dump_task.as_ref() else {
            return;
        };
        let progress = task.progress.clone();
        let elapsed = task.started.elapsed().as_secs();
        let cancelling = task
            .cancel
            .load(std::sync::atomic::Ordering::Relaxed);
        let total = progress.table_total;
        let done_units = progress.table_index.saturating_sub(1) as f32
            + if progress.table_done { 1.0 } else { 0.0 };
        let fraction = if total == 0 {
            0.0
        } else {
            (done_units / total as f32).clamp(0.0, 1.0)
        };
        let mut cancel = false;
        let screen = ctx.input(|i| i.content_rect());
        egui::Area::new(egui::Id::new("sql_dump_progress"))
            .fixed_pos(screen.center())
            .pivot(egui::Align2::CENTER_CENTER)
            .interactable(true)
            .show(ctx, |ui| {
                egui::Frame::popup(ui.style()).show(ui, |ui| {
                    ui.set_width(320.0);
                    ui.label(RichText::new(tr!("正在转储")).strong());
                    ui.add_space(6.0);
                    if total == 0 {
                        ui.label(tr!("正在收集表清单…"));
                    } else if !progress.table_name.is_empty() {
                        ui.label(tr!("正在转储第 {} / {} 张表", progress.table_index, total));
                        ui.label(
                            RichText::new(&progress.table_name)
                                .size(self.theme.fonts.sm)
                                .color(ui.visuals().weak_text_color()),
                        );
                    } else {
                        ui.label(tr!("共 {} 张表", total));
                    }
                    ui.add_space(4.0);
                    ui.add(egui::ProgressBar::new(fraction).show_percentage());
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        ui.label(tr!("已写入 {}", format_bytes(progress.bytes_written)));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.label(tr!("已用时 {} 秒", elapsed));
                        });
                    });
                    ui.label(
                        RichText::new(tr!("取消会在当前表处理完后生效"))
                            .size(self.theme.fonts.xs)
                            .color(ui.visuals().weak_text_color()),
                    );
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        if cancelling {
                            ui.label(tr!("正在取消转储…"));
                        } else if toolbar_button(
                            ui,
                            tr!("取消转储"),
                            danger_button_style(&self.theme.colors, self.theme.fonts.md),
                        )
                        .clicked()
                        {
                            cancel = true;
                        }
                    });
                });
            });
        if cancel {
            self.cancel_sql_dump();
        }
    }

    pub(super) fn render_scroll_speed_dialog(&mut self, ctx: &egui::Context) {
        if !self.is_scroll_speed_open {
            return;
        }
        let mut open = self.is_scroll_speed_open;
        let screen = ctx.input(|i| i.content_rect());
        let pos = screen.center();
        egui::Area::new(egui::Id::new("scroll_speed_dialog"))
            .fixed_pos(pos)
            .pivot(egui::Align2::CENTER_CENTER)
            .interactable(true)
            .show(ctx, |ui| {
                egui::Frame::popup(ui.style())
                    .show(ui, |ui| {
                        ui.set_width(240.0);
                        ui.label(RichText::new(tr!("滚动速度")).strong());
                        ui.add_space(4.0);
                        ui.horizontal(|ui| {
                            ui.spacing_mut().slider_width = 130.0;
                            ui.label(tr!("慢"));
                            let orig = ui.visuals().widgets.inactive.bg_fill;
                            ui.visuals_mut().widgets.inactive.bg_fill = self.theme.colors.soft_border;
                            ui.add(egui::Slider::new(&mut self.scroll_speed, 0.1..=100.0).step_by(0.1));
                            ui.visuals_mut().widgets.inactive.bg_fill = orig;
                            ui.label(tr!("快"));
                        });
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(format!("{:.1}x", self.scroll_speed)).size(self.theme.fonts.xs));
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if mini_button(ui, tr!("默认"), mini_subtle_style(&self.theme.colors, self.theme.fonts.sm)).clicked() {
                                    self.scroll_speed = if cfg!(target_os = "macos") { 5.0 } else { 7.0 };
                                }
                            });
                        });
                        if toolbar_button(ui, tr!("关闭"), subtle_button_style(&self.theme.colors, self.theme.fonts.md)).clicked() {
                            open = false;
                        }
                    });
            });
        self.is_scroll_speed_open = open;
    }


    pub(super) fn render_recent_tabs_dialog(&mut self, ctx: &egui::Context) {
        if !self.is_recent_tabs_open {
            return;
        }

        // 预计算显示数据
        let mut display_items: Vec<(usize, String, String, String, Option<String>)> = Vec::new();
        for (idx, entry) in self.recent_tabs.iter().enumerate() {
            let (icon, title, subtitle, recorded_at) = match entry {
                RecentTabEntry::Query { connection_id, database, title, recorded_at, .. } => {
                    let sub = match (connection_id.as_ref(), database.as_ref()) {
                        (Some(cid), Some(db)) => format!("{} / {}", self.connection_name(cid), db),
                        (Some(cid), None) => self.connection_name(cid),
                        _ => String::new(),
                    };
                    ("Q".to_string(), title.clone(), sub, *recorded_at)
                }
                RecentTabEntry::Table { connection_id, database, table_name, is_view, recorded_at, .. } => {
                    let sub = format!("{} / {}", self.connection_name(connection_id), database.as_deref().unwrap_or(""));
                    let icon = if *is_view { "V" } else { "T" };
                    (icon.to_string(), table_name.clone(), sub, *recorded_at)
                }
                RecentTabEntry::CreateTable { connection_id, database, recorded_at, .. } => {
                    let sub = format!("{} / {}", self.connection_name(connection_id), database);
                    ("+".to_string(), tr!("新建表").to_string(), sub, *recorded_at)
                }
                RecentTabEntry::TableSummary { connection_id, database, title, recorded_at, .. } => {
                    let sub = format!("{} / {}", self.connection_name(connection_id), database);
                    ("S".to_string(), title.clone(), sub, *recorded_at)
                }
                RecentTabEntry::SchemaSummary { connection_id, database, title, recorded_at, .. } => {
                    let sub = format!("{} / {}", self.connection_name(connection_id), database);
                    ("S".to_string(), title.clone(), sub, *recorded_at)
                }
                RecentTabEntry::Routine { connection_id, database, name, is_procedure, recorded_at, .. } => {
                    let sub = format!("{} / {}", self.connection_name(connection_id), database.as_deref().unwrap_or(""));
                    let icon = if *is_procedure { "λ" } else { "ƒ" };
                    (icon.to_string(), name.clone(), sub, *recorded_at)
                }
            };
            let time = recorded_at.map(format_relative_time);
            display_items.push((idx, icon, title, subtitle, time));
        }

        let mut pending_open_idx: Option<usize> = None;
        let mut popup_rect: Option<egui::Rect> = None;

        egui::Area::new(egui::Id::new("recent_tabs_popup"))
            .order(egui::Order::Foreground)
            .fixed_pos(ctx.content_rect().center() - egui::vec2(250.0, 200.0))
            .show(ctx, |ui| {
                egui::Frame::popup(ui.style())
                    .inner_margin(egui::Margin::symmetric(8, 6))
                    .show(ui, |ui| {
                        ui.set_min_width(500.0);
                        ui.set_max_height(400.0);

                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(tr!("最近打开的标签页"))
                                    .size(self.theme.fonts.md)
                                    .strong(),
                            );
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                let palette = mac_ui_palette_from_ui(ui);
                                if ui
                                    .add(
                                        egui::Button::new(RichText::new("✕").size(self.theme.fonts.xl).color(palette.weak_text))
                                            .fill(Color32::TRANSPARENT)
                                            .stroke(Stroke::NONE),
                                    )
                                    .clicked()
                                {
                                    self.is_recent_tabs_open = false;
                                }
                            });
                        });
                        ui.separator();

                        egui::ScrollArea::vertical().show(ui, |ui| {
                            let palette = mac_ui_palette_from_ui(ui);
                            for (idx, icon, title, subtitle, time) in &display_items {
                                let frame_resp = egui::Frame::NONE
                                    .fill(Color32::TRANSPARENT)
                                    .inner_margin(egui::Margin::symmetric(4, 3))
                                    .show(ui, |ui| {
                                        ui.set_min_width(ui.available_width());
                                        ui.horizontal(|ui| {
                                            ui.label(
                                                RichText::new(icon.as_str())
                                                    .family(FontFamily::Monospace)
                                                    .size(self.theme.fonts.lg)
                                                    .color(ui.visuals().widgets.inactive.fg_stroke.color),
                                            );
                                            ui.vertical(|ui| {
                                                ui.label(RichText::new(title.as_str()).size(self.theme.fonts.md));
                                                if !subtitle.is_empty() {
                                                    let sub = match time {
                                                        Some(t) => format!("{} · {}", subtitle.as_str(), t),
                                                        None => subtitle.clone(),
                                                    };
                                                    ui.label(
                                                        RichText::new(sub)
                                                            .size(self.theme.fonts.xs)
                                                            .color(ui.visuals().weak_text_color()),
                                                    );
                                                }
                                            });
                                        });
                                    });
                                let row_rect = frame_resp.response.rect;
                                let pointer_pos = ui.input(|i| i.pointer.latest_pos());
                                let hovered = pointer_pos.map_or(false, |p| row_rect.contains(p));
                                if hovered {
                                    ui.painter().rect_filled(
                                        row_rect,
                                        egui::CornerRadius::same(3),
                                        palette.selection_bg.gamma_multiply(0.3),
                                    );
                                }
                                if frame_resp.response.interact(egui::Sense::click()).clicked() {
                                    pending_open_idx = Some(*idx);
                                }
                            }
                            if display_items.is_empty() {
                                ui.label(
                                    RichText::new(tr!("暂无最近标签页"))
                                        .color(ui.visuals().weak_text_color()),
                                );
                            }
                        });

                        popup_rect = Some(ui.min_rect());
                    });
            });

        self.recent_tabs_popup_rect = popup_rect;

        if let Some(idx) = pending_open_idx {
            if let Some(entry) = self.recent_tabs.get(idx).cloned() {
                self.is_recent_tabs_open = false;
                self.reopen_recent_tab(&entry);
            }
        }
    }


    pub(super) fn render_filter_history_dialog(&mut self, ctx: &egui::Context) {
        if !self.is_filter_history_open {
            return;
        }
        let current_key = self.current_table_history_key();
        let entries: Vec<TableFilterHistoryEntry> = current_key
            .as_ref()
            .and_then(|k| self.filter_history.get(k))
            .cloned()
            .unwrap_or_default();

        // 预计算显示数据：摘要 + 表名 + 相对时间
        let mut display_items: Vec<(usize, String, String)> = Vec::new();
        for (idx, entry) in entries.iter().enumerate() {
            let summary = table_filter_summary(&entry.state).unwrap_or_default();
            let table_label = match (&entry.schema, &entry.database) {
                (Some(schema), _) => format!("{schema}.{}", entry.table),
                (None, Some(db)) => format!("{db}.{}", entry.table),
                _ => entry.table.clone(),
            };
            let subtitle = format!("{} · {}", table_label, format_relative_time(entry.recorded_at));
            display_items.push((idx, summary, subtitle));
        }

        let mut pending_apply_idx: Option<usize> = None;
        let mut popup_rect: Option<egui::Rect> = None;

        egui::Area::new(egui::Id::new("filter_history_popup"))
            .order(egui::Order::Foreground)
            .fixed_pos(ctx.content_rect().center() - egui::vec2(250.0, 200.0))
            .show(ctx, |ui| {
                egui::Frame::popup(ui.style())
                    .inner_margin(egui::Margin::symmetric(8, 6))
                    .show(ui, |ui| {
                        ui.set_min_width(500.0);
                        ui.set_max_height(400.0);

                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(tr!("筛选历史"))
                                    .size(self.theme.fonts.md)
                                    .strong(),
                            );
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                let palette = mac_ui_palette_from_ui(ui);
                                if ui
                                    .add(
                                        egui::Button::new(RichText::new("✕").size(self.theme.fonts.xl).color(palette.weak_text))
                                            .fill(Color32::TRANSPARENT)
                                            .stroke(Stroke::NONE),
                                    )
                                    .clicked()
                                {
                                    self.is_filter_history_open = false;
                                }
                            });
                        });
                        ui.separator();

                        egui::ScrollArea::vertical().show(ui, |ui| {
                            let palette = mac_ui_palette_from_ui(ui);
                            for (idx, summary, subtitle) in &display_items {
                                let frame_resp = egui::Frame::NONE
                                    .fill(Color32::TRANSPARENT)
                                    .inner_margin(egui::Margin::symmetric(4, 3))
                                    .show(ui, |ui| {
                                        ui.set_min_width(ui.available_width());
                                        ui.vertical(|ui| {
                                            ui.label(RichText::new(summary.as_str()).size(self.theme.fonts.md));
                                            ui.label(
                                                RichText::new(subtitle.as_str())
                                                    .size(self.theme.fonts.xs)
                                                    .color(ui.visuals().weak_text_color()),
                                            );
                                        });
                                    });
                                let row_rect = frame_resp.response.rect;
                                let pointer_pos = ui.input(|i| i.pointer.latest_pos());
                                let hovered = pointer_pos.map_or(false, |p| row_rect.contains(p));
                                if hovered {
                                    ui.painter().rect_filled(
                                        row_rect,
                                        egui::CornerRadius::same(3),
                                        palette.selection_bg.gamma_multiply(0.3),
                                    );
                                }
                                if frame_resp.response.interact(egui::Sense::click()).clicked() {
                                    pending_apply_idx = Some(*idx);
                                }
                            }
                            if display_items.is_empty() {
                                ui.label(
                                    RichText::new(tr!("暂无筛选历史"))
                                        .color(ui.visuals().weak_text_color()),
                                );
                            }
                        });

                        popup_rect = Some(ui.min_rect());
                    });
            });

        self.filter_history_popup_rect = popup_rect;

        if let Some(idx) = pending_apply_idx {
            if let Some(entry) = entries.get(idx) {
                let state = entry.state.clone();
                self.is_filter_history_open = false;
                self.apply_filter_history(&state);
            }
        }
    }


    pub(super) fn render_sort_history_dialog(&mut self, ctx: &egui::Context) {
        if !self.is_sort_history_open {
            return;
        }
        let current_key = self.current_table_history_key();
        let entries: Vec<TableSortHistoryEntry> = current_key
            .as_ref()
            .and_then(|k| self.sort_history.get(k))
            .cloned()
            .unwrap_or_default();

        // 预计算显示数据：摘要 + 表名 + 相对时间
        let mut display_items: Vec<(usize, String, String)> = Vec::new();
        for (idx, entry) in entries.iter().enumerate() {
            let summary = table_sort_summary(&entry.state).unwrap_or_default();
            let table_label = match (&entry.schema, &entry.database) {
                (Some(schema), _) => format!("{schema}.{}", entry.table),
                (None, Some(db)) => format!("{db}.{}", entry.table),
                _ => entry.table.clone(),
            };
            let subtitle = format!("{} · {}", table_label, format_relative_time(entry.recorded_at));
            display_items.push((idx, summary, subtitle));
        }

        let mut pending_apply_idx: Option<usize> = None;
        let mut popup_rect: Option<egui::Rect> = None;

        egui::Area::new(egui::Id::new("sort_history_popup"))
            .order(egui::Order::Foreground)
            .fixed_pos(ctx.content_rect().center() - egui::vec2(250.0, 200.0))
            .show(ctx, |ui| {
                egui::Frame::popup(ui.style())
                    .inner_margin(egui::Margin::symmetric(8, 6))
                    .show(ui, |ui| {
                        ui.set_min_width(500.0);
                        ui.set_max_height(400.0);

                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(tr!("排序历史"))
                                    .size(self.theme.fonts.md)
                                    .strong(),
                            );
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                let palette = mac_ui_palette_from_ui(ui);
                                if ui
                                    .add(
                                        egui::Button::new(RichText::new("✕").size(self.theme.fonts.xl).color(palette.weak_text))
                                            .fill(Color32::TRANSPARENT)
                                            .stroke(Stroke::NONE),
                                    )
                                    .clicked()
                                {
                                    self.is_sort_history_open = false;
                                }
                            });
                        });
                        ui.separator();

                        egui::ScrollArea::vertical().show(ui, |ui| {
                            let palette = mac_ui_palette_from_ui(ui);
                            for (idx, summary, subtitle) in &display_items {
                                let frame_resp = egui::Frame::NONE
                                    .fill(Color32::TRANSPARENT)
                                    .inner_margin(egui::Margin::symmetric(4, 3))
                                    .show(ui, |ui| {
                                        ui.set_min_width(ui.available_width());
                                        ui.vertical(|ui| {
                                            ui.label(RichText::new(summary.as_str()).size(self.theme.fonts.md));
                                            ui.label(
                                                RichText::new(subtitle.as_str())
                                                    .size(self.theme.fonts.xs)
                                                    .color(ui.visuals().weak_text_color()),
                                            );
                                        });
                                    });
                                let row_rect = frame_resp.response.rect;
                                let pointer_pos = ui.input(|i| i.pointer.latest_pos());
                                let hovered = pointer_pos.map_or(false, |p| row_rect.contains(p));
                                if hovered {
                                    ui.painter().rect_filled(
                                        row_rect,
                                        egui::CornerRadius::same(3),
                                        palette.selection_bg.gamma_multiply(0.3),
                                    );
                                }
                                if frame_resp.response.interact(egui::Sense::click()).clicked() {
                                    pending_apply_idx = Some(*idx);
                                }
                            }
                            if display_items.is_empty() {
                                ui.label(
                                    RichText::new(tr!("暂无排序历史"))
                                        .color(ui.visuals().weak_text_color()),
                                );
                            }
                        });

                        popup_rect = Some(ui.min_rect());
                    });
            });

        self.sort_history_popup_rect = popup_rect;

        if let Some(idx) = pending_apply_idx {
            if let Some(entry) = entries.get(idx) {
                let state = entry.state.clone();
                self.is_sort_history_open = false;
                self.apply_sort_history(&state);
            }
        }
    }

}
