//! 标签页生命周期：新建/打开/关闭/切换，已保存查询的保存与删除。
//!
//! 从 app/mod.rs 拆出；通过 `use super::*` 访问 DesktopApp 的状态与私有方法。

use super::*;
use super::sql_build::*;
use super::structure::*;
use i18n::tr;

/// 标签页绑定的连接/库上下文，用于新建查询时沿用。
pub(super) fn tab_connection_context(tab: &WorkspaceTab) -> Option<(String, Option<String>)> {
    // 空字符串按未指定处理，避免新查询带着空连接/空库名去连接
    fn non_empty(database: Option<String>) -> Option<String> {
        database.filter(|value| !value.is_empty())
    }
    fn context(
        connection: String,
        database: Option<String>,
    ) -> Option<(String, Option<String>)> {
        if connection.is_empty() {
            return None;
        }
        Some((connection, non_empty(database)))
    }
    match tab {
        WorkspaceTab::Query(tab) => context(
            tab.connection_id.clone().unwrap_or_default(),
            tab.database.clone(),
        ),
        WorkspaceTab::Table(tab) => context(
            tab.table.connection_id.clone(),
            tab.table.database.clone(),
        ),
        WorkspaceTab::CreateTable(tab) => context(
            tab.connection_id.clone(),
            Some(tab.database.clone()),
        ),
        WorkspaceTab::TableSummary(tab) => context(
            tab.connection_id.clone(),
            Some(tab.database.clone()),
        ),
        WorkspaceTab::SchemaSummary(tab) => context(
            tab.connection_id.clone(),
            Some(tab.database.clone()),
        ),
        WorkspaceTab::Routine(tab) => context(
            tab.routine.connection_id.clone(),
            tab.routine.database.clone(),
        ),
        WorkspaceTab::Dashboard | WorkspaceTab::SlowQuery(_) => None,
    }
}

impl DesktopApp {
pub(super) fn open_edit_connection_dialog(&mut self, profile: &ConnectionProfile) {
        self.is_connection_dialog_open = true;
        self.editing_connection_id = Some(profile.id.clone());
        let mut form = ConnectionFormState::from_profile(profile);
        // 如果密码已保存，从安全存储中加载
        if profile.password_saved {
            if let Ok(Some(password)) = self.services.load_password(&profile.id) {
                form.password = password;
            }
        }
        self.connection_form = form;
    }

pub(super) fn open_copy_connection_dialog(&mut self, profile: &ConnectionProfile) {
        self.is_connection_dialog_open = true;
        self.editing_connection_id = None;
        let mut form = ConnectionFormState::from_profile(profile);
        form.name = tr!("{} (副本)", profile.name);
        if profile.password_saved {
            if let Ok(Some(password)) = self.services.load_password(&profile.id) {
                form.password = password;
            }
        }
        self.connection_form = form;
    }

pub(super) fn open_selected_sidebar_item(&mut self) -> bool {
        if let Some(node) = self.selected_sidebar_node() {
            if matches!(node.node_type, ExplorerNodeType::Table | ExplorerNodeType::View) {
                self.open_table_tab(&node, true, false);
                return true;
            }
            if matches!(node.node_type, ExplorerNodeType::Procedure | ExplorerNodeType::Function) {
                self.open_routine_tab(&node, false);
                return true;
            }
        }
        false
    }

