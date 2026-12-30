//! 事件与后台任务：菜单事件、标签页动作分发、后台结果轮询、更新下载。
//!
//! 从 app/mod.rs 拆出；通过 `use super::*` 访问 DesktopApp 的状态与私有方法。

use super::*;
use super::sql_build::*;
use super::table_view::*;
use super::explain::*;
use super::grid::*;
use i18n::tr;

impl DesktopApp {
pub(super) fn poll_metadata_cache_load(&mut self) {
        let mut pending = std::mem::take(&mut self.pending_metadata_cache_load);
        pending.retain(|receiver| match receiver.try_recv() {
            Ok((connection_id, cached)) => {
                apply_cached_metadata_entries(&mut self.schema_cache, &connection_id, &cached);
                false
            }
            Err(TryRecvError::Empty) => true,
            Err(TryRecvError::Disconnected) => false,
        });
        self.pending_metadata_cache_load = pending;
    }

pub(super) fn poll_autocomplete_columns(&mut self) {
        let mut pending = std::mem::take(&mut self.pending_autocomplete_columns);
        pending.retain(|receiver| match receiver.try_recv() {
            Ok(message) => {
                self.loading_autocomplete_columns.remove(&message.load_key);
                if let Ok(definition) = message.definition {
                    self.cache_table_definition(&message.table_ref, message.table_ref.is_view, &definition);
                }
                false
            }
            Err(TryRecvError::Empty) => true,
            Err(TryRecvError::Disconnected) => false,
        });
        self.pending_autocomplete_columns = pending;
    }

pub(super) fn poll_column_prefetch(&mut self) {
        if self.pending_column_prefetch.is_empty() {
            return;
        }
        let mut pending = std::mem::take(&mut self.pending_column_prefetch);
        let mut pending_writes: Vec<(String, Vec<CachedEntry>)> = Vec::new();
        pending.retain(|receiver| match receiver.try_recv() {
            Ok(chunk) => {
                let mut entries: Vec<CachedEntry> = Vec::new();
                for (table_ref, definition) in chunk.entries {
                    let Ok(definition) = definition else { continue };
                    self.schema_cache.add_table(
                        &table_ref.connection_id,
                        table_ref.database.as_deref(),
                        table_ref.schema.as_deref(),
                        table_ref.table.clone(),
                        table_ref.is_view,
                    );
                    self.schema_cache.add_columns(
                        &table_ref.connection_id,
                        table_ref.database.as_deref(),
                        table_ref.schema.as_deref(),
                        table_ref.table.clone(),
                        definition.columns.clone(),
                    );
                    entries.push(CachedEntry {
                        database: table_ref.database.clone(),
                        schema: table_ref.schema.clone(),
                        table: table_ref.table.clone(),
                        is_view: table_ref.is_view,
                        columns: definition.columns,
                    });
                }
                if !entries.is_empty() {
                    pending_writes.push((chunk.connection_id.clone(), entries));
                }
                true
            }
            Err(TryRecvError::Empty) => true,
            Err(TryRecvError::Disconnected) => false,
        });
        self.pending_column_prefetch = pending;
        // 落盘放到后台线程：SQLite 写入会长时间持有共享连接锁，
        // 若在 UI 线程执行，预取批次一多就会明显卡顿。
        if !pending_writes.is_empty() {
            let services = self.services.clone();
            let handle = self.runtime.handle().clone();
            handle.spawn_blocking(move || {
                for (connection_id, entries) in pending_writes {
                    services.merge_metadata_cache(&connection_id, &entries);
                }
            });
        }
    }

pub(super) fn poll_menu_events(&mut self) {
        let Some(rx) = self.menu_event_rx.as_ref() else { return };
        let mut events = Vec::new();
        while let Ok(event) = rx.try_recv() {
            events.push(event);
        }
        for event in events {
            tracing::info!("收到菜单事件: {:?}", event.id);
            if event.id == "快捷键速查表" {
                self.is_shortcuts_open = true;
            } else if event.id == "运行日志" {
                self.is_log_window_open = true;
            } else if event.id == "标签页后退" {
                self.tab_back();
            } else if event.id == "标签页前进" {
                self.tab_forward();
            } else if event.id == "最近打开的标签页" {
                self.record_recent_tab();
                self.is_recent_tabs_open = true;
            } else if event.id == "滚动速度" {
                self.is_scroll_speed_open = true;
            } else if event.id == "主题_浅色" {
                self.use_dark_theme = false;
                self.light_variant = ui_theme::LightVariant::Standard;
                self.theme = ui_theme::Theme::new(false, self.dark_variant, self.light_variant);
                let _ = self.services.save_ui_state("theme_v2", self.light_variant.as_str());
            } else if event.id == "主题_浅色_暖调" {
                self.use_dark_theme = false;
                self.light_variant = ui_theme::LightVariant::Warm;
                self.theme = ui_theme::Theme::new(false, self.dark_variant, self.light_variant);
                let _ = self.services.save_ui_state("theme_v2", self.light_variant.as_str());
            } else if event.id == "主题_浅色_冷调" {
                self.use_dark_theme = false;
                self.light_variant = ui_theme::LightVariant::Cool;
                self.theme = ui_theme::Theme::new(false, self.dark_variant, self.light_variant);
                let _ = self.services.save_ui_state("theme_v2", self.light_variant.as_str());
            } else if event.id == "主题_浅色_护眼" {
                self.use_dark_theme = false;
                self.light_variant = ui_theme::LightVariant::EyeCare;
                self.theme = ui_theme::Theme::new(false, self.dark_variant, self.light_variant);
                let _ = self.services.save_ui_state("theme_v2", self.light_variant.as_str());
            } else if event.id == "主题_浅色_柔灰" {
                self.use_dark_theme = false;
                self.light_variant = ui_theme::LightVariant::SoftGray;
                self.theme = ui_theme::Theme::new(false, self.dark_variant, self.light_variant);
                let _ = self.services.save_ui_state("theme_v2", self.light_variant.as_str());
            } else if event.id == "主题_深色" {
                self.use_dark_theme = true;
                self.dark_variant = ui_theme::DarkVariant::Standard;
                self.theme = ui_theme::Theme::new(true, self.dark_variant, self.light_variant);
                let _ = self.services.save_ui_state("theme_v2", self.dark_variant.as_str());
            } else if event.id == "主题_深色_冷调" {
                self.use_dark_theme = true;
                self.dark_variant = ui_theme::DarkVariant::Cool;
                self.theme = ui_theme::Theme::new(true, self.dark_variant, self.light_variant);
                let _ = self.services.save_ui_state("theme_v2", self.dark_variant.as_str());
            } else if event.id == "主题_深色_柔和" {
                self.use_dark_theme = true;
                self.dark_variant = ui_theme::DarkVariant::Soft;
                self.theme = ui_theme::Theme::new(true, self.dark_variant, self.light_variant);
                let _ = self.services.save_ui_state("theme_v2", self.dark_variant.as_str());
            } else if event.id == "主题_深色_暖调" {
                self.use_dark_theme = true;
                self.dark_variant = ui_theme::DarkVariant::Warm;
                self.theme = ui_theme::Theme::new(true, self.dark_variant, self.light_variant);
                let _ = self.services.save_ui_state("theme_v2", self.dark_variant.as_str());
            } else if event.id == "主题_深色_层次" {
                self.use_dark_theme = true;
                self.dark_variant = ui_theme::DarkVariant::Layered;
                self.theme = ui_theme::Theme::new(true, self.dark_variant, self.light_variant);
                let _ = self.services.save_ui_state("theme_v2", self.dark_variant.as_str());
            }
            if event.id.as_ref().starts_with("主题_") {
                self.set_active_theme_menu(event.id.as_ref());
            } else if event.id == "新建连接" {
                self.is_connection_dialog_open = true;
                self.editing_connection_id = None;
                self.connection_form = ConnectionFormState::default();
            } else if event.id == "新建查询" {
                self.new_query_from_context();
            } else if event.id == "导入配置" {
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
            } else if event.id == "导出配置" {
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
            } else if event.id == "AI 设置" {
                self.ai_settings_editing_index = self.ai_model_store.active_index;
                self.is_ai_settings_open = true;
            } else if event.id == "慢查询分析" {
                self.tabs.push(WorkspaceTab::SlowQuery(SlowQueryTabState::default()));
                self.active_tab = self.tabs.len() - 1;
            } else if event.id == "切换语言" {
                let new_locale = match get_locale() {
                    Locale::ZhCn => Locale::En,
                    Locale::En => Locale::ZhCn,
                };
                set_locale(new_locale);
                self.locale = new_locale;
                let _ = self.services.save_ui_state("locale", new_locale.to_code());
                // 默认查询页标题是创建时按旧语言写死的，切语言后要重译；
                // 表名/文件名/保存查询名等自定义标题保持原样。
                for tab in &mut self.tabs {
                    if let WorkspaceTab::Query(tab) = tab
                        && is_default_query_title(&tab.title)
                    {
                        tab.title = tr!("查询").into();
                    }
                }
                // 更新原生菜单标签
                if let Some(m) = &self.menu_file { m.set_text(tr!("文件")); }
                if let Some(m) = &self.menu_view { m.set_text(tr!("查看")); }
                if let Some(m) = &self.menu_settings { m.set_text(tr!("设置")); }
                if let Some(m) = &self.menu_tools { m.set_text(tr!("工具")); }
                if let Some(m) = &self.menu_slow_query { m.set_text(tr!("MySQL 慢查询分析")); }
                if let Some(m) = &self.menu_shortcuts { m.set_text(tr!("快捷键速查表")); }
                if let Some(m) = &self.menu_log { m.set_text(tr!("运行日志")); }
                if let Some(m) = &self.menu_tab_back { m.set_text(tr!("标签页后退")); }
                if let Some(m) = &self.menu_tab_forward { m.set_text(tr!("标签页前进")); }
                if let Some(m) = &self.menu_recent_tabs { m.set_text(tr!("最近打开的标签页")); }
                if let Some(m) = &self.menu_lang {
                    let lang_label = if new_locale == Locale::En { "中文" } else { "English" };
                    m.set_text(lang_label);
                }
                if let Some(m) = &self.menu_scroll_speed { m.set_text(tr!("滚动速度")); }
                if let Some(m) = &self.menu_theme { m.set_text(tr!("主题")); }
                if let Some(m) = &self.menu_new_connection { m.set_text(tr!("新建连接")); }
                if let Some(m) = &self.menu_new_query { m.set_text(tr!("新建查询")); }
                if let Some(m) = &self.menu_import { m.set_text(tr!("导入配置")); }
                if let Some(m) = &self.menu_export { m.set_text(tr!("导出配置")); }
                if let Some(m) = &self.menu_ai { m.set_text(tr!("AI")); }
                if let Some(m) = &self.menu_ai_settings { m.set_text(tr!("AI 设置...")); }
                if let Some(m) = &self.menu_about { m.set_text(tr!("关于 FreeDB")); }
                if let Some(m) = &self.menu_quit { m.set_text(tr!("退出 FreeDB")); }
                // 主题子项是按创建时语言生成的，切语言后需要重建
                self.refresh_theme_menu();
                self.status_message = tr!("已切换为 {}", new_locale.display_name());
                self.status_level = StatusLevel::Success;
            }
        }
    }

pub(super) fn poll_background_tasks(&mut self) {
        // Poll schema load results
        let mut schema_index = 0;
        while schema_index < self.pending_schema_load.len() {
            let received = self.pending_schema_load[schema_index].try_recv();
            match received {
                Ok(message) => {
                    self.pending_schema_load.remove(schema_index);
                    match message.tables {
                    Ok(nodes) => {
                        for node in &nodes {
                            let is_view = matches!(node.node_type, ExplorerNodeType::View);
                            self.schema_cache.add_table(
                                &message.connection_id,
                                node.database.as_deref(),
                                node.schema.as_deref(),
                                node.name.clone(),
                                is_view,
                            );
                        }
                    }
                    Err(error) => {
                        self.status_message = tr!("加载 schema 数据失败: {}", error);
                    }
                    }
                }
                Err(TryRecvError::Empty) => {
                    schema_index += 1;
                }
                Err(TryRecvError::Disconnected) => {
                    self.pending_schema_load.remove(schema_index);
                }
            }
        }

        // Poll database list results
        let mut database_index = 0;
        while database_index < self.pending_database_list.len() {
            let received = self.pending_database_list[database_index].try_recv();
            match received {
                Ok(message) => {
                    self.pending_database_list.remove(database_index);
                    self.loading_connections.remove(&message.connection_id);
                    if let Ok(ref roots) = message.roots {
                        self.roots_by_connection.insert(message.connection_id.clone(), roots.clone());
                    }
                    match message.databases {
                        Ok(databases) => {
                            for db in &databases {
                                self.schema_cache.add_database(&message.connection_id, db.clone());
                            }
                            self.database_cache.insert(message.connection_id.clone(), databases);
                            self.active_connections.entry(message.connection_id).or_default();
                        }
                        Err(error) => {
                            self.status_message = tr!("获取数据库列表失败: {}", error);
                        }
                    }
                }
                Err(TryRecvError::Empty) => {
                    database_index += 1;
                }
                Err(TryRecvError::Disconnected) => {
                    self.pending_database_list.remove(database_index);
                }
            }
        }

        let mut tree_index = 0;
        while tree_index < self.pending_connection_tree.len() {
            let received = self.pending_connection_tree[tree_index].try_recv();
            match received {
                Ok(message) => {
                    self.pending_connection_tree.remove(tree_index);
                    self.loading_connections.remove(&message.connection_id);
                    match message.result {
                        Ok(nodes) => {
                            self.roots_by_connection
                                .insert(message.connection_id.clone(), nodes.clone());
                            self.active_connections.entry(message.connection_id.clone()).or_default();
                            self.selected_connection = Some(message.connection_id.clone());
                            self.selected_tree_item = Some(message.connection_id.clone());
                            // 双击打开连接后，数据库默认展开并加载子节点
                            self.expanded_nodes.insert(message.connection_id.clone());
                            self.ensure_metadata_cache(&message.connection_id);
                            self.spawn_schema_load(message.connection_id.clone());
                            let name = self.connection_name(&message.connection_id);
                            self.status_message = tr!("已刷新连接 {}", name);
                            self.request_list_databases(Some(message.connection_id.clone()));
                        }
                        Err(error) => {
                            self.status_message = tr!("加载连接失败: {}", error);
                        }
                    }
                }
                Err(TryRecvError::Empty) => {
                    tree_index += 1;
                }
                Err(TryRecvError::Disconnected) => {
                    self.pending_connection_tree.remove(tree_index);
                    self.loading_connections.clear();
                    self.status_message = tr!("加载连接中断").into();
                }
            }
        }

        {
            let mut pending = std::mem::take(&mut self.pending_node_children);
            pending.retain(|receiver| {
                match receiver.try_recv() {
                    Ok(message) => {
                        self.loading_nodes.remove(&message.node_id);
                        match message.result {
                            Ok(children) => {
                                for child in &children {
                                    match child.node_type {
                                        ExplorerNodeType::Database => {
                                            self.schema_cache.add_database(&child.connection_id, child.name.clone());
                                        }
                                        ExplorerNodeType::Schema => {
                                            self.schema_cache.add_schema(&child.connection_id, child.name.clone());
                                        }
                                        ExplorerNodeType::Table | ExplorerNodeType::View => {
                                            let is_view = matches!(child.node_type, ExplorerNodeType::View);
                                            self.schema_cache.add_table(
                                                &child.connection_id,
                                                child.database.as_deref(),
                                                child.schema.as_deref(),
                                                child.name.clone(),
                                                is_view,
                                            );
                                        }
                                        _ => {}
                                    }
                                }
                                // 展开库/schema 后，后台预取该库字段，加速后续补全
                                let prefetch_target = children
                                    .iter()
                                    .find(|child| {
                                        matches!(
                                            child.node_type,
                                            ExplorerNodeType::Table | ExplorerNodeType::View
                                        )
                                    })
                                    .and_then(|child| {
                                        child
                                            .database
                                            .clone()
                                            .map(|db| (child.connection_id.clone(), db))
                                    });
                                self.children_by_node.insert(message.node_id, children);
                                if let Some((connection_id, database)) = prefetch_target {
                                    self.prefetch_database_columns(connection_id, database);
                                }
                                self.status_message = tr!("已加载节点").into();
                            }
                            Err(error) => {
                                self.status_message = tr!("加载节点失败: {}", error);
                            }
                        }
                        false // remove from vec
                    }
                    Err(TryRecvError::Empty) => true,  // keep in vec
                    Err(TryRecvError::Disconnected) => {
                        self.loading_nodes.clear();
                        false // remove from vec
                    }
                }
            });
            self.pending_node_children = pending;
        }

        // 批量保存结果轮询
        let mut batch_index = 0;
        while batch_index < self.pending_batch_save_result.len() {
            let received = self.pending_batch_save_result[batch_index].try_recv();
            match received {
            Ok(result) => {
                self.pending_batch_save_result.remove(batch_index);
                // 保存完成：按发起保存的标签页回填，避免切页后清错表
                let saved_tab_is_active = matches!(
                    self.tabs.get(self.active_tab),
                    Some(WorkspaceTab::Table(tab)) if tab.id == result.tab_id
                );
                if let Some(WorkspaceTab::Table(tab)) = self
                    .tabs
                    .iter_mut()
                    .find(|t| matches!(t, WorkspaceTab::Table(t) if t.id == result.tab_id))
                {
                    if result.error.is_none() {
                        tab.pending_cell_changes.clear();
                    }
                    // 清除矩形选区
                    tab.cell_selection_anchor = None;
                    tab.cell_selection_current = None;
                    tab.cell_selection_typing = false;
                    tab.cell_selection_input.clear();
                    tab.cell_selection_drag_started = false;
                }
                if let Some(err) = &result.error {
                    self.status_message = tr!("执行失败: {}", err.clone());
                } else {
                    self.status_message = tr!("已保存 {} 处修改", result.success_count);
                    if saved_tab_is_active {
                        self.refresh_active_table_preview(false);
                    }
                }
                self.batch_save_saving = false;
                self.pending_batch_save = false;
            }
            Err(TryRecvError::Empty) => {
                batch_index += 1;
            }
            Err(TryRecvError::Disconnected) => {
                self.pending_batch_save_result.remove(batch_index);
            }
            }
        }

        let executions: Vec<_> = self.pending_query_executions.drain().collect();
        for (pending_tab_id, receiver) in executions {
            // 处理所有可用的消息
            let mut keep_receiver = true;
            let mut trigger_edit_context: Option<QueryEditContextTrigger> = None;
            loop {
                match receiver.try_recv() {
                    Ok(message) => {
                        let services = self.services.clone();
                        let db_kind = self.database_kind_for_connection(&message.connection_id);
                        if let Some(WorkspaceTab::Query(query_tab)) = self
                            .tabs
                            .iter_mut()
                            .find(|tab| matches!(tab, WorkspaceTab::Query(tab) if tab.id == message.tab_id))
                        {
                            match message.result {
                                Ok(result) => {
                                    // MongoDB `use <db>` 生效后同步标签页库名，
                                    // 后续手动执行的语句才会打到新库。
                                    if let Some(target) = result.switched_database.clone() {
                                        query_tab.database = Some(target);
                                    }
                                    query_tab.last_executed_sql = Some(message.sql.clone());
                                    query_tab.executed_statements.push(message.statement.clone());
                                    let elapsed_sec = result.elapsed_ms as f64 / 1000.0;

                                    let elapsed_text = format!("{:.3}s", elapsed_sec);
                                    if result.columns.is_empty() {
                                        // 非查询语句：在消息面板显示
                                        let affected = result.affected_rows.unwrap_or(0);
                                        let msg = format!(
                                            "{}\n> {}: {}\n> {}: {}",
                                            message.statement,
                                            tr!("受影响行数"),
                                            affected,
                                            tr!("耗时"),
                                            elapsed_text
                                        );
                                        query_tab.messages.push(msg);
                                        query_tab.open_bottom_panel();
                                    } else {
                                        // 查询语句：在消息面板显示 OK，同时保存结果到结果面板
                                        let msg = format!(
                                            "{}\n> OK\n> {}: {}",
                                            message.statement,
                                            tr!("耗时"),
                                            elapsed_text
                                        );
                                        query_tab.messages.push(msg);
                                        // 驱动层的提示（行数截断、Mongo 返回条数等）
                                        if let Some(note) = result.message.as_deref() {
                                            query_tab.messages.push(note.to_string());
                                        }
                                        // EXPLAIN 结果解析
                                        if message.is_explain {
                                            query_tab.explain_tree = Some(parse_explain_result(&result, db_kind));
                                            // MongoDB: 从结果中提取 JSON 存入专用字段
                                            if db_kind == DatabaseKind::MongoDb {
                                                if let Some(first_row) = result.rows.first() {
                                                    if let Some(QueryCellValue::Text(json)) = first_row.get("executionPlan") {
                                                        query_tab.query_explain_json = Some(json.clone());
                                                        query_tab.active_bottom_tab = QueryBottomTab::ExplainPlan;
                                                    }
                                                }
                                            }
                                        }
                                        // MongoDB EXPLAIN 结果只存入 JSON 视图，不加入结果表格
                                        let is_mongo_explain = message.is_explain && db_kind == DatabaseKind::MongoDb;
                                        if !is_mongo_explain {
                                            // 每次执行追加新的结果页，历史结果保留在标签里，可手动关闭；
                                            // 单条语句返回多个结果集时逐个展开成结果页
                                            let pushed = push_query_result_pages(
                                                query_tab,
                                                result,
                                                message.statement.clone(),
                                            );
                                            query_tab.run_result_count += pushed;
                                        }
                                        query_tab.open_bottom_panel();
                                    }
                                    if message.is_last {
                                        self.status_message = tr!("执行完成").into();
                                        if query_tab.run_result_count > 0 {
                                            query_tab.active_bottom_tab = QueryBottomTab::Results;
                                        }
                                        query_tab.cancel_flag = None;
                                        keep_receiver = false;
                                        // 只为本次执行产生的结果页准备编辑上下文触发器
                                        if query_tab.run_result_count > 0 {
                                            query_tab.edit_context_pending = true;
                                            let stmt_sql = query_tab.multi_statements
                                                .get(query_tab.selected_result_index)
                                                .cloned()
                                                .unwrap_or_else(|| message.statement.clone());
                                            trigger_edit_context = Some(QueryEditContextTrigger {
                                                tab_id: query_tab.id.clone(),
                                                sql: stmt_sql,
                                                connection_id: message.connection_id.clone(),
                                                database: query_tab.database.clone(),
                                                result_index: query_tab.selected_result_index,
                                                all_statements: query_tab.executed_statements.clone(),
                                            });
                                        }
                                        spawn_query_library_load(
                                            &mut self.pending_query_library,
                                            self.runtime.handle().clone(),
                                            &query_tab.id,
                                            self.query_library_epoch,
                                            &services,
                                            &message.connection_id,
                                        );
                                        break;
                                    }
                                }
                                Err(err) => {
                                    let text = if message.statement.is_empty() {
                                        err.clone()
                                    } else {
                                        format!("{}: {}", message.statement, err)
                                    };
                                    query_tab.messages.push(text);
                                    query_tab.active_bottom_tab = QueryBottomTab::Messages;
                                    query_tab.open_bottom_panel();
                                    // 取消不是失败：不标红、不记入 tab.error
                                    if message.cancelled {
                                        self.status_message = tr!("已停止执行").into();
                                    } else {
                                        query_tab.error = Some(err.clone());
                                        self.status_message = tr!("执行失败").into();
                                        self.status_level = StatusLevel::Error;
                                    }
                                    query_tab.cancel_flag = None;
                                    keep_receiver = false;
                                    spawn_query_library_load(
                                        &mut self.pending_query_library,
                                        self.runtime.handle().clone(),
                                        &query_tab.id,
                                        self.query_library_epoch,
                                        &services,
                                        &message.connection_id,
                                    );
                                    break;
                                }
                            }
                        }
                    }
                    Err(TryRecvError::Empty) => {
                        break;
                    }
                    Err(TryRecvError::Disconnected) => {
                        self.status_message = tr!("查询执行中断").into();
                        keep_receiver = false;
                        break;
                    }
                }
            }
            if keep_receiver {
                self.pending_query_executions
                    .insert(pending_tab_id, receiver);
            }
            if trigger_edit_context.is_some() {
                self.pending_query_edit_context = trigger_edit_context;
            }
        }

        // 编辑上下文的后台解析（EXECUTE 回查 / 残缺表名探测）
        self.poll_edit_context_resolve();

        // 查询执行完成后，检测是否为简单单表查询并初始化编辑上下文
        if let Some(trigger) = self.pending_query_edit_context.take() {
            self.try_init_query_edit_context(trigger);
        }

        // Poll query table definition (async: try_init_query_edit_context)
        self.poll_query_library();
        self.poll_query_definition();
        self.poll_autocomplete_columns();
        self.poll_column_prefetch();
        self.poll_metadata_cache_load();
        self.poll_query_batch_save();
        self.poll_structure_sql();
        self.poll_table_mutation();

        // 处理结果切换后的编辑上下文重新分析
        let pending_analysis: Vec<QueryEditContextTrigger> = self
            .tabs
            .iter()
            .filter_map(|tab| match tab {
                WorkspaceTab::Query(q) if q.pending_edit_context_analysis => {
                    let idx = q.selected_result_index;
                    let sql = q.multi_statements.get(idx).cloned()?;
                    let conn_id = q.connection_id.clone()?;
                    Some(QueryEditContextTrigger {
                        tab_id: q.id.clone(),
                        sql,
                        connection_id: conn_id,
                        database: q.database.clone(),
                        result_index: idx,
                        all_statements: q.executed_statements.clone(),
                    })
                }
                _ => None,
            })
            .collect();
        for trigger in pending_analysis {
            if let Some(WorkspaceTab::Query(tab)) = self
                .tabs
                .iter_mut()
                .find(|t| matches!(t, WorkspaceTab::Query(q) if q.id == trigger.tab_id))
            {
                tab.pending_edit_context_analysis = false;
            }
            self.try_init_query_edit_context(trigger);
        }

        // Poll table preview results (async: open_table_tab)
        let pending = std::mem::take(&mut self.pending_table_preview);
        for (preview_tab_id, receiver) in pending {
            match receiver.try_recv() {
                Ok(message) => {
                    let mut cache_update: Option<(TableRef, bool, TableDefinition)> = None;
                    if let Some(WorkspaceTab::Table(tab)) = self.tabs.iter_mut().find(|tab| {
                        matches!(tab, WorkspaceTab::Table(t) if t.id == message.tab_id)
                    }) {
                        // Table definition
                        match message.definition {
                            Some(Ok(ref def)) => {
                                tab.definition = Some(def.clone());
                                // 自增列默认勾选"使用默认值"
                                for col in &def.columns {
                                    if col.auto_increment {
                                        tab.generate_data_default_columns.insert(col.name.clone());
                                    }
                                }
                                if tab.error.is_some() {
                                    tab.error = None;
                                }
                                cache_update = Some((
                                    tab.table.clone(),
                                    tab.table.is_view,
                                    def.clone(),
                                ));
                            }
                            Some(Err(error)) => {
                                tab.error = Some(error);
                            }
                            None => {}
                        }

                        // Preview data
                        match message.preview {
                            Ok(preview) => {
                                let row_count = preview.rows.len();
                                let elapsed_ms = preview.elapsed_ms;
                                let filter_columns = if preview.columns.is_empty() {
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
                                        .unwrap_or_default()
                                } else {
                                    preview.columns.clone()
                                };
                                ensure_table_filter_column(
                                    &mut tab.preview_filter,
                                    &filter_columns,
                                );
                                tab.preview_column_widths =
                                    estimate_result_column_widths(&preview);
                                // 提取最后一条的 _id 用于 MongoDB 游标分页
                                if tab.database_kind == DatabaseKind::MongoDb {
                                    if let Some(last_row) = preview.rows.last() {
                                        if let Some(QueryCellValue::Text(oid)) = last_row.get("_id") {
                                            if tab.current_page >= tab.mongo_page_cursors.len() {
                                                tab.mongo_page_cursors.push(oid.clone());
                                            } else {
                                                tab.mongo_page_cursors[tab.current_page] = oid.clone();
                                            }
                                        }
                                    }
                                }
                                tab.preview = Some(preview);
                                update_filter_value_suggestions(tab);
                                tab.selected_preview_rows
                                    .retain(|index| *index < row_count);
                                if tab
                                    .selected_preview_row
                                    .is_some_and(|index| index >= row_count)
                                {
                                    tab.selected_preview_row = None;
                                }
                                if tab
                                    .selection_anchor_row
                                    .is_some_and(|index| index >= row_count)
                                {
                                    tab.selection_anchor_row = None;
                                }
                                normalize_preview_selection(tab);
                                if matches!(
                                    tab.editing_cell.as_ref(),
                                    Some(TableCellEditState {
                                        target: TableEditTarget::ExistingRow(index),
                                        ..
                                    }) if *index >= row_count
                                ) {
                                    tab.editing_cell = None;
                                }
                                if message.reloaded_definition && tab.error.is_some() && tab.definition.is_some() {
                                    tab.error = None;
                                } else if !message.reloaded_definition && tab.error.is_some() {
                                    tab.error = None;
                                }
                                self.status_message = tr!("表预览已刷新: {} 行, {} ms", row_count, elapsed_ms);
                                self.status_level = StatusLevel::Success;
                            }
                            Err(error) => {
                                tab.error = Some(error.to_string());
                                self.status_message = tr!("表预览刷新失败").into();
                                self.status_level = StatusLevel::Error;
                            }
                        }
                    }
                    if let Some((table_ref, is_view, definition)) = cache_update {
                        self.cache_table_definition(&table_ref, is_view, &definition);
                    }
                }
                Err(TryRecvError::Empty) => {
                    self.pending_table_preview.push((preview_tab_id, receiver));
                }
                Err(TryRecvError::Disconnected) => {
                    tracing::warn!(tab_id = %preview_tab_id, "表预览异步任务已断开");
                    if let Some(WorkspaceTab::Table(tab)) = self.tabs.iter_mut().find(|t| {
                        matches!(t, WorkspaceTab::Table(t) if t.id == preview_tab_id)
                    }) {
                        if tab.preview.is_none() && tab.error.is_none() {
                            tab.error = Some(tr!("加载失败：任务异常终止").into());
                        }
                    }
                }
            }
        }

        // Poll table summary results (async: OpenTableSummary)
        let pending = std::mem::take(&mut self.pending_table_summary);
        for (summary_tab_id, receiver) in pending {
            match receiver.try_recv() {
                Ok(message) => {
                    if let Some(WorkspaceTab::TableSummary(tab)) = self.tabs.iter_mut().find(|t| {
                        matches!(t, WorkspaceTab::TableSummary(ts) if ts.id == message.tab_id)
                    }) {
                        match message.result {
                            Ok(summaries) => {
                                tab.table_summaries = summaries;
                                tab.loading = false;
                                tab.renaming_row = None;
                            }
                            Err(error) => {
                                tab.loading = false;
                                self.status_message = error;
                                self.status_level = StatusLevel::Error;
                            }
                        }
                    }
                }
                Err(TryRecvError::Empty) => {
                    self.pending_table_summary.push((summary_tab_id, receiver));
                }
                Err(TryRecvError::Disconnected) => {
                    tracing::warn!(tab_id = %summary_tab_id, "表汇总异步任务已断开");
                    if let Some(WorkspaceTab::TableSummary(tab)) = self.tabs.iter_mut().find(|t| {
                        matches!(t, WorkspaceTab::TableSummary(ts) if ts.id == summary_tab_id)
                    }) {
                        tab.loading = false;
                        self.status_message = tr!("加载失败：任务异常终止").into();
                        self.status_level = StatusLevel::Error;
                    }
                }
            }
        }

        // Poll schema summary results (async: OpenTableSummary for PG)
        let pending = std::mem::take(&mut self.pending_schema_summary);
        for (schema_tab_id, receiver) in pending {
            match receiver.try_recv() {
                Ok(message) => {
                    if let Some(WorkspaceTab::SchemaSummary(tab)) = self.tabs.iter_mut().find(|t| {
                        matches!(t, WorkspaceTab::SchemaSummary(ts) if ts.id == message.tab_id)
                    }) {
                        match message.result {
                            Ok(schemas) => {
                                tab.schemas = schemas;
                                tab.loading = false;
                            }
                            Err(error) => {
                                tab.loading = false;
                                self.status_message = error;
                                self.status_level = StatusLevel::Error;
                            }
                        }
                    }
                }
                Err(TryRecvError::Empty) => {
                    self.pending_schema_summary.push((schema_tab_id, receiver));
                }
                Err(TryRecvError::Disconnected) => {
                    tracing::warn!(tab_id = %schema_tab_id, "模式列表异步任务已断开");
                    if let Some(WorkspaceTab::SchemaSummary(tab)) = self.tabs.iter_mut().find(|t| {
                        matches!(t, WorkspaceTab::SchemaSummary(ts) if ts.id == schema_tab_id)
                    }) {
                        tab.loading = false;
                        self.status_message = tr!("加载失败：任务异常终止").into();
                        self.status_level = StatusLevel::Error;
                    }
                }
            }
        }

        // Poll routine summary results (async: filter tab switch to Procedures/Functions)
        let pending = std::mem::take(&mut self.pending_routine_summary);
        for (routine_tab_id, receiver) in pending {
            match receiver.try_recv() {
                Ok(message) => {
                    if let Some(WorkspaceTab::TableSummary(tab)) = self.tabs.iter_mut().find(|t| {
                        matches!(t, WorkspaceTab::TableSummary(ts) if ts.id == message.tab_id)
                    }) {
                        match message.result {
                            Ok(summaries) => {
                                tab.routine_summaries = summaries;
                                tab.routines_loaded = true;
                                tab.loading = false;
                            }
                            Err(error) => {
                                tab.routines_loaded = true;
                                tab.loading = false;
                                self.status_message = error;
                                self.status_level = StatusLevel::Error;
                            }
                        }
                    }
                }
                Err(TryRecvError::Empty) => {
                    self.pending_routine_summary.push((routine_tab_id, receiver));
                }
                Err(TryRecvError::Disconnected) => {
                    tracing::warn!(tab_id = %routine_tab_id, "存储过程汇总异步任务已断开");
                    if let Some(WorkspaceTab::TableSummary(tab)) = self.tabs.iter_mut().find(|t| {
                        matches!(t, WorkspaceTab::TableSummary(ts) if ts.id == routine_tab_id)
                    }) {
                        tab.routines_loaded = true;
                        tab.loading = false;
                        self.status_message = tr!("加载失败：任务异常终止").into();
                        self.status_level = StatusLevel::Error;
                    }
                }
            }
        }

        // Poll routine definition results (async: OpenRoutine)
        let mut finished_tabs = Vec::new();
        for (tab_id, receiver) in &self.pending_routine_definition {
            match receiver.try_recv() {
                Ok(result) => {
                    if let Some(WorkspaceTab::Routine(tab)) = self.tabs.iter_mut().find(|t| {
                        matches!(t, WorkspaceTab::Routine(rt) if rt.id == result.tab_id)
                    }) {
                        tab.loading = false;
                        match result.result {
                            Ok(def) => tab.definition = Some(def),
                            Err(e) => tab.error = Some(e),
                        }
                    }
                    finished_tabs.push(tab_id.clone());
                }
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => {
                    tracing::warn!(tab_id = %tab_id, "存储过程定义异步任务已断开");
                    if let Some(WorkspaceTab::Routine(tab)) = self.tabs.iter_mut().find(|t| {
                        matches!(t, WorkspaceTab::Routine(rt) if rt.id == *tab_id)
                    }) {
                        tab.loading = false;
                        tab.error = Some(tr!("加载失败：任务异常终止").to_string());
                    }
                    finished_tabs.push(tab_id.clone());
                }
            }
        }
        for tab_id in finished_tabs {
            self.pending_routine_definition.remove(&tab_id);
        }

        // Poll DDL panel load results
        let mut finished_ddl = Vec::new();
        for (tab_id, receiver) in &self.pending_ddl_load {
            match receiver.try_recv() {
                Ok(result) => {
                    if let Some(WorkspaceTab::TableSummary(tab)) = self.tabs.iter_mut().find(|t| {
                        matches!(t, WorkspaceTab::TableSummary(ts) if ts.id == result.tab_id)
                    }) {
                        tab.ddl_loading = false;
                        match result.result {
                            Ok(text) => tab.ddl_text = Some(text),
                            Err(e) => tab.ddl_error = Some(e),
                        }
                    }
                    finished_ddl.push(tab_id.clone());
                }
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => {
                    if let Some(WorkspaceTab::TableSummary(tab)) = self.tabs.iter_mut().find(|t| {
                        matches!(t, WorkspaceTab::TableSummary(ts) if ts.id == *tab_id)
                    }) {
                        tab.ddl_loading = false;
                        tab.ddl_error = Some(tr!("加载失败：任务异常终止").to_string());
                    }
                    finished_ddl.push(tab_id.clone());
                }
            }
        }
        for tab_id in finished_ddl {
            self.pending_ddl_load.remove(&tab_id);
        }

        // 轮询文件加载异步结果
        if let Some((tab_id, rx)) = self.pending_file_load.take() {
            match rx.try_recv() {
                Ok(result) => {
                if let Some(WorkspaceTab::SlowQuery(state)) = self
                    .tabs
                    .iter_mut()
                    .find(|t| matches!(t, WorkspaceTab::SlowQuery(s) if s.id == tab_id))
                {
                    state.loading_file = false;
                    match result {
                        Ok((stats, entries, path)) => {
                            state.aggregated_stats = stats;
                            state.raw_entries = Some(entries);
                            state.raw_sort_key = None;
                            state.raw_sort_ascending = false;
                            state.raw_sorted_indices = Vec::new();
                            state.loaded_file_path = Some(path.display().to_string());
                            state.error_message = None;
                            state.selected_agg_index = None;
                            state.preview_agg_index = None;
                            state.preview_agg_cell_rect = None;
                        }
                        Err(e) => {
                            state.error_message = Some(e);
                        }
                    }
                }
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    self.pending_file_load = Some((tab_id, rx));
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    if let Some(WorkspaceTab::SlowQuery(state)) = self
                        .tabs
                        .iter_mut()
                        .find(|t| matches!(t, WorkspaceTab::SlowQuery(s) if s.id == tab_id))
                    {
                        state.loading_file = false;
                        state.error_message = Some(tr!("加载失败：任务异常终止").into());
                    }
                }
            }
        }

        self.poll_sql_dump();

        // 轮询查询历史异步刷新结果
        if let Some((tab_id, receiver)) = self.pending_query_history.take() {
            match receiver.try_recv() {
                Ok((result_tab_id, history)) => {
                    if let Some(WorkspaceTab::Query(tab)) = self.tabs.iter_mut().find(|t| {
                        matches!(t, WorkspaceTab::Query(q) if q.id == result_tab_id)
                    }) {
                        tab.history = history;
                        tab.history_loading = false;
                    }
                }
                Err(TryRecvError::Empty) => {
                    self.pending_query_history = Some((tab_id, receiver));
                }
                Err(TryRecvError::Disconnected) => {
                    if let Some(WorkspaceTab::Query(tab)) = self.tabs.iter_mut().find(|t| {
                        matches!(t, WorkspaceTab::Query(q) if q.id == tab_id)
                    }) {
                        tab.history_loading = false;
                    }
                }
            }
        }

        // 轮询集合统计信息懒加载结果
        for tab in self.tabs.iter_mut() {
            if let WorkspaceTab::TableSummary(ts) = tab {
                let receiver_arc = ts.stats_receiver.clone();
                if let Some(ref receiver) = receiver_arc {
                    let receiver = receiver.lock().unwrap();
                    loop {
                        match receiver.try_recv() {
                            Ok((coll_name, Ok(Some((count, data, index, total))))) => {
                                tracing::info!(collection = %coll_name, ?count, ?data, ?index, ?total, "收到集合统计");
                                if let Some(s) = ts.table_summaries.iter_mut().find(|s| s.name == coll_name) {
                                    s.row_count = count;
                                    s.data_size = data;
                                    s.index_size = index;
                                    s.total_size = total;
                                }
                                ts.pending_stats.remove(&coll_name);
                            }
                            Ok((coll_name, Ok(None))) => {
                                ts.pending_stats.remove(&coll_name);
                            }
                            Ok((coll_name, Err(e))) => {
                                tracing::warn!(collection = %coll_name, error = %e, "集合统计信息加载失败");
                                ts.pending_stats.remove(&coll_name);
                            }
                            Err(TryRecvError::Empty) => {
                                if ts.pending_stats.is_empty() {
                                    ts.stats_loading = false;
                                }
                                break;
                            }
                            Err(TryRecvError::Disconnected) => {
                                ts.stats_receiver = None;
                                ts.stats_loading = false;
                                ts.pending_stats.clear();
                                break;
                            }
                        }
                    }
                }
            }
        }

        // 轮询更新检查结果
        if let Some(receiver) = self.pending_update_check.take() {
            match receiver.try_recv() {
                Ok(Some(info)) => { self.update_state = Some(UpdateState::Available(info)); }
                Ok(None) => {} // 已是最新版本
                Err(TryRecvError::Empty) => { self.pending_update_check = Some(receiver); }
                Err(TryRecvError::Disconnected) => {}
            }
        }

        // 运行中定时检测新版本（每 30 分钟）
        const UPDATE_CHECK_INTERVAL: Duration = Duration::from_secs(30 * 60);
        if self.pending_update_check.is_none()
            && self.update_state.is_none()
            && self.last_update_check.map_or(true, |t| t.elapsed() >= UPDATE_CHECK_INTERVAL)
        {
            let (tx, rx) = mpsc::channel();
            let handle = self.runtime.handle().clone();
            handle.spawn(async move {
                let result = check_for_update().await;
                let _ = tx.send(result);
            });
            self.pending_update_check = Some(rx);
            self.last_update_check = Some(Instant::now());
        }

        // 轮询下载进度
        if let Some(receiver) = self.update_download_rx.take() {
            match receiver.try_recv() {
                Ok(UpdateEvent::Progress { downloaded, total }) => {
                    self.update_state = Some(UpdateState::Downloading { downloaded, total });
                    self.update_download_rx = Some(receiver);
                }
                Ok(UpdateEvent::Done(Ok(path))) => {
                    self.update_state = Some(UpdateState::ReadyToApply { file_path: path });
                }
                Ok(UpdateEvent::Done(Err(e))) => {
                    self.update_state = Some(UpdateState::Error(e));
                }
                Err(TryRecvError::Empty) => {
                    self.update_download_rx = Some(receiver);
                }
                Err(TryRecvError::Disconnected) => {
                    self.update_state = Some(UpdateState::Error(tr!("下载任务异常终止").to_string()));
                }
            }
        }

        // 定时打印各缓存大小，用于诊断内存持续增长
        const CACHE_STATS_INTERVAL: Duration = Duration::from_secs(60);
        if self.last_cache_stats_log.map_or(true, |t| t.elapsed() >= CACHE_STATS_INTERVAL) {
            self.log_cache_stats();
            self.last_cache_stats_log = Some(Instant::now());
        }
    }

