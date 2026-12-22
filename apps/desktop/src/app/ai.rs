//! AI 助手：只读工具上下文、请求执行与流式轮询、AI 设置弹窗。
//!
//! 从 app/mod.rs 拆出；通过 `use super::*` 访问 DesktopApp 的状态与私有方法。

use super::*;
use super::style::*;
use i18n::tr;

pub(super) struct AiToolContext {
    databases: Vec<String>,
    schemas: Vec<(String, Vec<String>)>,
    db_tables: Vec<(String, Vec<String>)>,
    all_tables: Vec<(String, bool, Vec<ColumnDefinition>)>,
    services: AppServices,
    connection_id: String,
}

impl AiToolContext {
    pub(super) fn snapshot(schema_cache: &SchemaCache, services: &AppServices, connection_id: &str) -> Self {
        let databases: Vec<String> = schema_cache
            .database_names_for(connection_id)
            .iter()
            .map(|name| name.to_string())
            .collect();
        let schemas: Vec<(String, Vec<String>)> = schema_cache
            .schema_names_for(connection_id)
            .iter()
            .map(|schema| (schema.to_string(), schema_cache.tables_for_schema(connection_id, schema)))
            .collect();
        let db_tables: Vec<(String, Vec<String>)> = databases
            .iter()
            .map(|database| (database.clone(), schema_cache.tables_for_database(connection_id, database)))
            .collect();
        Self {
            databases,
            schemas,
            db_tables,
            all_tables: schema_cache.table_entries_for_connection(connection_id),
            services: services.clone(),
            connection_id: connection_id.to_string(),
        }
    }

    fn is_view(&self, table: &str) -> bool {
        self.all_tables
            .iter()
            .any(|(name, is_view, _)| name.eq_ignore_ascii_case(table) && *is_view)
    }

    fn tables_in(&self, schema: &str, database: &str) -> Vec<String> {
        if !schema.is_empty() {
            return self
                .schemas
                .iter()
                .find(|(name, _)| name == schema)
                .map(|(_, tables)| tables.clone())
                .unwrap_or_default();
        }
        if !database.is_empty() {
            return self
                .db_tables
                .iter()
                .find(|(name, _)| name == database)
                .map(|(_, tables)| tables.clone())
                .unwrap_or_default();
        }
        self.all_tables.iter().map(|(name, _, _)| name.clone()).collect()
    }