    /// Shift+单击表名：打开表信息页并直接展示 DDL（已有标签页则切到 DDL 视图）
    pub(super) fn open_table_ddl(&mut self, node: &ExplorerNode) {
        self.open_table_tab(node, false, false);
        if let Some(WorkspaceTab::Table(tab)) = self.tabs.get_mut(self.active_tab) {
            if tab.table.connection_id == node.connection_id
                && tab.table.database == node.database
                && tab.table.schema == node.schema
                && tab.table.table == node.name
            {
                tab.active_view = TableViewMode::Definition;
            }
        }
    }

pub(super) fn open_table_tab(&mut self, node: &ExplorerNode, load_data: bool, force_new_tab: bool) {
        let table = TableRef {
            connection_id: node.connection_id.clone(),
            database: node.database.clone(),
            schema: node.schema.clone(),
            table: node.name.clone(),
            is_view: matches!(node.node_type, ExplorerNodeType::View),
        };

        // 非强制模式下，检查是否已有相同表的标签页，有则移到最右侧并切换
        if !force_new_tab {
            if let Some(idx) = self.tabs.iter().position(|t| {
                matches!(t, WorkspaceTab::Table(tab) if
                    tab.table.connection_id == table.connection_id
                    && tab.table.database == table.database
                    && tab.table.schema == table.schema
                    && tab.table.table == table.table
                )
            }) {
                let tab = self.tabs.remove(idx);
                self.tabs.push(tab);
                self.active_tab = self.tabs.len().saturating_sub(1);
                self.scroll_tabs_to_end = true;
                self.record_recent_tab();
                return;
            }
        }

        let database_kind = self.database_kind_for_connection(&table.connection_id);
        let tab_id = format!("table-{}", uuid::Uuid::new_v4());

        let table_tab = TableTabState {
            id: tab_id.clone(),
            title: format!("{}@{}", table.label(), self.connection_name(&node.connection_id)),
            database_kind,
            table: table.clone(),
            definition: None,
            preview: None,
            preview_column_widths: Vec::new(),
            error: None,
            active_view: if load_data { TableViewMode::Data } else { TableViewMode::Definition },
            preview_sort: TableSortState::default(),
            preview_filter: TableFilterState::default(),
            show_preview_filter: false,
            show_preview_sort: false,
            preview_limit_enabled: true,
            preview_page_size: 1000,
            current_page: 0,
            last_preview_sql: None,
            selected_preview_row: None,
            selected_preview_rows: BTreeSet::new(),
            selection_anchor_row: None,
            editing_cell: None,
            pending_cell_changes: BTreeMap::new(),
            committed_edit_this_frame: false,
            deferred_save_action: false,
            pending_insert_row: None,
            scroll_to_insert_row: false,
            selected_columns: BTreeSet::new(),
            column_selection_anchor: None,
            // 矩形选区
            cell_selection_anchor: None,
            cell_selection_current: None,
            cell_selection_typing: false,
            cell_selection_input: String::new(),
            cell_selection_focus_requested: false,
            cell_selection_is_null: false,
            cell_selection_auto_scroll_y: 0.0,
            cell_selection_drag_started: false,
            editing_structure: false,
            show_structure_sql_preview: false,
            show_index_sql_preview: false,
            edited_columns: Vec::new(),
            edited_table_comment: String::new(),
            edited_engine: String::new(),
            edited_charset: String::new(),
            selected_structure_row: None,
            pending_indexes: Vec::new(),
            deleted_indexes: BTreeSet::new(),
            add_index_dialog_open: false,
            add_index_needs_focus: false,
            new_index_name: String::new(),
            new_index_columns: Vec::new(),
            new_index_unique: false,
            new_index_kind: default_index_kind(database_kind),
            new_index_method: default_index_method(database_kind),
            hidden_columns: BTreeSet::new(),
            column_order: Vec::new(),
            column_drag: None,
            column_resize_drag: None,
            preview_row_number_width: 42.0,
            row_num_resize_drag: None,
            structure_col_widths: Vec::new(),
            structure_resize_drag: None,
            index_col_widths: Vec::new(),
            index_resize_drag: None,
            show_column_filter: false,
            search: TableSearchState::default(),
            filter_value_suggestions: HashMap::new(),
            mongo_page_cursors: Vec::new(),
            show_generate_data_popup: false,
            generate_data_needs_focus: false,
            generate_data_count: "100".to_string(),
            generate_data_running: false,
            generate_data_progress: None,
            generate_data_null_columns: std::collections::HashSet::new(),
            generate_data_default_columns: std::collections::HashSet::new(),
            generate_data_constraints: std::collections::HashMap::new(),
            generate_data_expanded_col: None,
            generate_data_regex_tests: std::collections::HashMap::new(),
            generate_data_edit_state: None,
        };
        self.tabs.push(WorkspaceTab::Table(table_tab));
        self.active_tab = self.tabs.len().saturating_sub(1);
        self.scroll_tabs_to_end = true;
        self.record_recent_tab();

        // Spawn async background task to load definition (and optionally preview data)
        let services = self.services.clone();
        let handle = self.runtime.handle().clone();
        let (sender, receiver) = mpsc::channel();
        self.pending_table_preview.push((tab_id.clone(), receiver));
        handle.spawn(async move {
            let t_ui = std::time::Instant::now();
            if load_data {
                let preview_sql = build_table_preview_sql(
                    database_kind,
                    &table,
                    &TableFilterState::default(),
                    &TableSortState::default(),
                    Some(1000),
                    Some(0),
                    None,
                    None,
                );
                let execution = QueryExecution {
                    connection_id: table.connection_id.clone(),
                    database: table.database.clone(),
                    sql: preview_sql,
                };
                let (definition, preview) = tokio::join!(
                    services.load_table_definition(&table),
                    services.execute_sql_no_history(execution),
                );
                tracing::info!("[UI] open_table_tab 整体耗时: {}ms", t_ui.elapsed().as_millis());
                let _ = sender.send(TablePreviewLoadResult {
                    tab_id,
                    table_name: table.table.clone(),
                    definition: Some(definition.map_err(|error| error.to_string())),
                    preview: preview.map_err(|error| error.to_string()),
                    reloaded_definition: true,
                });
            } else {
                let definition = services.load_table_definition(&table).await;
                tracing::info!("[UI] open_table_tab (definition only) 耗时: {}ms", t_ui.elapsed().as_millis());
                let _ = sender.send(TablePreviewLoadResult {
                    tab_id,
                    table_name: table.table.clone(),
                    definition: Some(definition.map_err(|error| error.to_string())),
                    preview: Ok(QueryResult::empty("")),
                    reloaded_definition: true,
                });
            }
        });
    }

pub(super) fn open_routine_tab(&mut self, node: &ExplorerNode, force_new_tab: bool) {
        let is_procedure = matches!(node.node_type, ExplorerNodeType::Procedure);
        let routine = core_domain::RoutineRef {
            connection_id: node.connection_id.clone(),
            database: node.database.clone(),
            schema: node.schema.clone(),
            name: node.name.clone(),
            is_procedure,
        };
        let database_kind = self.database_kind_for_connection(&routine.connection_id);

        if !force_new_tab {
            if let Some(idx) = self.tabs.iter().position(|t| {
                matches!(t, WorkspaceTab::Routine(tab) if
                    tab.routine.connection_id == routine.connection_id
                    && tab.routine.database == routine.database
                    && tab.routine.schema == routine.schema
                    && tab.routine.name == routine.name
                )
            }) {
                let tab = self.tabs.remove(idx);
                self.tabs.push(tab);
                self.active_tab = self.tabs.len().saturating_sub(1);
                self.scroll_tabs_to_end = true;
                self.record_recent_tab();
                return;
            }
        }

        let tab_id = format!("routine-{}", uuid::Uuid::new_v4());
        let kind_label = if is_procedure { tr!("存储过程") } else { tr!("函数") };
        let conn_name = self.connections.iter().find(|c| c.id == routine.connection_id).map(|c| c.name.as_str()).unwrap_or(&routine.connection_id);
        let title = format!("{} {}@{}", kind_label, routine.label(), conn_name);
        let routine_tab = RoutineTabState {
            id: tab_id.clone(),
            title,
            connection_id: routine.connection_id.clone(),
            database_kind,
            routine: routine.clone(),
            definition: None,
            error: None,
            loading: true,
        };
        self.tabs.push(WorkspaceTab::Routine(routine_tab));
        self.active_tab = self.tabs.len() - 1;
        self.scroll_tabs_to_end = true;
        self.record_recent_tab();

        let services = self.services.clone();
        let (sender, receiver) = std::sync::mpsc::channel();
        self.pending_routine_definition.insert(tab_id.clone(), receiver);
        let routine_label = routine.name.clone();
        let routine_is_proc = routine.is_procedure;
        self.runtime.handle().spawn(async move {
            tracing::info!(routine = %routine_label, is_procedure = routine_is_proc, "开始加载routine定义");
            let result = tokio::task::spawn_blocking(move || {
                // 在独立线程上执行阻塞操作，避免阻塞tokio worker和UI线程
                tokio::runtime::Handle::current().block_on(services.load_routine_definition(&routine))
            }).await;
            let load_result = match result {
                Ok(inner) => inner.map_err(|e| e.to_string()),
                Err(join_err) => Err(tr!("任务执行失败: {}", join_err)),
            };
            tracing::info!(routine = %routine_label, ok = load_result.is_ok(), "routine定义加载完成");
            let _ = sender.send(RoutineDefinitionLoadResult {
                tab_id,
                result: load_result,
            });
        });
    }