    /// 打印各缓存当前大小（条数 + 估算字节数），转为 KB/MB/GB 可读格式
    pub(super) fn log_cache_stats(&self) {
        use std::mem::size_of;

        let mut rows: Vec<(String, usize, usize)> = Vec::new();

        // 连接树缓存：roots + children 节点
        let roots_entries = self.roots_by_connection.len();
        let roots_bytes = self.roots_by_connection.values().map(|nodes| {
            nodes.len() * size_of::<ExplorerNode>()
                + nodes.iter().map(|n| n.id.len() + n.name.len()).sum::<usize>()
        }).sum::<usize>();
        rows.push(("roots_by_connection".to_string(), roots_entries, roots_bytes));

        let children_entries = self.children_by_node.len();
        let children_bytes = self.children_by_node.values().map(|nodes| {
            nodes.len() * size_of::<ExplorerNode>()
                + nodes.iter().map(|n| n.id.len() + n.name.len()).sum::<usize>()
        }).sum::<usize>();
        rows.push(("children_by_node".to_string(), children_entries, children_bytes));

        // 展开/活跃状态集合
        let expanded_bytes = self.expanded_nodes.iter().map(|s| s.len()).sum::<usize>();
        rows.push(("expanded_nodes".to_string(), self.expanded_nodes.len(), expanded_bytes));

        let active_entries = self.active_connections.len();
        let active_bytes = self.active_connections.values().map(|set| {
            set.iter().map(|s| s.len()).sum::<usize>()
        }).sum::<usize>();
        rows.push(("active_connections".to_string(), active_entries, active_bytes));

        // 数据库列表缓存
        let db_entries = self.database_cache.len();
        let db_bytes = self.database_cache.values().map(|dbs| {
            dbs.iter().map(|s| s.len()).sum::<usize>()
        }).sum::<usize>();
        rows.push(("database_cache".to_string(), db_entries, db_bytes));

        // schema 元数据缓存（表名/库名/模式名/列定义）
        let schema_bytes = self.schema_cache.estimated_bytes();
        rows.push(("schema_cache".to_string(), self.schema_cache.len(), schema_bytes));

        // 加载中状态集合
        let loading_bytes = self.loading_nodes.iter().map(|s| s.len()).sum::<usize>();
        rows.push(("loading_nodes".to_string(), self.loading_nodes.len(), loading_bytes));

        // 标签页：查询结果/预览/历史等
        let tab_entries = self.tabs.len();
        let tab_bytes = self.tabs.iter().map(|t| t.estimated_bytes()).sum::<usize>();
        rows.push(("tabs(query_results)".to_string(), tab_entries, tab_bytes));

        // 运行日志缓冲
        let log_entries = self.log_buffer.lock().map(|b| b.len()).unwrap_or(0);
        let log_bytes = self.log_buffer.lock().map(|b| b.iter().map(|s| s.len()).sum::<usize>()).unwrap_or(0);
        rows.push(("log_buffer".to_string(), log_entries, log_bytes));

        // 总条目数与总字节数
        let total_entries: usize = rows.iter().map(|(_, n, _)| n).sum();
        let total_bytes: usize = rows.iter().map(|(_, _, b)| b).sum();

        let fmt = |bytes: usize| -> String {
            if bytes >= 1024 * 1024 * 1024 {
                format!("{:.2} GB", bytes as f64 / (1024.0 * 1024.0 * 1024.0))
            } else if bytes >= 1024 * 1024 {
                format!("{:.2} MB", bytes as f64 / (1024.0 * 1024.0))
            } else if bytes >= 1024 {
                format!("{:.2} KB", bytes as f64 / 1024.0)
            } else {
                format!("{bytes} B")
            }
        };

        let mut lines = Vec::new();
        lines.push(format!("==== 缓存大小统计 (总条目 {} / 总估算 {} ) ====", total_entries, fmt(total_bytes)));
        for (name, entries, bytes) in rows {
            lines.push(format!("  {name:<28} {:>6} 条  {:>10}", entries, fmt(bytes)));
        }
        for line in lines {
            tracing::info!("[mem] {}", line);
        }
    }

pub(super) fn poll_tree_rename(&mut self) {
        let Some(ref mut rename) = self.tree_rename else { return };
        let Some((ref _conn_id, ref _action, ref rx)) = rename.pending else { return };
        match rx.try_recv() {
            Ok(Ok(())) => {
                let node_id = rename.node_id.clone();
                let new_name = rename.edit_value.clone();
                self.tree_rename = None;
                self.status_message = tr!("操作成功").into();
                // 直接更新树节点名称，不刷新整个父节点
                for nodes in self.roots_by_connection.values_mut() {
                    if let Some(node) = nodes.iter_mut().find(|n| n.id == node_id) {
                        node.name = new_name.clone();
                        break;
                    }
                }
                for nodes in self.children_by_node.values_mut() {
                    if let Some(node) = nodes.iter_mut().find(|n| n.id == node_id) {
                        node.name = new_name.clone();
                        break;
                    }
                }
            }
            Ok(Err(e)) => {
                self.tree_rename.as_mut().unwrap().pending = None;
                self.status_message = tr!("操作失败: {}", e);
                self.status_level = StatusLevel::Error;
            }
            Err(mpsc::TryRecvError::Empty) => {}
            Err(mpsc::TryRecvError::Disconnected) => {
                self.tree_rename.as_mut().unwrap().pending = None;
            }
        }
    }

pub(super) fn poll_sql_dump(&mut self) {
        let Some(task) = self.sql_dump_task.as_mut() else { return };
        let mut finished: Option<Result<(), String>> = None;
        loop {
            match task.receiver.try_recv() {
                Ok(SqlDumpEvent::Progress(progress)) => {
                    task.progress = progress;
                }
                Ok(SqlDumpEvent::Done(result)) => {
                    finished = Some(result);
                    break;
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => break,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    finished = Some(Err(tr!("转储任务异常终止").to_string()));
                    break;
                }
            }
        }
        let Some(result) = finished else { return };
        let (cancelled, path) = self
            .sql_dump_task
            .as_ref()
            .map(|task| {
                (
                    task.cancel.load(std::sync::atomic::Ordering::Relaxed),
                    task.path.clone(),
                )
            })
            .unwrap_or((false, std::path::PathBuf::new()));
        self.sql_dump_task = None;
        if cancelled && result.is_err() {
            self.status_level = StatusLevel::Success;
            self.status_message = tr!("已取消转储").into();
            return;
        }
        match result {
            Ok(()) => {
                self.status_level = StatusLevel::Success;
                self.status_message = tr!("转储已保存到 {}", path.display()).into();
            }
            Err(error) => {
                self.status_level = StatusLevel::Error;
                self.status_message = tr!("转储失败: {}", error).into();
            }
        }
    }

pub(super) fn handle_tab_action(&mut self, ctx: &egui::Context, action: TabUiAction) {
        match action {
            TabUiAction::None => {}
            TabUiAction::ConnectionChanged {
                connection_id,
            } => {
                if let Some(ref cid) = connection_id {
                    self.services.clear_user_disconnect(cid);
                    self.active_connections.entry(cid.clone()).or_default();
                    self.ensure_metadata_cache(cid);
                    let connected = self.services.connection_status(cid).state
                        == core_domain::ConnectionState::Connected;
                    if !connected || !self.database_cache.contains_key(cid) {
                        self.request_list_databases(Some(cid.clone()));
                    }
                    self.spawn_schema_load(cid.clone());
                }
                // 切换连接后旧会话的连接/事务不应继续存在
                if let Some(WorkspaceTab::Query(tab)) = self.tabs.get(self.active_tab) {
                    let tab_id = tab.id.clone();
                    self.services.evict_session(&tab_id);
                }
                // Update active query tab
                if let Some(WorkspaceTab::Query(tab)) = self.tabs.get_mut(self.active_tab) {
                    tab.database = None;
                    if let Some(ref cid) = connection_id {
                            self.query_library_epoch = self.query_library_epoch.wrapping_add(1);
                        let (history, saved_queries, all_saved_queries) =
                            load_query_library(&self.services, cid);
                        tab.history = history;
                        tab.saved_queries = saved_queries;
                        tab.all_saved_queries = all_saved_queries;
                    } else {
                        tab.history.clear();
                        tab.saved_queries.clear();
                        tab.all_saved_queries = self.services.list_all_saved_queries().unwrap_or_default();
                    }
                }
            }
            TabUiAction::ExecuteQuery(mode) => self.execute_current_query(mode),
            TabUiAction::ExecuteQueryUnlimited => self.execute_last_query_unlimited(),
            TabUiAction::RefreshQueryResult => self.refresh_active_result(),
            TabUiAction::ExplainQuery(mode) => self.execute_explain_query(mode),
            TabUiAction::StopExecution => {
                // 只置位，不丢弃标志：收尾消息到达后才清空，避免取消未完成就能再次执行
                if let Some(WorkspaceTab::Query(query_tab)) = self.tabs.get_mut(self.active_tab) {
                    query_tab.request_cancel();
                }
                self.status_message = tr!("已停止执行").into();
            }
            TabUiAction::ExportActiveResult(format) => self.export_active_result(format),
            TabUiAction::CopyTextToClipboard {
                text,
                status_message,
            } => {
                ctx.copy_text(text);
                self.status_message = status_message;
            }
            TabUiAction::RefreshQueryHistory => {
                let Some(WorkspaceTab::Query(tab)) = self.tabs.get_mut(self.active_tab) else {
                    return;
                };
                if tab.history_loading {
                    return;
                }
                let tab_id = tab.id.clone();
                tab.history_loading = true;
                let services = self.services.clone();
                let handle = self.runtime.handle().clone();
                let (sender, receiver) = mpsc::channel();
                self.pending_query_history = Some((tab_id.clone(), receiver));
                // 本地历史查询很快，保证 spinner 至少显示一小段，避免一闪而过
                let started_at = std::time::Instant::now();
                handle.spawn(async move {
                    let history = services.list_all_query_history(500).unwrap_or_default()
                        .into_iter()
                        .map(|e| (e.connection_id, e.sql_text, e.executed_at, e.elapsed_ms, e.success))
                        .collect();
                    let elapsed_ms = started_at.elapsed().as_millis();
                    if elapsed_ms < 350 {
                        tokio::time::sleep(std::time::Duration::from_millis(350 - elapsed_ms as u64)).await;
                    }
                    let _ = sender.send((tab_id, history));
                });
            }
            TabUiAction::OpenSaveQueryDialog(connection_id) => {
                self.open_save_query_dialog(&connection_id);
            }
            TabUiAction::UpdateSelectedSavedQuery(connection_id) => {
                self.update_selected_saved_query(&connection_id);
            }
            TabUiAction::ShowStatusError(msg) => {
                self.status_level = StatusLevel::Error;
                self.status_message = msg.into();
            }
            TabUiAction::OpenRenameSavedQueryDialog(entry) => {
                self.open_rename_saved_query_dialog(&entry);
            }
            TabUiAction::PromptDeleteSavedQuery(entry) => {
                self.request_delete_saved_query(&entry);
            }
            TabUiAction::RefreshActiveTable { reload_definition } => {
                // 排序/翻页/筛选都会重建预览，行索引随之变化；有未保存的单元格修改时
                // 必须先保存，否则这些修改会被静默丢弃。
                if let Some(WorkspaceTab::Table(tab)) = self.tabs.get(self.active_tab)
                    && !tab.pending_cell_changes.is_empty()
                {
                    self.status_level = StatusLevel::Error;
                    self.status_message =
                        tr!("有未保存的修改，请先保存后再刷新、排序或翻页").into();
                    return;
                }
                self.pending_refresh_active_table = Some(reload_definition);
                ctx.request_repaint();
            }
            TabUiAction::RecordFilterHistory {
                connection_id,
                database,
                schema,
                table,
                state,
            } => {
                self.record_table_filter_history(
                    &connection_id, &database, &schema, &table, &state,
                );
                self.pending_refresh_active_table = Some(false);
                ctx.request_repaint();
            }
            TabUiAction::RecordSortHistory {
                connection_id,
                database,
                schema,
                table,
                state,
            } => {
                self.record_table_sort_history(
                    &connection_id, &database, &schema, &table, &state,
                );
                self.pending_refresh_active_table = Some(false);
                ctx.request_repaint();
            }
            TabUiAction::ToggleFilterHistory => {
                self.is_filter_history_open = !self.is_filter_history_open;
                self.is_sort_history_open = false;
                ctx.request_repaint();
            }
            TabUiAction::ToggleSortHistory => {
                self.is_sort_history_open = !self.is_sort_history_open;
                self.is_filter_history_open = false;
                ctx.request_repaint();
            }
            TabUiAction::SavePendingCellChanges => {
                // Commit current edit if changed, then show dialog
                if let Some(WorkspaceTab::Table(tab)) = self.tabs.get_mut(self.active_tab) {
                    if let Some(edit) = tab.editing_cell.take() {
                        if edit.value != edit.original_value || edit.is_null != edit.original_is_null {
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
                }
                self.pending_batch_save = true;
            }
            TabUiAction::CancelPendingCellChanges => {
                if let Some(WorkspaceTab::Table(tab)) = self.tabs.get_mut(self.active_tab) {
                    tab.editing_cell = None;
                    tab.pending_cell_changes.clear();
                    // 清除矩形选区状态，防止 sync_cell_selection_to_pending 重新填充变更
                    tab.cell_selection_anchor = None;
                    tab.cell_selection_current = None;
                    tab.cell_selection_typing = false;
                    tab.cell_selection_input.clear();
                    tab.cell_selection_is_null = false;
                    tab.cell_selection_drag_started = false;
                    self.refresh_active_table_preview(false);
                }
            }
            TabUiAction::SaveQueryTabCellChanges => {
                // 提交当前编辑，然后显示确认弹窗
                if let Some(WorkspaceTab::Query(tab)) = self.tabs.get_mut(self.active_tab) {
                    if let Some(ref mut ctx) = tab.edit_context {
                        if let Some(edit) = ctx.editing_cell.take() {
                            if edit.value != edit.original_value || edit.is_null != edit.original_is_null {
                                if let TableEditTarget::ExistingRow(row_index) = edit.target {
                                    ctx.pending_cell_changes.insert(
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
                            }
                        }
                    }
                }
                self.pending_query_batch_save = true;
            }
            TabUiAction::CancelQueryTabCellChanges => {
                if let Some(WorkspaceTab::Query(tab)) = self.tabs.get_mut(self.active_tab) {
                    if let Some(ref mut ctx) = tab.edit_context {
                        ctx.editing_cell = None;
                        ctx.pending_cell_changes.clear();
                    }
                    let sel = tab.current_selections_mut();
                    sel.cell_selection_anchor = None;
                    sel.cell_selection_current = None;
                    sel.cell_selection_typing = false;
                    sel.cell_selection_input.clear();
                    sel.cell_selection_is_null = false;
                }
            }
            TabUiAction::EnableManualQueryEdit(table_name) => {
                // 用户手动指定表名启用编辑
                let connection_id;
                let database;
                let source_sql;
                let tab_id;
                let result_index;
                {
                    let Some(WorkspaceTab::Query(tab)) = self.tabs.get_mut(self.active_tab) else { return };
                    connection_id = match tab.connection_id.clone() {
                        Some(id) => id,
                        None => return,
                    };
                    database = tab.database.clone();
                    source_sql = tab.multi_statements
                        .get(tab.selected_result_index)
                        .cloned()
                        .unwrap_or_default();
                    tab_id = tab.id.clone();
                    result_index = tab.selected_result_index;
                    tab.manual_edit_prompt = false;
                }
                let db_kind = self.database_kind_for_connection(&connection_id);
                // 解析 schema.table
                let (schema, t_name) = if let Some(dot_pos) = table_name.rfind('.') {
                    (Some(table_name[..dot_pos].to_string()), table_name[dot_pos + 1..].to_string())
                } else {
                    (None, table_name.clone())
                };
                let table_ref = TableRef {
                    connection_id: connection_id.clone(),
                    database: database.clone(),
                    schema,
                    table: t_name,
                    is_view: false,
                };
                // 异步加载表定义
                let tr_clone = table_ref.clone();
                let sk_clone = source_sql.clone();
                // 创建编辑上下文（手动启用时立即显示）
                if let Some(WorkspaceTab::Query(tab)) = self.tabs.iter_mut().find(|t| {
                    matches!(t, WorkspaceTab::Query(q) if q.id == tab_id)
                }) {
                    tab.edit_context = Some(QueryEditContext {
                        table_ref: table_ref.clone(),
                        database_kind: db_kind,
                        definition: None,
                        source_sql,
                        editing_cell: None,
                        pending_cell_changes: BTreeMap::new(),
                        committed_edit_this_frame: false,
                        deferred_save_action: false,
                    });
                }
                let services = self.services.clone();
                let handle = self.runtime.handle().clone();
                let (sender, receiver) = mpsc::channel();
                self.pending_query_definition.push(receiver);
                handle.spawn(async move {
                    let definition = services
                        .load_table_definition(&table_ref)
                        .await
                        .map_err(|error| error.to_string());
                    let _ = sender.send(QueryDefinitionLoadResult {
                        tab_id,
                        result_index,
                        definition,
                        table_ref: tr_clone,
                        db_kind,
                        source_sql: sk_clone,
                    });
                });
            }
            TabUiAction::SavePendingInsertRow => self.save_pending_insert_row(),
            TabUiAction::DeleteActiveTableRows(row_indices) => {
                self.request_delete_active_table_rows(row_indices);
            }
            TabUiAction::CopyActiveTableRowsAsInsert(row_indices) => {
                self.copy_active_table_rows_as_insert(ctx, &row_indices, false);
            }
            TabUiAction::CopyActiveTableRowsAsInsertWithoutPk(row_indices) => {
                self.copy_active_table_rows_as_insert(ctx, &row_indices, true);
            }
            TabUiAction::CopyActiveTableRowsAsUpdate(row_indices) => {
                self.copy_active_table_rows_as_update(ctx, &row_indices);
            }
            TabUiAction::CopyActiveTableRowsAsTsv(row_indices, include_header) => {
                self.copy_active_table_rows_as_tsv(ctx, &row_indices, include_header);
            }
            TabUiAction::CopyActiveTableRowsAsJson(row_indices) => {
                self.copy_active_table_rows_as_json(ctx, &row_indices);
            }
            TabUiAction::CopyQueryRowsAsTsv(row_indices, columns, include_header) => {
                let result = match self.tabs.get(self.active_tab) {
                    Some(WorkspaceTab::Query(tab)) => tab.result.as_ref(),
                    Some(WorkspaceTab::Table(tab)) => tab.preview.as_ref(),
                    _ => None,
                };
                if let Some(result) = result {
                    let mut lines: Vec<String> = Vec::new();
                    if include_header {
                        lines.push(columns.join("\t"));
                    }
                    for &row_index in &row_indices {
                        if let Some(row) = result.rows.get(row_index) {
                            let line: Vec<String> = columns
                                .iter()
                                .map(|col| row.get(col).map(|v| v.as_text().unwrap_or_default().to_string()).unwrap_or_default())
                                .collect();
                            lines.push(line.join("\t"));
                        }
                    }
                    ctx.copy_text(lines.join("\n"));
                    self.status_message = if row_indices.len() > 1 {
                        tr!("已复制 {} 条记录", row_indices.len())
                    } else {
                        tr!("已复制数据").into()
                    };
                }
            }
            TabUiAction::CopyQueryRowsAsJson(row_indices, columns) => {
                let result = match self.tabs.get(self.active_tab) {
                    Some(WorkspaceTab::Query(tab)) => tab.result.as_ref(),
                    Some(WorkspaceTab::Table(tab)) => tab.preview.as_ref(),
                    _ => None,
                };
                if let Some(result) = result {
                    let json_rows: Vec<serde_json::Value> = row_indices
                        .iter()
                        .filter_map(|&row_index| result.rows.get(row_index))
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
                    self.status_message = tr!("已复制为 JSON").into();
                }
            }
            TabUiAction::CopyColumnData(values) => {
                let text = values.join("\n");
                ctx.copy_text(text);
                self.status_message = tr!("已复制列数据").into();
            }
            TabUiAction::CopyColumnAsInCondition(values, col_type) => {
                let need_quote = col_type.as_deref().map_or(true, |dt| !is_numeric_type(dt));
                let items: Vec<String> = values.iter()
                    .map(|s| {
                        if need_quote {
                            format!("'{}'", s.replace('\'', "''"))
                        } else {
                            s.clone()
                        }
                    })
                    .collect();
                let text = format!("IN (\n{}\n)", items.join(",\n"));
                ctx.copy_text(text);
                self.status_message = tr!("已复制 IN 条件").into();
            }
            TabUiAction::NewQueryFromTable {
                connection_id,
                database,
                schema,
                table,
            } => {
                let kind = self.database_kind_for_connection(&connection_id);
                let sql = if kind == DatabaseKind::MongoDb {
                    format!("db.{table}.find({{}}).limit(100);\n")
                } else {
                    let from_clause = match kind {
                        DatabaseKind::Postgres => {
                            match &schema {
                                Some(s) => format!("{s}.{table}"),
                                None => table.to_string(),
                            }
                        }
                        _ => table.to_string(),
                    };
                    format!("SELECT *\nFROM {from_clause}\nLIMIT 100;\n")
                };
                self.create_query_tab(Some(connection_id), database, Some(sql));
                self.record_recent_tab();
            }
            TabUiAction::OpenSqlInNewQuery {
                connection_id,
                database,
                sql,
            } => {
                self.create_query_tab(Some(connection_id), database, Some(sql));
                self.record_recent_tab();
            }
            TabUiAction::OpenTableDdl {
                connection_id,
                database,
                schema,
                table,
                is_view,
            } => {
                let node = ExplorerNode {
                    id: format!("{connection_id}::{table}"),
                    connection_id,
                    name: table,
                    node_type: if is_view {
                        ExplorerNodeType::View
                    } else {
                        ExplorerNodeType::Table
                    },
                    parent_id: None,
                    database,
                    schema,
                    expandable: false,
                    loaded: true,
                };
                self.open_table_ddl(&node);
            }
            TabUiAction::OpenTableData {
                connection_id,
                database,
                schema,
                table,
                is_view,
            } => {
                let node = ExplorerNode {
                    id: format!("{connection_id}::{table}"),
                    connection_id,
                    name: table,
                    node_type: if is_view {
                        ExplorerNodeType::View
                    } else {
                        ExplorerNodeType::Table
                    },
                    parent_id: None,
                    database,
                    schema,
                    expandable: false,
                    loaded: true,
                };
                self.open_table_tab(&node, true, false);
            }
            TabUiAction::ExecuteStructureSql(sql) => {
                // ALTER TABLE 可能很慢（大表/元数据锁），放到后台执行，避免 UI 卡死
                if !self.pending_structure_sql.is_empty() {
                    self.status_message = tr!("正在应用表结构变更...").into();
                    return;
                }
                let Some(WorkspaceTab::Table(tab)) = self.tabs.get(self.active_tab) else {
                    return;
                };
                let connection_id = tab.table.connection_id.clone();
                let database = tab.table.database.clone();
                let tab_id = tab.id.clone();
                let services = self.services.clone();
                let handle = self.runtime.handle().clone();
                let (sender, receiver) = mpsc::channel();
                self.pending_structure_sql.push((tab_id, receiver));
                self.status_message = tr!("正在应用表结构变更...").into();
                handle.spawn(async move {
                    let result = services
                        .execute_sql_no_history(QueryExecution {
                            connection_id,
                            database,
                            sql,
                        })
                        .await
                        .map(|_| ())
                        .map_err(|error| error.to_string());
                    let _ = sender.send(result);
                });
            }
            TabUiAction::LoadSavedQuery(connection_id) => {
                self.services.clear_user_disconnect(&connection_id);
                self.active_connections.entry(connection_id.clone()).or_default();
                self.ensure_metadata_cache(&connection_id);
                let connected = self.services.connection_status(&connection_id).state
                    == core_domain::ConnectionState::Connected;
                if !connected || !self.database_cache.contains_key(&connection_id) {
                    self.request_list_databases(Some(connection_id.clone()));
                }
                self.spawn_schema_load(connection_id.clone());
                // 查询库改为后台加载：历史最多 500 条，同步读 SQLite 会卡住 UI 线程
                let tab_id = self.tabs.get(self.active_tab).and_then(|tab| match tab {
                    WorkspaceTab::Query(query) => Some(query.id.clone()),
                    _ => None,
                });
                if let Some(tab_id) = tab_id {
                    self.query_library_epoch = self.query_library_epoch.wrapping_add(1);
                    let epoch = self.query_library_epoch;
                    let services = self.services.clone();
                    spawn_query_library_load(
                        &mut self.pending_query_library,
                        self.runtime.handle().clone(),
                        &tab_id,
                        epoch,
                        &services,
                        &connection_id,
                    );
                }
                self.record_recent_tab();
            }
            TabUiAction::CreateTableExecute => {
                self.execute_create_table();
            }
            TabUiAction::GenerateData => {
                let is_running = self.tabs.get(self.active_tab).map_or(false, |t| {
                    matches!(t, WorkspaceTab::Table(t) if t.generate_data_running)
                });
                if is_running {
                    self.stop_generate_data();
                } else {
                    self.start_generate_data();
                }
            }
            TabUiAction::ReorderSavedQueries(updates) => {
                if let Err(e) = self.services.update_saved_query_sort_orders(&updates) {
                    self.status_message = tr!("保存排序失败: {}", e);
                } else {
                    // 重新加载当前标签页的保存查询列表
                    if let Some(WorkspaceTab::Query(tab)) = self.tabs.get_mut(self.active_tab) {
                        let connection_id = tab.connection_id.clone().unwrap_or_default();
                        self.query_library_epoch = self.query_library_epoch.wrapping_add(1);
                        let (_, saved_queries, all_saved_queries) = load_query_library(&self.services, &connection_id);
                        tab.saved_queries = saved_queries;
                        tab.all_saved_queries = all_saved_queries;
                    }
                }
            }
            TabUiAction::MoveSavedQuery { id, target_connection_id, target_database } => {
                // 读取当前 sql_text 保持内容不变
                let sql_text = self.tabs.get(self.active_tab)
                    .and_then(|t| match t {
                        WorkspaceTab::Query(tab) => tab.all_saved_queries.iter().find(|e| e.id == id).map(|e| e.sql_text.clone()),
                        _ => None,
                    });
                if let Some(sql_text) = sql_text {
                    let result = self.services.update_saved_query(&id, &sql_text, &target_connection_id, target_database.as_deref());
                    match result {
                        Ok(()) => {
                            // 归一 sort_order：把移动的查询排到目标分组末尾，避免冲突
                            let all = self.services.list_all_saved_queries().unwrap_or_default();
                            let mut group: Vec<(String, i32)> = all.iter()
                                .filter(|e| e.connection_id == target_connection_id && e.database == target_database)
                                .map(|e| (e.id.clone(), e.sort_order))
                                .collect();
                            group.sort_by_key(|(_, so)| *so);
                            group.retain(|(gid, _)| gid != &id); // 移动项独立出来
                            let mut updates: Vec<(String, i32)> = group.iter().enumerate()
                                .map(|(i, (gid, _))| (gid.clone(), i as i32))
                                .collect();
                            updates.push((id.clone(), group.len() as i32)); // 放到目标分组末尾
                            let _ = self.services.update_saved_query_sort_orders(&updates);
                            self.status_message = tr!("已移动保存查询").into();
                            if let Some(WorkspaceTab::Query(tab)) = self.tabs.get_mut(self.active_tab) {
                                let connection_id = tab.connection_id.clone().unwrap_or_default();
                                self.query_library_epoch = self.query_library_epoch.wrapping_add(1);
                                let (_, saved_queries, all_saved_queries) = load_query_library(&self.services, &connection_id);
                                tab.saved_queries = saved_queries;
                                tab.all_saved_queries = all_saved_queries;
                            }
                        }
                        Err(e) => self.status_message = tr!("移动查询失败: {}", e).into(),
                    }
                }
            }
            TabUiAction::SaveSavedQueryTreeState(keys) => {
                let json = serde_json::to_string(&keys).unwrap_or_default();
                let _ = self.services.save_ui_state("saved_queries_tree_expanded", &json);
            }
            TabUiAction::SaveTreeOrder(updates) => {
                if let Err(e) = self.services.update_tree_orders(&updates) {
                    self.status_message = tr!("保存排序失败: {}", e);
                }
            }
            TabUiAction::LoadFile(path) => {
                let Some(tab_id) = (match self.tabs.get_mut(self.active_tab) {
                    Some(WorkspaceTab::SlowQuery(state)) => {
                        state.loading_file = true;
                        state.error_message = None;
                        Some(state.id.clone())
                    }
                    _ => None,
                }) else {
                    return;
                };
                let sort_by = if let Some(WorkspaceTab::SlowQuery(state)) = self.tabs.get(self.active_tab) {
                    state.sort_by
                } else {
                    slowlog_parser::SortBy::TotalTime
                };
                let (sender, receiver) = mpsc::channel();
                self.pending_file_load = Some((tab_id, receiver));
                self.runtime.spawn_blocking(move || {
                    let result = (|| -> Result<_, String> {
                        // 慢日志会整文件读入内存并逐条保留 SQL 文本；超过上限直接拒绝，
                        // 避免 GUI 进程被几百 MB 的日志撑爆。
                        let size = std::fs::metadata(&path).map(|meta| meta.len()).unwrap_or(0);
                        if size > MAX_SLOW_LOG_BYTES {
                            return Err(tr!(
                                "慢日志文件超过 {} MB，请先切分后再分析",
                                MAX_SLOW_LOG_BYTES / 1024 / 1024
                            ));
                        }
                        let content = std::fs::read_to_string(&path)
                            .map_err(|e| format!("{}: {}", tr!("读取文件失败"), e))?;
                        let entries = slowlog_parser::parse_slow_log(&content)
                            .map_err(|e| e.to_string())?;
                        let mut stats = slowlog_parser::aggregate(&entries);
                        slowlog_parser::sort_stats(&mut stats, sort_by);
                        Ok((stats, entries, path))
                    })();
                    let _ = sender.send(result);
                });
            }
            TabUiAction::AiOptimizeStatement(sql) => self.execute_ai_action(ai_service::prompt::AiAction::Optimize, Some(sql)),
            TabUiAction::AiExplainStatement(sql) => self.execute_ai_action(ai_service::prompt::AiAction::Explain, Some(sql)),
            TabUiAction::AiDataQuality => self.execute_ai_action(ai_service::prompt::AiAction::DataQuality, None),
            TabUiAction::AiDataAnalysis => self.execute_ai_action(ai_service::prompt::AiAction::DataAnalysis, None),
            TabUiAction::SwitchAiModel(index) => {
                self.ai_model_store.set_active(index);
                let _ = self.services.save_ui_state("ai_model_store", &self.ai_model_store.to_json());
                self.status_message = tr!("已切换模型").to_string();
            }
            TabUiAction::OpenAiSettings => {
                self.ai_settings_editing_index = self.ai_model_store.active_index;
                self.is_ai_settings_open = true;
            }
            TabUiAction::OpenAiChat => {
                if let Some(WorkspaceTab::Query(tab)) = self.tabs.get_mut(self.active_tab) {
                    tab.open_bottom_panel();
                    tab.active_bottom_tab = QueryBottomTab::AiChat;
                }
            }
            TabUiAction::SetDdlPanelExpanded(expanded) => {
                self.ddl_panel_default_expanded = expanded;
                let _ = self.services.save_ui_state(
                    "ddl_panel_expanded",
                    if expanded { "1" } else { "0" },
                );
            }
            TabUiAction::LocateInSidebar { connection_id, db_kind, database, schema, table_name } => {
                // 目标节点 ID（展开逻辑由 render_sidebar 每帧处理）
                // table_name 为 None 时定位到库/模式节点
                let target_id = match (db_kind, table_name) {
                    (DatabaseKind::Postgres, Some(table_name)) => {
                        let db = database.as_deref().unwrap_or("");
                        let s = schema.as_deref().unwrap_or("public");
                        format!("pg-table:{connection_id}:{db}:{s}:{table_name}")
                    }
                    (DatabaseKind::Postgres, None) => {
                        let db = database.as_deref().unwrap_or("");
                        match schema {
                            Some(s) => format!("pg-schema:{connection_id}:{db}:{s}"),
                            None => format!("pg-db:{connection_id}:{db}"),
                        }
                    }
                    (DatabaseKind::MongoDb, Some(table_name)) => {
                        let db = database.as_deref().unwrap_or("test");
                        format!("mongo-coll:{connection_id}:{db}:{table_name}")
                    }
                    (DatabaseKind::MongoDb, None) => {
                        let db = database.as_deref().unwrap_or("test");
                        format!("mongo-db:{connection_id}:{db}")
                    }
                    (DatabaseKind::Sqlite, Some(table_name)) => {
                        // SQLite 表节点 ID 不含 database 段
                        format!("sqlite-table:{connection_id}:{table_name}")
                    }
                    (DatabaseKind::Sqlite, None) => {
                        let db = database.as_deref().unwrap_or("");
                        format!("sqlite-db:{connection_id}:{db}")
                    }
                    (_, Some(table_name)) => {
                        let db = database.as_deref().unwrap_or("");
                        format!("mysql-table:{connection_id}:{db}:{table_name}")
                    }
                    (_, None) => {
                        let db = database.as_deref().unwrap_or("");
                        format!("mysql-db:{connection_id}:{db}")
                    }
                };
                self.selected_tree_item = Some(target_id.clone());
                self.sidebar_locate_node = Some(target_id);
            }
        }
    }

pub(super) fn poll_query_library(&mut self) {
        let pending = std::mem::take(&mut self.pending_query_library);
        for (tab_id, epoch, receiver) in pending {
            match receiver.try_recv() {
                Ok(snapshot) => {
                    if epoch != self.query_library_epoch {
                        // 等待期间本地保存/重命名/删除过查询，旧快照会覆盖新列表，直接丢弃
                        continue;
                    }
                    if let Some(WorkspaceTab::Query(tab)) = self
                        .tabs
                        .iter_mut()
                        .find(|t| matches!(t, WorkspaceTab::Query(q) if q.id == tab_id))
                    {
                        tab.history = snapshot.history;
                        tab.saved_queries = snapshot.saved_queries;
                        tab.all_saved_queries = snapshot.all_saved_queries;
                    }
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    self.pending_query_library.push((tab_id, epoch, receiver));
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {}
            }
        }
    }

pub(super) fn poll_table_mutation(&mut self) {
        let mut index = 0;
        while index < self.pending_table_mutation.len() {
            let received = self.pending_table_mutation[index].try_recv();
            match received {
            Ok(result) => {
                self.pending_table_mutation.remove(index);
                if let Some(error) = result.error {
                    self.status_level = StatusLevel::Error;
                    self.status_message = tr!("执行失败: {}", error).into();
                    if let Some(WorkspaceTab::Table(tab)) = self
                        .tabs
                        .iter_mut()
                        .find(|t| matches!(t, WorkspaceTab::Table(t) if t.id == result.tab_id))
                    {
                        tab.error = Some(error);
                    }
                    return;
                }
                self.status_message =
                    tr!("{}，影响 {} 行", result.success_message, result.affected);
                let is_active = matches!(
                    self.tabs.get(self.active_tab),
                    Some(WorkspaceTab::Table(tab)) if tab.id == result.tab_id
                );
                if !is_active {
                    return;
                }
                if let Some(WorkspaceTab::Table(tab)) = self.tabs.get_mut(self.active_tab) {
                    tab.error = None;
                    match result.follow_up {
                        TableMutationFollowUp::InsertRow => {
                            tab.pending_insert_row = None;
                            tab.editing_cell = None;
                            tab.selected_preview_row = None;
                            tab.selected_preview_rows.clear();
                            tab.selection_anchor_row = None;
                        }
                        TableMutationFollowUp::DeleteRows => {
                            tab.selected_preview_row = None;
                            tab.selected_preview_rows.clear();
                            tab.selection_anchor_row = None;
                            tab.editing_cell = None;
                        }
                        TableMutationFollowUp::None => {}
                    }
                }
                if !matches!(result.follow_up, TableMutationFollowUp::None) {
                    self.refresh_active_table_preview(false);
                }
            }
            Err(TryRecvError::Empty) => {
                index += 1;
            }
            Err(TryRecvError::Disconnected) => {
                self.pending_table_mutation.remove(index);
            }
            }
        }
    }

pub(super) fn poll_create_table(&mut self) {
        let Some(ref rx) = self.pending_create_table else { return };
        match rx.try_recv() {
            Ok(Ok(())) => {
                self.pending_create_table = None;
                // 取出连接信息用于刷新侧边栏
                let (conn_id, database, schema, kind) = if let Some(WorkspaceTab::CreateTable(tab)) = self.tabs.get(self.active_tab) {
                    (tab.connection_id.clone(), tab.database.clone(), tab.schema.clone(), tab.database_kind)
                } else {
                    (String::new(), String::new(), None, core_domain::DatabaseKind::MySql)
                };
                // 关闭当前 tab
                if self.active_tab < self.tabs.len() {
                    self.tabs.remove(self.active_tab);
                    self.active_tab = self.active_tab.saturating_sub(1);
                }
                self.status_message = tr!("创建表成功").into();
                if !conn_id.is_empty() {
                    // 清除父节点的 children 缓存，并触发重新加载使新表在树中显示
                    let parent_id = match kind {
                        core_domain::DatabaseKind::Postgres => {
                            match &schema {
                                Some(s) => format!("pg-schema:{}:{}:{}", conn_id, database, s),
                                None => format!("pg-db:{}:{}", conn_id, database),
                            }
                        }
                        core_domain::DatabaseKind::MongoDb => {
                            format!("mongo-db:{}:{}", conn_id, database)
                        }
                        _ => format!("mysql-db:{}:{}", conn_id, database),
                    };
                    self.reload_node_children(&conn_id, &parent_id);
                    // PG 需要同时清除数据库节点的 schema 缓存
                    if kind == core_domain::DatabaseKind::Postgres {
                        self.children_by_node.remove(&format!("pg-db:{}:{}", conn_id, database));
                    }
                }
            }
            Ok(Err(e)) => {
                self.pending_create_table = None;
                if let Some(WorkspaceTab::CreateTable(tab)) = self.tabs.get_mut(self.active_tab) {
                    tab.loading = false;
                    tab.error = Some(e.clone());
                }
                self.status_message = tr!("创建表失败: {}", e);
                self.status_level = StatusLevel::Error;
            }
            Err(mpsc::TryRecvError::Empty) => {}
            Err(mpsc::TryRecvError::Disconnected) => {
                self.pending_create_table = None;
                if let Some(WorkspaceTab::CreateTable(tab)) = self.tabs.get_mut(self.active_tab) {
                    tab.loading = false;
                }
            }
        }
    }

    /// 轮询异步加载的表定义结果
    pub(super) fn poll_query_definition(&mut self) {
        let mut index = 0;
        while index < self.pending_query_definition.len() {
            let received = self.pending_query_definition[index].try_recv();
            match received {
            Ok(message) => {
                self.pending_query_definition.remove(index);
                let mut cache_update: Option<(TableRef, bool, TableDefinition)> = None;
                if let Some(WorkspaceTab::Query(tab)) =
                    self.tabs.iter_mut().find(|t| {
                        matches!(t, WorkspaceTab::Query(q) if q.id == message.tab_id)
                    })
                {
                    match message.definition {
                        Ok(def) => {
                            let table_ref = message.table_ref.clone();
                            cache_update = Some((table_ref.clone(), table_ref.is_view, def.clone()));
                            // 定义加载成功，创建/替换 edit_context
                            tab.edit_context = Some(QueryEditContext {
                                table_ref,
                                database_kind: message.db_kind,
                                definition: Some(def),
                                source_sql: message.source_sql,
                                editing_cell: None,
                                pending_cell_changes: BTreeMap::new(),
                                committed_edit_this_frame: false,
                                deferred_save_action: false,
                            });
                            tab.edit_context_pending = false;
                        }
                        Err(_) => {
                            // 表定义加载失败，清除编辑上下文
                            tab.edit_context = None;
                            tab.edit_context_pending = false;
                            let sel = tab.current_selections_mut();
                            sel.cell_selection_anchor = None;
                            sel.cell_selection_current = None;
                            sel.cell_selection_typing = false;
                            sel.cell_selection_input.clear();
                            sel.cell_selection_is_null = false;
                        }
                    }
                }
                if let Some((table_ref, is_view, definition)) = cache_update {
                    self.cache_table_definition(&table_ref, is_view, &definition);
                }
            }
            Err(TryRecvError::Empty) => {
                index += 1;
            }
            Err(TryRecvError::Disconnected) => {
                self.pending_query_definition.remove(index);
            }
            }
        }
    }

pub(super) fn poll_structure_sql(&mut self) {
        let mut index = 0;
        while index < self.pending_structure_sql.len() {
            let received = self.pending_structure_sql[index].1.try_recv();
            match received {
            Ok(Ok(())) => {
                let (tab_id, _) = self.pending_structure_sql.remove(index);
                self.status_message = tr!("表结构已更新").into();
                // 只有目标表标签页仍是当前页时才刷新，避免刷新到别的表
                let is_active = matches!(
                    self.tabs.get(self.active_tab),
                    Some(WorkspaceTab::Table(tab)) if tab.id == tab_id
                );
                if is_active {
                    self.refresh_active_table_preview(true);
                }
            }
            Ok(Err(error)) => {
                let (tab_id, _) = self.pending_structure_sql.remove(index);
                self.status_level = StatusLevel::Error;
                self.status_message = tr!("表结构变更失败: {}", error).into();
                if let Some(WorkspaceTab::Table(tab)) = self
                    .tabs
                    .iter_mut()
                    .find(|t| matches!(t, WorkspaceTab::Table(t) if t.id == tab_id))
                {
                    tab.error = Some(error);
                }
            }
            Err(TryRecvError::Empty) => {
                index += 1;
            }
            Err(TryRecvError::Disconnected) => {
                self.pending_structure_sql.remove(index);
            }
            }
        }
    }

pub(super) fn poll_query_batch_save(&mut self) {
        let mut index = 0;
        while index < self.pending_query_batch_save_result.len() {
            let received = self.pending_query_batch_save_result[index].try_recv();
            match received {
            Ok(result) => {
                self.pending_query_batch_save_result.remove(index);
                let is_active = matches!(
                    self.tabs.get(self.active_tab),
                    Some(WorkspaceTab::Query(tab)) if tab.id == result.tab_id
                );
                if let Some(WorkspaceTab::Query(tab)) = self
                    .tabs
                    .iter_mut()
                    .find(|t| matches!(t, WorkspaceTab::Query(q) if q.id == result.tab_id))
                {
                    if result.error.is_none() {
                        if let Some(ref mut ctx) = tab.edit_context {
                            ctx.pending_cell_changes.clear();
                        }
                    }
                    if let Some(ref error) = result.error {
                        tab.error = Some(error.clone());
                    } else {
                        tab.error = None;
                    }
                }
                match (&result.error, result.success) {
                    (None, _) => {
                        self.status_message = tr!("已保存 {} 处修改", result.success).into();
                    }
                    (Some(_), 0) => {
                        self.status_level = StatusLevel::Error;
                        self.status_message = tr!("保存失败: {}", result.error.clone().unwrap_or_default()).into();
                    }
                    (Some(_), _) => {
                        self.status_level = StatusLevel::Error;
                        self.status_message =
                            tr!("部分保存：成功 {}，有失败", result.success).into();
                    }
                }
                // 部分失败时 pending 仍有内容，重跑会把未保存修改静默丢弃；
                // 只有全部成功才刷新结果。
                if is_active && result.success > 0 && result.error.is_none() {
                    self.re_execute_query_tab_sql(&result.source_sql);
                }
            }
            Err(TryRecvError::Empty) => {
                index += 1;
            }
            Err(TryRecvError::Disconnected) => {
                self.pending_query_batch_save_result.remove(index);
            }
            }
        }
    }

pub(super) fn spawn_ddl_action(&mut self, action: DdlAction, name: String, charset: String, collation: String, second_value: String) {
        let conn_id = match &action {
            DdlAction::CreateDatabase { connection_id }
            | DdlAction::RenameDatabase { connection_id, .. }
            | DdlAction::DropDatabase { connection_id, .. }
            | DdlAction::CreateSchema { connection_id, .. }
            | DdlAction::RenameSchema { connection_id, .. }
            | DdlAction::DropSchema { connection_id, .. }
            | DdlAction::DropTable { connection_id, .. }
            | DdlAction::TruncateTable { connection_id, .. }
            | DdlAction::RenameTable { connection_id, .. }
            | DdlAction::CopyTable { connection_id, .. }
            | DdlAction::DropRoutine { connection_id, .. } => connection_id.clone(),
        };
        let kind = self.database_kind_for_connection(&conn_id);
        let services = self.services.clone();
        let handle = self.runtime.handle().clone();
        let (sender, receiver) = mpsc::channel();
        self.ddl_pending_action = Some((conn_id, action.clone(), receiver));

        handle.spawn(async move {
            let result = match action {
                DdlAction::CreateDatabase { connection_id } if kind == DatabaseKind::MongoDb => {
                    let collection = second_value.trim().to_string();
                    if collection.is_empty() {
                        Err(core_domain::AppError::Validation(
                            tr!("MongoDB 创建数据库需要指定集合名称").into(),
                        )
                        .into())
                    } else {
                        // MongoDB 数据库只能通过创建集合落地；在目标库上创建用户指定的集合。
                        let quoted = serde_json::to_string(&collection)
                            .unwrap_or_else(|_| format!("\"{}\"", collection.replace('\"', "\\\"")));
                        services
                            .execute_sql_no_history(core_domain::QueryExecution {
                                connection_id,
                                database: Some(name),
                                sql: format!("db.createCollection({quoted})"),
                            })
                            .await
                            .map(|_| ())
                    }
                }
                DdlAction::CreateDatabase { connection_id } => {
                    let cs = if charset.is_empty() { None } else { Some(charset.as_str()) };
                    let col = if collation.is_empty() { None } else { Some(collation.as_str()) };
                    services.create_database(&connection_id, &name, cs, col).await
                }
                DdlAction::RenameDatabase { connection_id, old_name } => services.rename_database(&connection_id, &old_name, &name).await,
                DdlAction::DropDatabase { connection_id, name } => services.drop_database(&connection_id, &name).await,
                DdlAction::CreateSchema { connection_id, database } => services.create_schema(&connection_id, &database, &name).await,
                DdlAction::RenameSchema { connection_id, database, old_name } => services.rename_schema(&connection_id, &database, &old_name, &name).await,
                DdlAction::DropSchema { connection_id, database, name } => services.drop_schema(&connection_id, &database, &name).await,
                DdlAction::DropTable { connection_id, database, schema, name, is_view, kind } => {
                    let qualified = match kind {
                        core_domain::DatabaseKind::Postgres => {
                            match schema {
                                Some(s) => format!("DROP {} \"{}\".\"{}\"", if is_view { "VIEW" } else { "TABLE" }, s.replace('"', "\"\""), name.replace('"', "\"\"")),
                                None => format!("DROP {} \"{}\"", if is_view { "VIEW" } else { "TABLE" }, name.replace('"', "\"\"")),
                            }
                        }
                        core_domain::DatabaseKind::MongoDb => {
                            format!("db.{}.drop()", name)
                        }
                        core_domain::DatabaseKind::Sqlite => {
                            format!("DROP {} \"{}\"", if is_view { "VIEW" } else { "TABLE" }, name.replace('"', "\"\""))
                        }
                        _ => format!("DROP {} `{}`", if is_view { "VIEW" } else { "TABLE" }, name.replace('`', "``")),
                    };
                    let db = Some(database);
                    services.execute_sql_no_history(core_domain::QueryExecution {
                        connection_id,
                        database: db,
                        sql: qualified,
                    }).await.map(|_| ())
                }
                DdlAction::TruncateTable { connection_id, database, schema, name, kind } => {
                    let sql = match kind {
                        core_domain::DatabaseKind::Postgres => {
                            match schema {
                                Some(s) => format!("TRUNCATE TABLE \"{}\".\"{}\"", s.replace('"', "\"\""), name.replace('"', "\"\"")),
                                None => format!("TRUNCATE TABLE \"{}\"", name.replace('"', "\"\"")),
                            }
                        }
                        core_domain::DatabaseKind::MongoDb => {
                            format!("db.{}.deleteMany({{}})", name)
                        }
                        core_domain::DatabaseKind::Sqlite => {
                            format!("DELETE FROM \"{}\"", name.replace('"', "\"\""))
                        }
                        _ => format!("TRUNCATE TABLE `{}`", name.replace('`', "``")),
                    };
                    let db = Some(database);
                    services.execute_sql_no_history(core_domain::QueryExecution {
                        connection_id,
                        database: db,
                        sql,
                    }).await.map(|_| ())
                }
                DdlAction::RenameTable { .. } => unreachable!("RenameTable is handled by commit_tree_rename"),
                DdlAction::CopyTable { connection_id, database, schema, name, new_name, include_data, is_view, kind } => {
                    let mut statements = Vec::new();
                    match kind {
                        core_domain::DatabaseKind::Postgres => {
                            let qualified_old = match &schema {
                                Some(s) => format!("\"{}\".\"{}\"", s.replace('"', "\"\""), name.replace('"', "\"\"")),
                                None => format!("\"{}\"", name.replace('"', "\"\"")),
                            };
                            let qualified_new = match &schema {
                                Some(s) => format!("\"{}\".\"{}\"", s.replace('"', "\"\""), new_name.replace('"', "\"\"")),
                                None => format!("\"{}\"", new_name.replace('"', "\"\"")),
                            };
                            if is_view {
                                statements.push(format!("CREATE VIEW {qualified_new} AS SELECT * FROM {qualified_old}"));
                            } else {
                                statements.push(format!("CREATE TABLE {qualified_new} (LIKE {qualified_old} INCLUDING ALL)"));
                                if include_data {
                                    statements.push(format!("INSERT INTO {qualified_new} SELECT * FROM {qualified_old}"));
                                }
                            }
                        }
                        core_domain::DatabaseKind::MongoDb => {
                            statements.push(format!("db.createCollection(\"{}\")", new_name));
                            if include_data {
                                statements.push(format!("db.{}.find({{}}).forEach(function(d){{ db.{}.insert(d) }})", name, new_name));
                            }
                        }
                        core_domain::DatabaseKind::Sqlite => {
                            let old_escaped = name.replace('"', "\"\"");
                            let new_escaped = new_name.replace('"', "\"\"");
                            if is_view {
                                statements.push(format!("CREATE VIEW \"{new_escaped}\" AS SELECT * FROM \"{old_escaped}\""));
                            } else {
                                statements.push(format!("CREATE TABLE \"{new_escaped}\" AS SELECT * FROM \"{old_escaped}\" WHERE 1=0"));
                                if include_data {
                                    statements.push(format!("INSERT INTO \"{new_escaped}\" SELECT * FROM \"{old_escaped}\""));
                                }
                            }
                        }
                        _ => {
                            let old_escaped = name.replace('`', "``");
                            let new_escaped = new_name.replace('`', "``");
                            if is_view {
                                statements.push(format!("CREATE VIEW `{new_escaped}` AS SELECT * FROM `{old_escaped}`"));
                            } else {
                                statements.push(format!("CREATE TABLE `{new_escaped}` LIKE `{old_escaped}`"));
                                if include_data {
                                    statements.push(format!("INSERT INTO `{new_escaped}` SELECT * FROM `{old_escaped}`"));
                                }
                            }
                        }
                    }
                    let db = Some(database);
                    let results = services.execute_sql_batch_no_history(&connection_id, db.as_deref(), statements).await;
                    results.into_iter().collect::<std::result::Result<Vec<_>, _>>().map(|_| ())
                }
                DdlAction::DropRoutine { connection_id, database, schema, name, is_procedure, kind } => {
                    let routine_type = if is_procedure { "PROCEDURE" } else { "FUNCTION" };
                    let qualified = match kind {
                        core_domain::DatabaseKind::Postgres => {
                            match schema {
                                Some(s) => format!("DROP {} \"{}\".\"{}\"", routine_type, s.replace('"', "\"\""), name.replace('"', "\"\"")),
                                None => format!("DROP {} \"{}\"", routine_type, name.replace('"', "\"\"")),
                            }
                        }
                        _ => format!("DROP {} `{}`", routine_type, name.replace('`', "``")),
                    };
                    let db = Some(database);
                    services.execute_sql_no_history(core_domain::QueryExecution {
                        connection_id,
                        database: db,
                        sql: qualified,
                    }).await.map(|_| ())
                }
            };
            let _ = sender.send(result.map_err(|e| e.to_string()));
        });
    }

pub(super) fn poll_generate_data(&mut self) {
        let Some(receiver) = self.generate_data_receiver.take() else {
            return;
        };
        let Some(tab_id) = self.generate_data_tab_id.clone() else {
            return;
        };
        let Some(WorkspaceTab::Table(tab)) = self
            .tabs
            .iter_mut()
            .find(|t| matches!(t, WorkspaceTab::Table(t) if t.id == tab_id))
        else {
            // 来源标签页已关闭：丢弃结果并停止生成，绝不写到当前激活的其它表上。
            if let Some(cancel) = self.generate_data_cancel.take() {
                cancel.store(true, std::sync::atomic::Ordering::Relaxed);
            }
            self.generate_data_tab_id = None;
            return;
        };

        match receiver.try_recv() {
            Ok(GenerateDataEvent::Progress { completed, total }) => {
                tab.generate_data_progress = Some(GenerateDataProgress { completed, total });
                self.generate_data_receiver = Some(receiver);
            }
            Ok(GenerateDataEvent::Done(result)) => {
                tab.generate_data_running = false;
                self.generate_data_cancel = None;
                self.generate_data_tab_id = None;
                match result {
                    Ok(count) => {
                        tab.generate_data_progress = Some(GenerateDataProgress {
                            completed: count,
                            total: count,
                        });
                        // 只有仍在看这张表时才自动刷新，否则会把别的表刷掉。
                        if matches!(
                            self.tabs.get(self.active_tab),
                            Some(WorkspaceTab::Table(active)) if active.id == tab_id
                        ) {
                            self.pending_refresh_active_table = Some(false);
                        }
                    }
                    Err(e) => {
                        tab.error = Some(e);
                    }
                }
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {
                self.generate_data_receiver = Some(receiver);
            }
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                tab.generate_data_running = false;
                self.generate_data_cancel = None;
                self.generate_data_tab_id = None;
            }
        }
    }

pub(super) fn poll_ddl_pending_action(&mut self) {
        let Some(ref rx) = self.ddl_pending_action else { return };
        match rx.2.try_recv() {
            Ok(Ok(())) => {
                let (conn_id, action, _) = self.ddl_pending_action.take().unwrap();
                self.status_message = tr!("操作成功").into();
                self.apply_ddl_to_cache(&conn_id, &action, "");
                // 如果当前是表信息标签，重命名/删除后需刷新
                if let Some(WorkspaceTab::TableSummary(tab)) = self.tabs.get_mut(self.active_tab) {
                    tab.needs_reload = true;
                }
            }
            Ok(Err(e)) => {
                self.ddl_pending_action = None;
                self.status_message = tr!("操作失败: {}", e);
                self.status_level = StatusLevel::Error;
            }
            Err(mpsc::TryRecvError::Empty) => {}
            Err(mpsc::TryRecvError::Disconnected) => {
                self.ddl_pending_action = None;
            }
        }
    }

pub(super) fn start_update_download(&mut self, info: &UpdateInfo) {
        let Some(asset) = select_update_asset(info) else {
            tracing::warn!("未找到适合当前平台的更新资源，回退到浏览器下载");
            let url = info.url.clone();
            let _ = open::that(&url);
            self.update_dismissed = true;
            return;
        };
        tracing::info!("选择更新资源: {} -> {}", asset.name, asset.download_url);
        let file_path = update_download_path();
        let url = asset.download_url.clone();
        // 发布时若附带 <资源名>.sha256，则下载后校验完整性
        let checksum_url = info
            .assets
            .iter()
            .find(|candidate| candidate.name == format!("{}.sha256", asset.name))
            .map(|candidate| candidate.download_url.clone());
        if checksum_url.is_none() {
            tracing::warn!(asset = %asset.name, "更新资源未提供 .sha256 校验和，跳过完整性校验");
        }
        let total_size = asset.size;
        let (tx, rx) = mpsc::channel();
        let handle = self.runtime.handle().clone();
        handle.spawn(async move {
            download_update(&url, checksum_url.as_deref(), &file_path, tx).await;
        });
        self.update_download_rx = Some(rx);
        self.update_state = Some(UpdateState::Downloading {
            downloaded: 0,
            total: total_size,
        });
    }

pub(super) fn apply_downloaded_update(&mut self) {
        if let Some(UpdateState::ReadyToApply { ref file_path }) = self.update_state {
            match apply_update_and_restart(file_path) {
                Ok(()) => unreachable!(),
                Err(e) => {
                    self.update_state = Some(UpdateState::Error(e));
                }
            }
        }
    }

pub(super) fn retry_update(&mut self) {
        self.update_state = None;
        self.update_download_rx = None;
        let (tx, rx) = mpsc::channel();
        let handle = self.runtime.handle().clone();
        handle.spawn(async move {
            let result = check_for_update().await;
            let _ = tx.send(result);
        });
        self.pending_update_check = Some(rx);
    }
}

/// 在后台线程读取历史/收藏，结果由 `poll_query_library` 回填。
fn spawn_query_library_load(
    pending: &mut Vec<(String, u64, Receiver<QueryLibrarySnapshot>)>,
    handle: tokio::runtime::Handle,
    tab_id: &str,
    epoch: u64,
    services: &AppServices,
    connection_id: &str,
) {
    let services = services.clone();
    let connection_id = connection_id.to_string();
    let (sender, receiver) = mpsc::channel();
    pending.push((tab_id.to_string(), epoch, receiver));
    handle.spawn_blocking(move || {
        let _ = sender.send(query_library_snapshot(&services, &connection_id));
    });
}