    async fn run_tool(&self, name: &str, arguments: &str) -> String {
        let params: serde_json::Value =
            serde_json::from_str(arguments).unwrap_or_else(|_| serde_json::json!({}));
        let string_param = |key: &str| {
            params.get(key).and_then(|value| value.as_str()).unwrap_or("").to_string()
        };
        let usize_param =
            |key: &str| params.get(key).and_then(|value| value.as_u64()).map(|value| value as usize);
        let to_json = |value: serde_json::Value| serde_json::to_string(&value).unwrap_or_default();

        match name {
            "list_databases" => to_json(serde_json::json!(self.databases)),
            "list_schemas" => {
                let names: Vec<&str> = self.schemas.iter().map(|(name, _)| name.as_str()).collect();
                to_json(serde_json::json!(names))
            }
            "list_tables" => {
                let tables = self.tables_in(&string_param("schema"), &string_param("database"));
                let offset = usize_param("offset").unwrap_or(0);
                let limit = usize_param("limit").unwrap_or(200).clamp(1, 1000);
                let page: Vec<serde_json::Value> = tables
                    .iter()
                    .skip(offset)
                    .take(limit)
                    .map(|table| {
                        serde_json::json!({
                            "name": table,
                            "type": if self.is_view(table) { "view" } else { "table" },
                        })
                    })
                    .collect();
                to_json(serde_json::json!(page))
            }
            "get_table_columns" => {
                let table = string_param("table");
                // 支持 schema.table / database.table 写法，快照里只保留短表名
                let short = table.rsplit('.').next().unwrap_or(&table).to_string();
                let Some((name, is_view, columns)) = self
                    .all_tables
                    .iter()
                    .find(|(name, _, _)| name.eq_ignore_ascii_case(&short))
                else {
                    return "[]".to_string();
                };
                let columns = if columns.is_empty() {
                    let table_ref = TableRef {
                        connection_id: self.connection_id.clone(),
                        database: optional_tool_param(&params, "database"),
                        schema: optional_tool_param(&params, "schema"),
                        table: name.clone(),
                        is_view: *is_view,
                    };
                    match self.services.load_table_definition(&table_ref).await {
                        Ok(definition) => definition.columns,
                        Err(_) => Vec::new(),
                    }
                } else {
                    columns.clone()
                };
                to_json(serde_json::json!(columns
                    .iter()
                    .map(|column| serde_json::json!({
                        "name": column.name,
                        "type": column.data_type,
                        "nullable": column.nullable,
                        "primary_key": column.primary_key,
                        "comment": column.comment,
                    }))
                    .collect::<Vec<_>>()))
            }
            "search_objects" => {
                const MAX_RESULTS: usize = 50;
                let keyword = string_param("keyword").to_lowercase();
                let mut results: Vec<serde_json::Value> = Vec::new();
                if !keyword.is_empty() {
                    for (name, is_view, columns) in &self.all_tables {
                        let kind = if *is_view { "view" } else { "table" };
                        if name.to_lowercase().contains(&keyword) {
                            results.push(serde_json::json!({
                                "name": name,
                                "type": kind,
                                "matched": "table",
                            }));
                        }
                        for column in columns {
                            if column.name.to_lowercase().contains(&keyword) {
                                results.push(serde_json::json!({
                                    "name": name,
                                    "type": kind,
                                    "matched": "column",
                                    "column": column.name,
                                }));
                            }
                        }
                        if results.len() >= MAX_RESULTS {
                            break;
                        }
                    }
                }
                results.truncate(MAX_RESULTS);
                to_json(serde_json::json!(results))
            }
            _ => tr!("未知工具").to_string(),
        }
    }
}

type ToolFuture = std::pin::Pin<Box<dyn std::future::Future<Output = String> + Send>>;

fn optional_tool_param(params: &serde_json::Value, key: &str) -> Option<String> {
    params
        .get(key)
        .and_then(|value| value.as_str())
        .map(|value| value.to_string())
        .filter(|value| !value.is_empty())
}

pub(super) fn ai_tool_executor(ctx: AiToolContext) -> impl Fn(String, String) -> ToolFuture + Send + Sync {
    // 工具上下文含整份表/列快照，用 Arc 共享，避免每次工具调用深拷贝
    let ctx = std::sync::Arc::new(ctx);
    move |name, arguments| {
        let ctx = ctx.clone();
        let future: ToolFuture = Box::pin(async move { ctx.run_tool(&name, &arguments).await });
        future
    }
}