    /// 构造查询标签页状态（不压入 tabs），供新建查询与打开文件复用。
    pub(super) fn new_query_tab_state(
        &mut self,
        connection_id: Option<String>,
        database: Option<String>,
        initial_sql: Option<String>,
    ) -> QueryTabState {
        let mut tab = QueryTabState::new(connection_id.clone());
        // 应用启动时加载的已保存查询树展开状态（QueryTabState::new 默认为空 = 全展开）
        tab.saved_query_tree_collapsed = self.saved_query_tree_collapsed.clone();
        tab.saved_query_tree_order = self.saved_query_tree_order.clone();
        tab.database = database;
        if let Some(sql) = initial_sql {
            tab.sql = sql;
        }
        if let Some(ref connection_id) = connection_id {
            self.query_library_epoch = self.query_library_epoch.wrapping_add(1);
            let (history, saved_queries, all_saved_queries) = load_query_library(&self.services, connection_id);
            tab.history = history;
            tab.saved_queries = saved_queries;
            tab.all_saved_queries = all_saved_queries;
        } else {
            tab.all_saved_queries = self.services.list_all_saved_queries().unwrap_or_default();
        }
        tab
    }

pub(super) fn create_query_tab(
        &mut self,
        connection_id: Option<String>,
        database: Option<String>,
        initial_sql: Option<String>,
    ) {
        let tab = self.new_query_tab_state(connection_id, database, initial_sql);
        self.tabs.push(WorkspaceTab::Query(tab));
        self.active_tab = self.tabs.len().saturating_sub(1);
        self.scroll_tabs_to_end = true;
    }

    /// 当前激活标签页的连接/库上下文。
    pub(super) fn active_tab_connection_context(&self) -> Option<(String, Option<String>)> {
        self.tabs.get(self.active_tab).and_then(tab_connection_context)
    }

    /// 新建查询：优先沿用激活标签页的连接/库，没有上下文时回退到侧栏选中节点。
    pub(super) fn new_query_from_context(&mut self) {
        // 新建查询优先沿用当前激活标签页的连接与数据库；
        // 只有激活页没有上下文（Dashboard / 慢查询 / 未选连接的空白查询）时才回退到侧栏选中节点。
        if let Some((connection_id, database)) = self.active_tab_connection_context() {
            self.create_query_tab(Some(connection_id), database, None);
            self.record_recent_tab();
            return;
        }
        self.new_query_on_selected_node();
    }

    /// Cmd+Shift+D：固定在侧栏选中对象上新建查询，忽略激活标签页上下文。
    pub(super) fn new_query_on_selected_node(&mut self) {
        if let Some(node) = self.selected_sidebar_node() {
            match node.node_type {
                ExplorerNodeType::Database | ExplorerNodeType::Schema => {
                    let db = node.database.clone();
                    let schema = node.schema.clone();
                    self.create_query_tab(
                        Some(node.connection_id.clone()),
                        db.or_else(|| Some(node.name.clone())),
                        schema.map(|s| format!("-- Schema: {s}\n")),
                    );
                }
                ExplorerNodeType::Table | ExplorerNodeType::View => {
                    let kind = self.database_kind_for_connection(&node.connection_id);
                    let db = node.database.clone();
                    let sql = if kind == DatabaseKind::MongoDb {
                        format!("db.{}.find({{}}).limit(100);\n", node.name)
                    } else {
                        let from_clause = match kind {
                            DatabaseKind::Postgres => match &node.schema {
                                Some(s) => format!("{s}.{}", node.name),
                                None => node.name.clone(),
                            },
                            _ => node.name.clone(),
                        };
                        format!("SELECT *\nFROM {from_clause}\nLIMIT 100;\n")
                    };
                    self.create_query_tab(Some(node.connection_id.clone()), db, Some(sql));
                }
                ExplorerNodeType::Procedure | ExplorerNodeType::Function => {
                    // 与右键菜单一致：存储过程生成 CALL，函数生成 SELECT，并带 schema 前缀
                    let schema_prefix = match &node.schema {
                        Some(s) => format!("{s}."),
                        None => String::new(),
                    };
                    let sql = if matches!(node.node_type, ExplorerNodeType::Procedure) {
                        format!("CALL {schema_prefix}{}();\n", node.name)
                    } else {
                        format!("SELECT {schema_prefix}{}();\n", node.name)
                    };
                    self.create_query_tab(
                        Some(node.connection_id.clone()),
                        node.database.clone(),
                        Some(sql),
                    );
                }
                ExplorerNodeType::Connection => {
                    // 折叠连接也会把连接节点设为选中项，此时 selected_connection 可能不是它
                    self.create_query_tab(Some(node.connection_id.clone()), None, None);
                }
            }
        } else {
            self.create_query_tab(self.selected_connection.clone(), None, None);
        }
        self.record_recent_tab();
    }

pub(super) fn navigate_to_tab(&mut self, new_tab: usize) {
        if new_tab >= self.tabs.len() || new_tab == self.active_tab {
            return;
        }
        self.record_recent_tab();
        self.tab_back_stack.push(self.active_tab);
        self.tab_forward_stack.clear();
        self.active_tab = new_tab;
    }

    /// Dashboard 标签固定占用第一个位置，任何重排之后都归位
    pub(super) fn pin_dashboard_first(&mut self) {
        if let Some(index) = self
            .tabs
            .iter()
            .position(|t| matches!(t, WorkspaceTab::Dashboard))
        {
            if index > 0 {
                let dashboard = self.tabs.remove(index);
                self.tabs.insert(0, dashboard);
                if self.active_tab == index {
                    self.active_tab = 0;
                } else if self.active_tab < index {
                    self.active_tab += 1;
                }
            }
        }
    }

pub(super) fn tab_back(&mut self) {
        if let Some(prev) = self.tab_back_stack.pop() {
            if prev < self.tabs.len() {
                self.record_recent_tab();
                self.tab_forward_stack.push(self.active_tab);
                self.active_tab = prev;
            }
        }
    }

pub(super) fn tab_forward(&mut self) {
        if let Some(next) = self.tab_forward_stack.pop() {
            if next < self.tabs.len() {
                self.record_recent_tab();
                self.tab_back_stack.push(self.active_tab);
                self.active_tab = next;
            }
        }
    }