impl DesktopApp {
pub(super) fn execute_ai_action(&mut self, action: ai_service::prompt::AiAction, sql_override: Option<String>) {
        // 阶段一：收集所需数据（读取 self，不保持借用）
        let config = match self.ai_model_store.active() {
            Some(c) => c.clone(),
            None => {
                self.ai_settings_editing_index = self.ai_model_store.active_index;
                self.is_ai_settings_open = true;
                return;
            }
        };

        let (sql, last_executed_sql, db_type_str, connection_id) = {
            let tab = match self.tabs.get(self.active_tab) {
                Some(WorkspaceTab::Query(t)) => t,
                _ => return,
            };
            let cid = tab.connection_id.clone().unwrap_or_default();
            let db_type = tab.connection_id.as_ref()
                .and_then(|cid| self.connections.iter().find(|c| &c.id == cid))
                .map(|c| match c.kind {
                    DatabaseKind::MySql => "MySQL",
                    DatabaseKind::Postgres => "PostgreSQL",
                    DatabaseKind::MongoDb => "MongoDB",
                    DatabaseKind::Sqlite => "SQLite",
                })
                .unwrap_or("SQL");
            (tab.sql.clone(), tab.last_executed_sql.clone(), db_type, cid)
        };

        // 数据检查/分析需要结果数据，在 tab 借用外获取
        let data_sample = match action {
            ai_service::prompt::AiAction::DataQuality | ai_service::prompt::AiAction::DataAnalysis => {
                self.get_result_data_sample(100)
            }
            _ => String::new(),
        };

        // 阶段二：构造提示词（不再持有 tab 引用）。
        // 优化/解释作用于 sql_override（右键"当前语句"）；未提供时退回整段 SQL
        let ai_subject = sql_override.unwrap_or(sql);
        let user_prompt = match action {
            ai_service::prompt::AiAction::Optimize => ai_service::prompt::optimize_prompt(&ai_subject),
            ai_service::prompt::AiAction::Explain => ai_service::prompt::explain_prompt(&ai_subject),
            ai_service::prompt::AiAction::DataQuality | ai_service::prompt::AiAction::DataAnalysis => {
                if data_sample.is_empty() {
                    if let Some(WorkspaceTab::Query(t)) = self.tabs.get_mut(self.active_tab) {
                        t.messages.push(tr!("请先执行查询后再使用数据检查/分析功能").to_string());
                        t.active_bottom_tab = QueryBottomTab::Messages;
                    }
                    return;
                }
                let statement = last_executed_sql.unwrap_or_default();
                match action {
                    ai_service::prompt::AiAction::DataQuality => ai_service::prompt::data_quality_prompt(&statement, 100, &data_sample),
                    ai_service::prompt::AiAction::DataAnalysis => ai_service::prompt::data_analysis_prompt(&statement, 100, &data_sample),
                    _ => unreachable!(),
                }
            }
        };

        // 面板里只显示短标题；内部提示词通过 api_content 随请求发送
        let action_label = match action {
            ai_service::prompt::AiAction::Optimize => tr!("优化语句"),
            ai_service::prompt::AiAction::Explain => tr!("解释语句"),
            ai_service::prompt::AiAction::DataQuality => tr!("数据质量检查"),
            ai_service::prompt::AiAction::DataAnalysis => tr!("数据分析"),
        };

        let system = ai_service::prompt::system_prompt(db_type_str, "");
        let messages = ai_service::prompt::build_messages(&system, &user_prompt);

        // 构建工具上下文：从 schema_cache 快照数据
        self.ensure_metadata_cache(&connection_id);
        let tool_ctx = AiToolContext::snapshot(&self.schema_cache, &self.services, &connection_id);

        let tools = ai_service::tools::tool_definitions();

        // 阶段三：执行并更新 tab
        let tab = match self.tabs.get_mut(self.active_tab) {
            Some(WorkspaceTab::Query(t)) => t,
            _ => return,
        };

        // 其他模式：流式输出到 AI 面板
        let provider = ai_service::create_provider(&config.provider);
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();

        tab.open_bottom_panel();
        tab.active_bottom_tab = QueryBottomTab::AiChat;
        tab.ai_stream_rx = Some(rx);
        tab.ai_is_streaming = true;
        tab.ai_streaming_text.clear();
        tab.ai_conversation.push(AiMessage {
            role: AiRole::User,
            content: action_label.to_string(),
            api_content: Some(user_prompt),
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

        let (done_tx, done_rx) = tokio::sync::oneshot::channel();
        tab.ai_done_rx = Some(done_rx);

        let handle = self.runtime.handle().clone();
        tab.ai_task = Some(handle.spawn(async move {
            let executor = ai_tool_executor(tool_ctx);
            let result = ai_service::tools::chat_with_tools(
                &*provider, messages, tools, &executor, Some(tx),
            ).await;
            let _ = done_tx.send(result);
        }));
    }

    /// 每帧轮询所有查询页的 AI 流式响应和完成状态。
    ///
    /// 只轮询激活页会让后台页的 channel 永远不被消费：文本无限堆积，
    /// `ai_is_streaming` 也永远为真。这里遍历全部查询页。
    pub(super) fn poll_ai_streaming(&mut self) {
        for tab in self.tabs.iter_mut() {
            let WorkspaceTab::Query(tab) = tab else {
                continue;
            };
            if tab.ai_stream_rx.is_none() && !tab.ai_is_streaming {
                continue;
            }
            Self::poll_one_tab_ai_streaming(tab);
        }
    }

    fn poll_one_tab_ai_streaming(tab: &mut QueryTabState) {
        // 1. 接收流式片段
        if let Some(rx) = tab.ai_stream_rx.as_mut() {
            let mut received = false;
            while let Ok(chunk) = rx.try_recv() {
                tab.ai_streaming_text.push_str(&chunk);
                received = true;
            }
            if received {
                if let Some(last) = tab.ai_conversation.last_mut() {
                    if matches!(last.role, AiRole::Assistant) {
                        last.content = tab.ai_streaming_text.clone();
                    }
                }
            }
        }

        // 2. 检测流式完成（oneshot channel）
        if tab.ai_is_streaming {
            if let Some(done_rx) = tab.ai_done_rx.as_mut() {
                if let Ok(result) = done_rx.try_recv() {
                    tab.ai_is_streaming = false;
                    tab.ai_stream_rx = None;
                    tab.ai_done_rx = None;
                    tab.ai_task = None;
                    match result {
                        Ok(resp) => {
                            // 保存思考内容供下一轮对话回传（思考模型必需）
                            if let Some(last) = tab.ai_conversation.last_mut() {
                                if matches!(last.role, AiRole::Assistant) {
                                    last.reasoning = resp.reasoning_content;
                                }
                            }
                        }
                        Err(e) => {
                            if let Some(last) = tab.ai_conversation.last_mut() {
                                if matches!(last.role, AiRole::Assistant) {
                                    last.content = tr!("错误: {}", e);
                                }
                            }
                        }
                    }
                }
            }
        }
    }

pub(super) fn render_ai_settings_dialog(&mut self, ctx: &egui::Context) {
        if !self.is_ai_settings_open {
            return;
        }
        let mut open = self.is_ai_settings_open;
        let mut should_close = false;
        let palette = MacDialogPalette::from(&self.theme.colors);
        egui::Window::new(tr!("AI 设置"))
            .open(&mut open)
            .resizable(false)
            .collapsible(false)
            .movable(false)
            .title_bar(false)
            .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
            .default_width(620.0)
            .min_width(620.0)
            .frame(
                egui::Frame::new()
                    .fill(palette.window_bg)
                    .stroke(Stroke::new(1.0, palette.border))
                    .corner_radius(self.theme.colors.radius_xxl)
                    .inner_margin(egui::Margin::symmetric(22, 20)),
            )
            .show(ctx, |ui| {
                ui.scope(|ui| {
                    apply_mac_dialog_style(ui, palette);
                    // AI 设置表单控件用更小的圆角
                    let small_radius = egui::CornerRadius::same(4);
                    ui.style_mut().visuals.widgets.inactive.corner_radius = small_radius;
                    ui.style_mut().visuals.widgets.hovered.corner_radius = small_radius;
                    ui.style_mut().visuals.widgets.active.corner_radius = small_radius;
                    ui.style_mut().visuals.widgets.open.corner_radius = small_radius;
                    ui.set_width(620.0);
                    ui.spacing_mut().item_spacing = egui::vec2(14.0, 12.0);

                    // ── 标题栏 ──
                    ui.horizontal(|ui| {
                        ui.set_min_width(ui.available_width());
                        ui.label(RichText::new(tr!("AI 设置")).size(self.theme.fonts.heading).strong().color(palette.title));
                        // 当前激活模型
                        if let Some(active_model) = self.ai_model_store.models.get(self.ai_model_store.active_index) {
                            ui.add_space(2.0);
                            let (dot_rect, _) = ui.allocate_exact_size(egui::vec2(6.0, 6.0), egui::Sense::hover());
                            ui.painter().circle_filled(dot_rect.center(), 3.0, self.theme.colors.success);
                            ui.add_space(2.0);
                            ui.label(
                                RichText::new(format!("{} · {}", tr!("已激活"), active_model.name))
                                    .size(self.theme.fonts.md)
                                    .color(palette.weak_text),
                            );
                        }
                        ui.add_space(14.0);
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if mini_button(ui, tr!("关闭"), mini_hide_style(&self.theme.colors, self.theme.fonts.sm)).clicked() {
                                should_close = true;
                            }
                        });
                    });
                    ui.add_space(6.0);

                    // ── 左右分栏：模型列表 + 编辑表单 ──
                    ui.horizontal_top(|ui| {
                        // 左侧：模型列表
                        let form_height = 300.0_f32; // 与右侧表单高度匹配
                        egui::Frame::new()
                            .fill(palette.section_bg)
                            .corner_radius(self.theme.colors.radius_lg)
                            .inner_margin(egui::Margin::same(10))
                            .show(ui, |ui| {
                                ui.set_width(150.0);
                                ui.set_min_height(form_height);
                                ui.set_max_height(form_height);
                                ui.vertical(|ui| {
                                    ui.label(RichText::new(tr!("模型列表")).size(self.theme.fonts.sm).strong().color(palette.text));
                                    ui.add_space(4.0);

                                    // 列表区域：占据剩余空间，超出滚动
                                    let list_h = (form_height - 70.0).max(60.0); // 减去标题和按钮
                                    egui::ScrollArea::vertical()
                                        .max_height(list_h)
                                        .auto_shrink([false, false])
                                        .show(ui, |ui| {
                                            ui.set_width(ui.available_width());
                                            let store = &self.ai_model_store;
                                            let editing = self.ai_settings_editing_index;
                                            let mut clicked_index = None;
                                            let row_height = 22.0;
                                            for (i, entry) in store.models.iter().enumerate() {
                                                let is_selected = i == editing;
                                                let (rect, resp) = ui.allocate_exact_size(
                                                    egui::vec2(ui.available_width(), row_height),
                                                    egui::Sense::click(),
                                                );
                                                let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
                                                let text_color = if is_selected {
                                                    self.theme.colors.selection_text
                                                } else {
                                                    palette.weak_text
                                                };
                                                ui.painter().text(
                                                    egui::pos2(rect.left() + 8.0, rect.center().y),
                                                    egui::Align2::LEFT_CENTER,
                                                    &entry.name,
                                                    FontId::new(self.theme.fonts.md, FontFamily::Proportional),
                                                    text_color,
                                                );
                                                // 选中高亮：与已保存查询节点一致（整行半透明填充 + 左侧竖线）
                                                if is_selected {
                                                    let highlight = self.theme.colors.selection_stroke;
                                                    ui.painter().rect_filled(rect, 2.0, highlight.gamma_multiply(0.12));
                                                    ui.painter().vline(
                                                        rect.left() + 2.0,
                                                        rect.center().y - 7.0..=rect.center().y + 7.0,
                                                        Stroke::new(2.0, highlight),
                                                    );
                                                }
                                                if resp.clicked() {
                                                    clicked_index = Some(i);
                                                }
                                            }
                                        if let Some(idx) = clicked_index {
                                            self.ai_settings_editing_index = idx;
                                            self.ai_model_store.set_active(idx);
                                            let _ = self.services.save_ui_state("ai_model_store", &self.ai_model_store.to_json());
                                            Self::sync_ai_form_from_store(&mut self.ai_settings_form, &self.ai_model_store, idx);
                                        }
                                    });

                                ui.add_space(6.0);
                                ui.horizontal(|ui| {
                                    if mini_button(ui, tr!("新增"), mini_subtle_style(&self.theme.colors, self.theme.fonts.sm)).clicked() {
                                        let new_name = format!("{} {}", tr!("模型"), self.ai_model_store.models.len() + 1);
                                        let config = AiConfig {
                                            provider: AiProviderKind::OpenAI {
                                                api_key: String::new(),
                                                base_url: "https://api.openai.com/v1".into(),
                                                model: "gpt-4.1".into(),
                                            },
                                        };
                                        self.ai_model_store.add(new_name.clone(), config);
                                        let idx = self.ai_model_store.models.len() - 1;
                                        self.ai_settings_editing_index = idx;
                                        Self::sync_ai_form_from_store(&mut self.ai_settings_form, &self.ai_model_store, idx);
                                    }
                                    if self.ai_model_store.models.len() > 1
                                        && mini_button(ui, tr!("删除"), mini_danger_style(&self.theme.colors, self.theme.fonts.sm)).clicked()
                                    {
                                        let idx = self.ai_settings_editing_index;
                                        let removed_id = self
                                            .ai_model_store
                                            .models
                                            .get(idx)
                                            .map(|entry| entry.id.clone());
                                        self.ai_model_store.remove(idx);
                                        if let Some(id) = removed_id {
                                            let _ = self.services.delete_password(&ai_api_key_id(&id));
                                        }
                                        let new_idx = self.ai_settings_editing_index.min(self.ai_model_store.models.len() - 1);
                                        self.ai_settings_editing_index = new_idx;
                                        Self::sync_ai_form_from_store(&mut self.ai_settings_form, &self.ai_model_store, new_idx);
                                    }
                                });
                                }); // end of ui.vertical
                            }); // end of Frame

                        ui.add_space(8.0);

                        // 右侧：编辑表单
                        let form = &mut self.ai_settings_form;
                        egui::Frame::new()
                            .inner_margin(egui::Margin::symmetric(18, 16))
                            .show(ui, |ui| {
                                ui.set_width(400.0);
                                egui::Grid::new("ai-settings-form-grid")
                                    .num_columns(2)
                                    .spacing([16.0, 18.0])
                                    .min_col_width(80.0)
                                    .show(ui, |ui| {
                                        form_grid_row(ui, tr!("名称"), |ui| {
                                            ui.add_sized([264.0, 30.0], egui::TextEdit::singleline(&mut form.name).char_limit(20).margin(egui::Margin::symmetric(10, 4)).vertical_align(egui::Align::Center));
                                        });
                                        form_grid_row(ui, tr!("提供商"), |ui| {
                                            // 统一提供商列表：所有预设 + Claude
                                            let all_providers: Vec<(&str, &str, &str, bool)> = OPENAI_PRESETS.iter()
                                                .map(|(name, url, model)| (*name, *url, *model, false))
                                                .chain(std::iter::once(("Claude", CLAUDE_BASE_URL, "claude-sonnet-5", true)))
                                                .collect();
                                            // 检测当前选中项
                                            let selected_idx = all_providers.iter().position(|(_, url, _, is_claude)| {
                                                if *is_claude { form.provider_type == AiSettingsProviderType::Claude }
                                                else { form.provider_type == AiSettingsProviderType::OpenAI && form.base_url == *url }
                                            });
                                            let is_custom = selected_idx.is_none();
                                            let current_label = selected_idx
                                                .and_then(|i| all_providers.get(i).map(|(n, _, _, _)| *n))
                                                .unwrap_or(tr!("自定义"));
                                            let items: Vec<(&str, bool)> = all_providers.iter()
                                                .map(|(name, _, _, _)| (*name, false))
                                                .chain(std::iter::once((tr!("自定义"), is_custom)))
                                                .collect();
                                            if let Some(sel) = toolbar_dropdown_sized(ui, egui::Id::new("ai-provider"), current_label, 264.0, &items, 30.0, 4.0) {
                                                if let Some((_, url, model, is_claude)) = all_providers.get(sel) {
                                                    form.base_url = url.to_string();
                                                    form.model = model.to_string();
                                                    form.provider_type = if *is_claude { AiSettingsProviderType::Claude } else { AiSettingsProviderType::OpenAI };
                                                }
                                            }
                                        });
                                        form_grid_row(ui, tr!("服务地址"), |ui| {
                                            ui.add_sized([264.0, 30.0], egui::TextEdit::singleline(&mut form.base_url).margin(egui::Margin::symmetric(10, 4)).vertical_align(egui::Align::Center));
                                        });
                                        form_grid_row(ui, tr!("API 密钥"), |ui| {
                                            let api_key_field = if form.show_api_key {
                                                egui::TextEdit::singleline(&mut form.api_key).margin(egui::Margin::symmetric(10, 4)).vertical_align(egui::Align::Center)
                                            } else {
                                                egui::TextEdit::singleline(&mut form.api_key).password(true).margin(egui::Margin::symmetric(10, 4)).vertical_align(egui::Align::Center)
                                            };
                                            // 眼睛按钮放在输入框右侧，不挤占输入框对齐宽度
                                            ui.add_sized([264.0, 30.0], api_key_field);
                                            let eye_icon = if form.show_api_key { "\u{1f648}" } else { "\u{1f441}" };
                                            let eye_btn = ui.add_sized(
                                                [26.0, 30.0],
                                                egui::Button::new(RichText::new(eye_icon).size(self.theme.fonts.lg).color(palette.text))
                                                    .fill(Color32::TRANSPARENT)
                                                    .stroke(Stroke::NONE)
                                                    .corner_radius(4.0),
                                            );
                                            if eye_btn.clicked() {
                                                form.show_api_key = !form.show_api_key;
                                            }
                                        });
                                        form_grid_row(ui, tr!("模型"), |ui| {
                                            ui.add_sized([264.0, 30.0], egui::TextEdit::singleline(&mut form.model).font(egui::TextStyle::Monospace).margin(egui::Margin::symmetric(10, 4)).vertical_align(egui::Align::Center));
                                        });
                                    });
                            });
                    });

                    ui.add_space(8.0);

                    // 测试连接状态（仅轮询更新，渲染在底部按钮行，避免撑高面板）
                    if let Some(rx) = self.pending_ai_test.take() {
                        match rx.try_recv() {
                            Ok(Ok(_)) => {
                                self.ai_settings_form.test_status = Some(tr!("连接成功").to_string());
                            }
                            Ok(Err(e)) => {
                                self.ai_settings_form.test_status = Some(format!("{}: {}", tr!("连接失败"), e));
                            }
                            Err(std::sync::mpsc::TryRecvError::Empty) => {
                                self.pending_ai_test = Some(rx);
                            }
                            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                                self.ai_settings_form.test_status = Some(tr!("连接测试失败: 后台任务异常终止").into());
                            }
                        }
                    }

                    // ── 底部按钮行 ──
                    ui.horizontal(|ui| {
                        ui.set_min_width(ui.available_width());
                        // 左侧：状态（与按钮同高，不撑高面板）
                        if self.pending_ai_test.is_some() {
                            ui.spinner();
                            ui.add_space(4.0);
                            ui.label(RichText::new(tr!("正在测试连接...")).color(palette.weak_text).size(self.theme.fonts.sm));
                        } else if let Some(ref status) = self.ai_settings_form.test_status {
                            let is_success = status.starts_with(&tr!("连接成功").to_string());
                            ui.label(
                                RichText::new(status)
                                    .color(if is_success { self.theme.colors.success } else { self.theme.colors.danger })
                                    .size(self.theme.fonts.sm),
                            );
                        } else if let Some(ref status) = self.ai_settings_form.save_status {
                            let color = if self.ai_settings_form.save_failed {
                                self.theme.colors.danger
                            } else {
                                self.theme.colors.success
                            };
                            ui.label(RichText::new(status).color(color).size(self.theme.fonts.sm));
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if mini_button(ui, tr!("保存"), mini_primary_style(&self.theme.colors, self.theme.fonts.sm)).clicked() {
                                let idx = self.ai_settings_editing_index;
                                let form = &self.ai_settings_form;
                                let kind = match form.provider_type {
                                    AiSettingsProviderType::OpenAI => AiProviderKind::OpenAI {
                                        api_key: form.api_key.clone(),
                                        base_url: form.base_url.clone(),
                                        model: form.model.clone(),
                                    },
                                    AiSettingsProviderType::Claude => AiProviderKind::Claude {
                                        api_key: form.api_key.clone(),
                                        base_url: form.base_url.clone(),
                                        model: form.model.clone(),
                                    },
                                };
                                let config = AiConfig { provider: kind };
                                if let Some(entry) = self.ai_model_store.models.get_mut(idx) {
                                    entry.name = form.name.clone();
                                    entry.config = config;
                                }
                                let mut save_error = None;
                                for entry in &self.ai_model_store.models {
                                    let api_key = match &entry.config.provider {
                                        AiProviderKind::OpenAI { api_key, .. } => api_key,
                                        AiProviderKind::Claude { api_key, .. } => api_key,
                                    };
                                    let key_id = ai_api_key_id(&entry.id);
                                    if let Err(error) = self.services.save_password(&key_id, api_key) {
                                        save_error = Some(error);
                                        break;
                                    }
                                }
                                let state_error = self
                                    .services
                                    .save_ui_state("ai_model_store", &self.ai_model_store.to_json())
                                    .err();
                                let error = save_error.or(state_error);
                                self.ai_settings_form.save_failed = error.is_some();
                                self.ai_settings_form.save_status = Some(match error {
                                    Some(error) => tr!("保存失败: {}", error),
                                    None => tr!("AI 配置已保存").to_string(),
                                });
                                self.ai_settings_form.test_status = None;
                            }
                            ui.add_space(8.0);
                            if mini_button(ui, tr!("测试连接"), mini_subtle_style(&self.theme.colors, self.theme.fonts.sm)).clicked() {
                                let form = &self.ai_settings_form;
                                let kind = match form.provider_type {
                                    AiSettingsProviderType::OpenAI => AiProviderKind::OpenAI {
                                        api_key: form.api_key.clone(),
                                        base_url: form.base_url.clone(),
                                        model: form.model.clone(),
                                    },
                                    AiSettingsProviderType::Claude => AiProviderKind::Claude {
                                        api_key: form.api_key.clone(),
                                        base_url: form.base_url.clone(),
                                        model: form.model.clone(),
                                    },
                                };
                                self.ai_settings_form.test_status = None;
                                let provider = ai_service::create_provider(&kind);
                                let messages = ai_service::prompt::test_connection_prompt();
                                let (tx, rx) = std::sync::mpsc::channel();
                                self.runtime.spawn(async move {
                                    let result = provider.chat(messages).await;
                                    let _ = tx.send(result);
                                });
                                self.pending_ai_test = Some(rx);
                            }
                        });
                    });
                });
            });
        if should_close {
            self.is_ai_settings_open = false;
        } else {
            self.is_ai_settings_open = open;
        }
    }

pub(super) fn sync_ai_form_from_store(form: &mut AiSettingsForm, store: &AiModelStore, idx: usize) {
        if let Some(entry) = store.models.get(idx) {
            form.name = entry.name.clone();
            form.test_status = None;
            form.save_status = None;
            match &entry.config.provider {
                AiProviderKind::OpenAI { api_key, base_url, model } => {
                    form.provider_type = AiSettingsProviderType::OpenAI;
                    form.api_key = api_key.clone();
                    form.base_url = base_url.clone();
                    form.model = model.clone();
                }
                AiProviderKind::Claude { api_key, base_url, model } => {
                    form.provider_type = AiSettingsProviderType::Claude;
                    form.api_key = api_key.clone();
                    form.base_url = base_url.clone();
                    form.model = model.clone();
                }
            }
        }
    }
}