    /// 清理与指定 tab_id 关联的全局 pending 异步操作
    pub(super) fn cleanup_pending_for_tab(&mut self, tab_id: &str) {
        self.pending_query_executions.remove(tab_id);
        self.pending_query_library.retain(|(tid, _, _)| tid != tab_id);
        self.pending_table_preview.retain(|(tid, _)| tid != tab_id);
        self.pending_table_summary.retain(|(tid, _)| tid != tab_id);
        self.pending_schema_summary.retain(|(tid, _)| tid != tab_id);
        self.pending_routine_summary.retain(|(tid, _)| tid != tab_id);
        self.pending_routine_definition.remove(tab_id);
        // 生成数据任务属于某个表标签页：关掉来源页时取消，别让它把结果写到别的表上
        if self.generate_data_tab_id.as_deref() == Some(tab_id) {
            if let Some(cancel) = self.generate_data_cancel.take() {
                cancel.store(true, std::sync::atomic::Ordering::Relaxed);
            }
            self.generate_data_receiver = None;
            self.generate_data_tab_id = None;
        }
    }

pub(super) fn close_workspace_tab(&mut self, index: usize) {
        self.close_workspace_tab_impl(index, true);
    }

pub(super) fn close_workspace_tab_impl(&mut self, index: usize, flush_file: bool) {
        if index >= self.tabs.len() {
            return;
        }
        if index == self.active_tab {
            self.record_recent_tab();
        }
        // 文件标签页关闭前先把未保存内容写回磁盘；写不进去（冲突/失败）就不关闭，
        // 否则用户的编辑会随标签页一起消失。
        if flush_file && !self.flush_file_tab_at(index) {
            self.status_level = StatusLevel::Error;
            self.status_message = tr!("文件尚未成功保存，已取消关闭").into();
            return;
        }
        // 关闭前清理异步资源：取消正在执行的查询、丢弃关联的 pending 操作
        let tab_id = self.tabs[index].tab_id().map(|s| s.to_owned());
        if let WorkspaceTab::Query(q) = &mut self.tabs[index] {
            q.request_cancel();
        }
        if let Some(id) = &tab_id {
            self.cleanup_pending_for_tab(id);
            self.services.evict_session(id);
        }
        self.tabs.remove(index);
        if self.last_active_tab_for_flush > index {
            self.last_active_tab_for_flush -= 1;
        } else if self.last_active_tab_for_flush >= self.tabs.len() {
            self.last_active_tab_for_flush = self.tabs.len().saturating_sub(1);
        }
        self.tab_back_stack.retain(|i| *i != index);
        self.tab_back_stack.iter_mut().for_each(|i| { if *i > index { *i -= 1; } });
        self.tab_forward_stack.retain(|i| *i != index);
        self.tab_forward_stack.iter_mut().for_each(|i| { if *i > index { *i -= 1; } });

        if self.tabs.is_empty() {
            self.tabs.push(WorkspaceTab::Dashboard);
            self.active_tab = 0;
            self.scroll_tabs_to_end = true;
            return;
        }

        if self.active_tab > index {
            self.active_tab -= 1;
        } else if self.active_tab >= self.tabs.len() {
            self.active_tab = self.tabs.len().saturating_sub(1);
        }
    }

pub(super) fn record_recent_tab(&mut self) {
        let Some(tab) = self.tabs.get(self.active_tab) else { return };
        let Some(entry) = recent_entry_from_tab(tab) else { return };
        self.recent_tabs.retain(|e| !recent_tab_matches(e, &entry));
        self.recent_tabs.insert(0, entry);
        if self.recent_tabs.len() > MAX_RECENT_TABS {
            self.recent_tabs.truncate(MAX_RECENT_TABS);
        }
        // 立即持久化，防止异常退出时丢失
        save_versioned_json(&self.services, "recent_tabs", &self.recent_tabs);
    }

pub(super) fn reopen_recent_tab(&mut self, entry: &RecentTabEntry) {
        // 确保连接已建立（复用侧边栏展开连接的逻辑）
        let cid = match entry {
            RecentTabEntry::Query { connection_id: Some(c), .. } => Some(c.clone()),
            RecentTabEntry::Query { connection_id: None, .. } => None,
            RecentTabEntry::Table { connection_id, .. }
            | RecentTabEntry::CreateTable { connection_id, .. }
            | RecentTabEntry::TableSummary { connection_id, .. }
            | RecentTabEntry::SchemaSummary { connection_id, .. }
            | RecentTabEntry::Routine { connection_id, .. } => Some(connection_id.clone()),
        };
        if let Some(cid) = cid {
            self.services.clear_user_disconnect(&cid);
            self.active_connections.entry(cid.clone()).or_default();
            let connected = self.services.connection_status(&cid).state
                == core_domain::ConnectionState::Connected;
            if !connected || !self.database_cache.contains_key(&cid) {
                self.request_list_databases(Some(cid.clone()));
            }
            self.spawn_schema_load(cid.clone());
        }
        match entry {
            RecentTabEntry::Query { connection_id, database, sql, title, saved_query_id, .. } => {
                self.create_query_tab(connection_id.clone(), database.clone(), Some(sql.clone()));
                if let Some(WorkspaceTab::Query(tab)) = self.tabs.last_mut() {
                    // 按 saved_query_id 查找，或按标题回退（兼容旧数据）
                    let matched = if let Some(sq_id) = saved_query_id {
                        tab.saved_queries.iter().find(|e| &e.id == sq_id)
                    } else if !is_default_query_title(title) {
                        tab.saved_queries.iter().find(|e| e.title == *title)
                    } else {
                        None
                    };
                    if let Some(entry) = matched {
                        tab.title = entry.title.clone();
                        tab.selected_saved_query_id = Some(entry.id.clone());
                        tab.selected_saved_query_sql = Some(entry.sql_text.clone());
                        tab.selected_saved_query_connection_id = Some(entry.connection_id.clone());
                        tab.selected_saved_query_database = entry.database.clone();
                    }
                }
            }
            RecentTabEntry::Table { connection_id, database, schema, table_name, is_view, .. } => {
                let node = ExplorerNode {
                    id: String::new(),
                    connection_id: connection_id.clone(),
                    name: table_name.clone(),
                    node_type: if *is_view { ExplorerNodeType::View } else { ExplorerNodeType::Table },
                    parent_id: None,
                    database: database.clone(),
                    schema: schema.clone(),
                    expandable: false,
                    loaded: false,
                };
                self.open_table_tab(&node, true, false);
            }
            RecentTabEntry::CreateTable { connection_id, database, schema, .. } => {
                let kind = self.database_kind_for_connection(connection_id);
                let state = CreateTableState {
                    id: uuid::Uuid::new_v4().to_string(),
                    connection_id: connection_id.clone(),
                    database: database.clone(),
                    schema: schema.clone(),
                    database_kind: kind,
                    table_name: String::new(),
                    engine: "InnoDB".into(),
                    charset: "utf8mb4".into(),
                    table_comment: String::new(),
                    columns: vec![
                        EditableColumn {
                            name: "id".into(),
                            original_name: String::new(),
                            data_type: if kind == DatabaseKind::Postgres { "SERIAL".into() } else { "INT".into() },
                            nullable: false,
                            primary_key: true,
                            auto_increment: true,
                            on_update_current_timestamp: false,
                            default_value: String::new(),
                            comment: String::new(),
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
            }
            RecentTabEntry::TableSummary { connection_id, database, schema, title, .. } => {
                if let Some(idx) = self.tabs.iter().position(|t| {
                    matches!(t, WorkspaceTab::TableSummary(ts) if
                        ts.connection_id == *connection_id
                        && ts.database == *database
                        && ts.schema == *schema
                    )
                }) {
                    self.navigate_to_tab(idx);
                    return;
                }
                let database_kind = self.database_kind_for_connection(connection_id);
                let tab_id = format!("table-summary-{}", uuid::Uuid::new_v4());
                let state = TableSummaryTabState {
                    id: tab_id.clone(),
                    title: title.clone(),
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
                let services = self.services.clone();
                let handle = self.runtime.handle().clone();
                let (sender, receiver) = mpsc::channel();
                self.pending_table_summary.push((tab_id.clone(), receiver));
                let connection_id = connection_id.clone();
                let database = database.clone();
                let schema = schema.clone();
                handle.spawn(async move {
                    let result = services
                        .load_tables_summary(&connection_id, &database, schema.as_deref())
                        .await;
                    let _ = sender.send(TableSummaryLoadResult {
                        tab_id,
                        result: result.map_err(|e| e.to_string()),
                    });
                });
            }
            RecentTabEntry::SchemaSummary { connection_id, database, title, .. } => {
                if let Some(idx) = self.tabs.iter().position(|t| {
                    matches!(t, WorkspaceTab::SchemaSummary(ts) if
                        ts.connection_id == *connection_id
                        && ts.database == *database
                    )
                }) {
                    self.navigate_to_tab(idx);
                    return;
                }
                let database_kind = self.database_kind_for_connection(connection_id);
                let tab_id = format!("schema-summary-{}", uuid::Uuid::new_v4());
                let state = SchemaSummaryTabState {
                    id: tab_id.clone(),
                    title: title.clone(),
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

                let services = self.services.clone();
                let handle = self.runtime.handle().clone();
                let (sender, receiver) = mpsc::channel();
                self.pending_schema_summary.push((tab_id.clone(), receiver));
                let connection_id = connection_id.clone();
                let database = database.clone();
                handle.spawn(async move {
                    let result = services
                        .load_schemas_summary(&connection_id, &database)
                        .await;
                    let _ = sender.send(SchemaSummaryLoadResult {
                        tab_id,
                        result: result.map_err(|e| e.to_string()),
                    });
                });
            }
            RecentTabEntry::Routine { connection_id, database, schema, name, is_procedure, .. } => {
                let _kind = self.database_kind_for_connection(connection_id);
                let node_type = if *is_procedure { ExplorerNodeType::Procedure } else { ExplorerNodeType::Function };
                let node = ExplorerNode {
                    id: String::new(),
                    connection_id: connection_id.clone(),
                    name: name.clone(),
                    node_type,
                    parent_id: None,
                    database: database.clone(),
                    schema: schema.clone(),
                    expandable: false,
                    loaded: false,
                };
                self.open_routine_tab(&node, true);
            }
        }
    }

pub(super) fn open_save_query_dialog(&mut self, connection_id: &str) {
        let sql = match self.tabs.get(self.active_tab) {
            Some(WorkspaceTab::Query(tab)) => tab.sql.trim().to_string(),
            Some(WorkspaceTab::Dashboard) => return,
            _ => return,
        };
        if sql.is_empty() {
            self.status_message = tr!("没有可保存的语句").into();
            if let Some(WorkspaceTab::Query(tab)) = self.tabs.get_mut(self.active_tab) {
                tab.messages.push(tr!("保存失败：当前编辑器为空").into());
            }
            return;
        }
        // 检查当前 SQL 是否已经保存过，若是则走更新模式
        let saved_queries = self
            .tabs
            .get(self.active_tab)
            .and_then(|tab| match tab {
                WorkspaceTab::Query(t) => Some(t.saved_queries.clone()),
                _ => None,
            })
            .unwrap_or_default();
        let existing = saved_queries.iter().find(|e| e.sql_text.trim() == sql.trim());
        let conn_name = self.connection_name(&connection_id);
        let tab_database = self.tabs.get(self.active_tab).and_then(|t| match t {
            WorkspaceTab::Query(tab) => tab.database.clone(),
            _ => None,
        });
        if let Some(entry) = existing {
            self.pending_saved_query_dialog = Some(SavedQueryDialogState {
                mode: SavedQueryDialogMode::Update {
                    entry_id: entry.id.clone(),
                },
                connection_id: connection_id.to_string(),
                connection_name: conn_name,
                database: entry.database.clone(),
                title_input: entry.title.clone(),
            });
        } else {
            self.pending_saved_query_dialog = Some(SavedQueryDialogState {
                mode: SavedQueryDialogMode::Save,
                connection_id: connection_id.to_string(),
                connection_name: conn_name,
                database: tab_database,
                title_input: String::new(),
            });
        }
    }

    /// 直接更新当前选中的保存查询（跳过对话框）
    pub(super) fn update_selected_saved_query(&mut self, connection_id: &str) {
        let (entry_id, raw_sql, trimmed_sql, database) = match self.tabs.get(self.active_tab) {
            Some(WorkspaceTab::Query(tab)) => {
                let entry_id = match &tab.selected_saved_query_id {
                    Some(id) => id.clone(),
                    None => return,
                };
                (entry_id, tab.sql.clone(), tab.sql.trim().to_string(), tab.database.clone())
            }
            _ => return,
        };
        if trimmed_sql.is_empty() {
            return;
        }
        match self.services.update_saved_query(&entry_id, &raw_sql, connection_id, database.as_deref()) {
            Ok(()) => {
                self.status_message = tr!("已更新保存查询").into();
                self.query_library_epoch = self.query_library_epoch.wrapping_add(1);
                let (history, saved_queries, all_saved_queries) = load_query_library(&self.services, connection_id);
                if let Some(WorkspaceTab::Query(tab)) = self.tabs.get_mut(self.active_tab) {
                    tab.connection_id = Some(connection_id.to_string());
                    tab.history = history;
                    tab.saved_queries = saved_queries;
                    tab.all_saved_queries = all_saved_queries;
                    // 用编辑器当前内容（含空白）作为基准
                    tab.selected_saved_query_sql = Some(raw_sql);
                    tab.selected_saved_query_connection_id = tab.connection_id.clone();
                    tab.selected_saved_query_database = tab.database.clone();
                }
            }
            Err(error) => {
                self.status_message = tr!("更新查询失败: {}", error);
                if let Some(WorkspaceTab::Query(tab)) = self.tabs.get_mut(self.active_tab) {
                    tab.messages.push(tr!("更新查询失败: {}", error));
                }
            }
        }
    }

pub(super) fn open_rename_saved_query_dialog(&mut self, entry: &SavedQueryEntry) {
        self.pending_saved_query_dialog = Some(SavedQueryDialogState {
            mode: SavedQueryDialogMode::Rename {
                entry_id: entry.id.clone(),
            },
            connection_id: entry.connection_id.clone(),
            connection_name: self.connection_name(&entry.connection_id),
            database: entry.database.clone(),
            title_input: entry.title.clone(),
        });
    }

pub(super) fn request_delete_saved_query(&mut self, entry: &SavedQueryEntry) {
        self.pending_saved_query_delete = Some(PendingSavedQueryDelete {
            active_tab: self.active_tab,
            entry_id: entry.id.clone(),
            connection_id: entry.connection_id.clone(),
            title: entry.title.clone(),
            confirm_on_enter: false,
        });
    }

pub(super) fn save_active_query(&mut self, connection_id: &str, title: &str) {
        let (raw_sql, database) = match self.tabs.get(self.active_tab) {
            Some(WorkspaceTab::Query(tab)) => (tab.sql.clone(), tab.database.clone()),
            Some(WorkspaceTab::Dashboard) => return,
            _ => return,
        };
        match self.services.save_query(connection_id, database.as_deref(), title, &raw_sql) {
            Ok(saved) => {
                self.status_message = tr!("已保存当前查询").into();
                self.query_library_epoch = self.query_library_epoch.wrapping_add(1);
                let (history, saved_queries, all_saved_queries) = load_query_library(&self.services, connection_id);
                if let Some(WorkspaceTab::Query(tab)) = self.tabs.get_mut(self.active_tab) {
                    tab.connection_id = Some(connection_id.to_string());
                    tab.history = history;
                    tab.saved_queries = saved_queries;
                    tab.all_saved_queries = all_saved_queries;
                    tab.title = saved.title.clone();
                    tab.selected_saved_query_id = Some(saved.id.clone());
                    tab.selected_saved_query_sql = Some(raw_sql);
                    tab.selected_saved_query_connection_id = tab.connection_id.clone();
                    tab.selected_saved_query_database = tab.database.clone();
                    tab.messages.push(tr!("已保存查询：{}", saved.title));
                }
            }
            Err(error) => {
                self.status_message = tr!("保存查询失败: {}", error);
                if let Some(WorkspaceTab::Query(tab)) = self.tabs.get_mut(self.active_tab) {
                    tab.messages.push(tr!("保存查询失败: {}", error));
                }
            }
        }
    }

pub(super) fn rename_saved_query(&mut self, entry_id: &str, connection_id: &str, title: &str) {
        match self.services.rename_saved_query(entry_id, title) {
            Ok(()) => {
                self.status_message = tr!("已重命名保存的查询").into();
                self.query_library_epoch = self.query_library_epoch.wrapping_add(1);
                let (history, saved_queries, all_saved_queries) = load_query_library(&self.services, connection_id);
                if let Some(WorkspaceTab::Query(tab)) = self.tabs.get_mut(self.active_tab) {
                    tab.history = history;
                    tab.saved_queries = saved_queries;
                    tab.all_saved_queries = all_saved_queries;
                    if tab.selected_saved_query_id.as_deref() == Some(entry_id) {
                        tab.title = title.to_string();
                    }
                    tab.messages.push(tr!("已重命名查询：{}", title.trim()));
                }
            }
            Err(error) => {
                self.status_message = tr!("重命名查询失败: {}", error);
                if let Some(WorkspaceTab::Query(tab)) = self.tabs.get_mut(self.active_tab) {
                    tab.messages.push(tr!("重命名查询失败: {}", error));
                }
            }
        }
    }

pub(super) fn confirm_delete_saved_query(&mut self) {
        let Some(pending) = self.pending_saved_query_delete.take() else {
            return;
        };
        if self.active_tab != pending.active_tab {
            self.status_message = tr!("删除保存查询已过期，请重新操作").into();
            return;
        }
        match self.services.delete_saved_query(&pending.entry_id) {
            Ok(()) => {
                self.status_message = tr!("已删除保存的查询").into();
                    self.query_library_epoch = self.query_library_epoch.wrapping_add(1);
                let (history, saved_queries, all_saved_queries) =
                    load_query_library(&self.services, &pending.connection_id);
                if let Some(WorkspaceTab::Query(tab)) = self.tabs.get_mut(self.active_tab) {
                    tab.history = history;
                    tab.saved_queries = saved_queries;
                    tab.all_saved_queries = all_saved_queries;
                    // 如果删除的是当前选中的查询，清除选中状态
                    if tab.selected_saved_query_id.as_deref() == Some(&pending.entry_id) {
                        tab.selected_saved_query_id = None;
                        tab.selected_saved_query_sql = None;
                        tab.selected_saved_query_connection_id = None;
                        tab.selected_saved_query_database = None;
                        tab.title = tr!("查询").into();
                    }
                    tab.messages.push(tr!("已删除保存查询：{}", pending.title));
                }
            }
            Err(error) => {
                self.status_message = tr!("删除保存查询失败: {}", error);
                if let Some(WorkspaceTab::Query(tab)) = self.tabs.get_mut(self.active_tab) {
                    tab.messages.push(tr!("删除保存查询失败: {}", error));
                }
            }
        }
    }

pub(super) fn compute_copy_table_name(&self, node: &ExplorerNode) -> String {
        let existing: Vec<String> = self
            .children_by_node
            .get(&node.parent_id.clone().unwrap_or_default())
            .map(|children| children.iter().map(|c| c.name.clone()).collect())
            .unwrap_or_default();
        let base = &node.name;
        let candidate = format!("{base}_copy");
        if !existing.iter().any(|n| *n == candidate) {
            return candidate;
        }
        for i in 2.. {
            let candidate = format!("{base}_copy_{i}");
            if !existing.iter().any(|n| *n == candidate) {
                return candidate;
            }
        }
        unreachable!()
    }
}
