//! 查询/DDL/数据修改的执行与结果刷新。
//!
//! 从 app/mod.rs 拆出；通过 `use super::*` 访问 DesktopApp 的状态与私有方法。

use super::*;
use super::sql_build::*;
use super::table_view::*;
use super::explain::*;
use super::grid::*;
use super::structure::*;
use i18n::tr;

/// 把待解释的脚本拆成多条语句，逐条加上 `EXPLAIN` / `.explain()`。
///
/// 不能整段只拼一次前缀：`execute_current_query` 会按分号拆分后逐条执行，
/// 后续语句会丢失 EXPLAIN 并被真实执行——`EXPLAIN SELECT 1; DELETE FROM t`
/// 会让 DELETE 生效。
pub(super) fn build_explain_statements(sql: &str, kind: DatabaseKind) -> Vec<String> {
    split_sql_statements_for(sql, kind)
        .into_iter()
        .filter(|statement| parse_delimiter_cmd(statement.trim()).is_none())
        .map(|statement| {
            let trimmed = statement.trim();
            let lower = trimmed.to_ascii_lowercase();
            if kind == DatabaseKind::MongoDb {
                if lower.contains(".explain()") {
                    trimmed.to_string()
                } else {
                    format!("{}.explain()", trimmed.trim_end_matches(';').trim_end())
                }
            } else if lower.starts_with("explain") {
                trimmed.to_string()
            } else if kind == DatabaseKind::Sqlite {
                format!("EXPLAIN QUERY PLAN {trimmed}")
            } else {
                format!("EXPLAIN {trimmed}")
            }
        })
        .collect()
}

impl DesktopApp {
    /// 确保指定连接的元数据缓存已加载到 schema_cache（仅首次加载）
    pub(super) fn ensure_metadata_cache(&mut self, connection_id: &str) {
        if self.cache_loaded_connections.contains(connection_id) {
            return;
        }
        self.cache_loaded_connections.insert(connection_id.to_string());
        // SQLite 读取 + 列 JSON 解析可能耗时，放到后台线程，结果通过 channel 回填。
        let services = self.services.clone();
        let handle = self.runtime.handle().clone();
        let (sender, receiver) = mpsc::channel();
        self.pending_metadata_cache_load.push(receiver);
        let connection_id = connection_id.to_string();
        handle.spawn_blocking(move || {
            let cached = services.load_cached_metadata(&connection_id);
            let _ = sender.send((connection_id, cached));
        });
    }

pub(super) fn cache_table_definition(
        &mut self,
        table_ref: &TableRef,
        is_view: bool,
        definition: &TableDefinition,
    ) {
        self.schema_cache.add_table(
            &table_ref.connection_id,
            table_ref.database.as_deref(),
            table_ref.schema.as_deref(),
            table_ref.table.clone(),
            is_view,
        );
        self.schema_cache.add_columns(
            &table_ref.connection_id,
            table_ref.database.as_deref(),
            table_ref.schema.as_deref(),
            table_ref.table.clone(),
            definition.columns.clone(),
        );
        if let Some(ref db) = table_ref.database {
            self.schema_cache
                .add_database(&table_ref.connection_id, db.clone());
        }
        if let Some(ref schema) = table_ref.schema {
            self.schema_cache
                .add_schema(&table_ref.connection_id, schema.clone());
        }
        self.services.merge_metadata_cache(
            &table_ref.connection_id,
            &[CachedEntry {
                database: table_ref.database.clone(),
                schema: table_ref.schema.clone(),
                table: table_ref.table.clone(),
                is_view,
                columns: definition.columns.clone(),
            }],
        );
    }

pub(super) fn maybe_request_autocomplete_columns_for_active_query(&mut self) {
        let Some(WorkspaceTab::Query(tab)) = self.tabs.get(self.active_tab) else {
            return;
        };
        if !tab.autocomplete.visible {
            return;
        }
        let Some(connection_id) = tab.connection_id.clone() else {
            return;
        };
        let cursor = tab
            .cursor_range
            .map(|r| r.primary.index)
            .unwrap_or(tab.sql.chars().count());
        let context = SqlContextParser::parse(&tab.sql, cursor);
        if !matches!(
            context,
            crate::autocomplete::SqlContext::AfterColumnDot { .. }
                | crate::autocomplete::SqlContext::SelectClause
                | crate::autocomplete::SqlContext::WhereClause
                | crate::autocomplete::SqlContext::OrderGroupClause
                | crate::autocomplete::SqlContext::InsertColumns
        ) {
            return;
        }
        let db_kind = self.database_kind_for_connection(&connection_id);
        let Some(table_ref) = parse_simple_select_table(
            &tab.sql,
            &connection_id,
            tab.database.as_deref(),
            db_kind,
        ) else {
            return;
        };
        // 只对连接树/元数据缓存确认存在的表加载列。用户输入过程中的未知表名
        // （未打完的表名、schema 名当裸表名等）静默跳过，避免每次输入都触发
        // 数据库查询并对不存在的表报错、把连接标为失败。
        if !self.schema_cache.is_known_table(
            Some(&connection_id),
            table_ref.schema.as_deref(),
            table_ref.database.as_deref(),
            &table_ref.table,
        ) {
            return;
        }
        if self
            .schema_cache
            .columns_for_table(
                Some(&connection_id),
                table_ref.database.as_deref(),
                &table_ref.table,
            )
            .is_some()
        {
            return;
        }
        let load_key = Self::autocomplete_table_load_key(&table_ref);
        if self.loading_autocomplete_columns.contains(&load_key) {
            return;
        }
        self.loading_autocomplete_columns.insert(load_key.clone());
        let services = self.services.clone();
        let handle = self.runtime.handle().clone();
        let (sender, receiver) = mpsc::channel();
        self.pending_autocomplete_columns.push(receiver);
        handle.spawn(async move {
            let definition = services
                .load_table_definition(&table_ref)
                .await
                .map_err(|error| error.to_string());
            let _ = sender.send(AutocompleteColumnsLoadResult {
                load_key,
                table_ref,
                definition,
            });
        });
    }

    /// 查询页所在连接还没有表清单时，后台补一次整库表名，
    /// 避免「没展开过侧边栏」就完全提示不到表名。
    pub(super) fn ensure_schema_tables_for_active_query(&mut self) {
        let Some(WorkspaceTab::Query(tab)) = self.tabs.get(self.active_tab) else {
            return;
        };
        let Some(connection_id) = tab.connection_id.clone() else {
            return;
        };
        if !self.pending_metadata_cache_load.is_empty()
            || self.schema_load_attempted.contains(&connection_id)
            || self.schema_cache.has_tables(&connection_id)
        {
            return;
        }
        self.spawn_schema_load(connection_id);
    }

    /// 当前查询页选定了库时触发预取（每帧调用，内部去重）
    pub(super) fn maybe_prefetch_active_database_columns(&mut self) {
        let Some(WorkspaceTab::Query(tab)) = self.tabs.get(self.active_tab) else {
            return;
        };
        let Some(connection_id) = tab.connection_id.clone() else {
            return;
        };
        let Some(database) = tab.database.clone() else {
            return;
        };
        self.prefetch_database_columns(connection_id, database);
    }

    /// 后台预取指定库所有表的列，写入本地元数据缓存，
    /// 让后续表名/列名补全立即可用。每个 (连接, 库) 每次会话只触发一次。
    pub(super) fn prefetch_database_columns(&mut self, connection_id: String, database: String) {
        let key = format!("{connection_id}|{database}");
        if self.prefetched_databases.contains(&key) {
            return;
        }
        // 同一时刻只跑一个预取任务：快速展开多个库时避免同时发起上千张表的 DDL 查询，
        // 把数据库连接池/服务端拖慢。
        if !self.pending_column_prefetch.is_empty() {
            return;
        }
        // 表名还没加载时先等待，下一帧再试
        let mut locations = self
            .schema_cache
            .table_locations(&connection_id, Some(&database));
        if locations.is_empty() {
            // 有些驱动返回的表节点不带 database（如部分 PG 场景），
            // 退化为整连接的表，避免预取永远不触发。
            locations = self.schema_cache.table_locations(&connection_id, None);
        }
        if locations.is_empty() {
            return;
        }
        let targets: Vec<TableRef> = locations
            .into_iter()
            .filter(|(db, _schema, table, _is_view)| {
                self.schema_cache
                    .columns_for_table(Some(&connection_id), db.as_deref(), table)
                    .is_none()
            })
            .take(500)
            .map(|(db, schema, table, is_view)| TableRef {
                connection_id: connection_id.clone(),
                database: db,
                schema,
                table,
                is_view,
            })
            .collect();
        self.prefetched_databases.insert(key);
        if targets.is_empty() {
            return;
        }

        let services = self.services.clone();
        let handle = self.runtime.handle().clone();
        let (sender, receiver) = mpsc::channel();
        self.pending_column_prefetch.push(receiver);
        handle.spawn(async move {
            const BATCH: usize = 8;
            for chunk in targets.chunks(BATCH) {
                let entries = services
                    .load_table_definitions(&connection_id, chunk)
                    .await;
                if sender
                    .send(ColumnPrefetchChunk {
                        connection_id: connection_id.clone(),
                        entries,
                    })
                    .is_err()
                {
                    break;
                }
                // 让出执行权，避免长批次预取长时间占满异步 worker
                tokio::task::yield_now().await;
            }
        });
    }

pub(super) fn spawn_schema_load(&mut self, connection_id: String) {
        // 允许不同连接并发加载；重复加载同一连接由调用方的 schema_load_attempted 去重。
        self.schema_load_attempted.insert(connection_id.clone());
        let services = self.services.clone();
        let handle = self.runtime.handle().clone();
        let (sender, receiver) = mpsc::channel();
        self.pending_schema_load.push(receiver);
        handle.spawn(async move {
            let tables = services
                .load_all_schema_tables(&connection_id)
                .await;

            // 表清单落盘放到阻塞线程池：SQLite 写入会持有共享连接锁，不应占用异步 worker。
            if let Ok(ref nodes) = tables {
                let entries: Vec<CachedEntry> = nodes
                    .iter()
                    .map(|n| CachedEntry {
                        database: n.database.clone(),
                        schema: n.schema.clone(),
                        table: n.name.clone(),
                        is_view: matches!(n.node_type, ExplorerNodeType::View),
                        columns: vec![],
                    })
                    .collect();
                let services_for_write = services.clone();
                let connection_for_write = connection_id.clone();
                let _ = tokio::task::spawn_blocking(move || {
                    services_for_write.save_metadata_table_list(&connection_for_write, &entries)
                })
                .await;
            }

            let _ = sender.send(SchemaLoadResult {
                connection_id,
                tables: tables.map_err(|error| error.to_string()),
            });
        });
    }

pub(super) fn clear_column_and_row_selection(&mut self) {
        let Some(tab) = self.tabs.get_mut(self.active_tab) else {
            return;
        };
        match tab {
            WorkspaceTab::Query(query_tab) => {
                let sel = query_tab.current_selections_mut();
                sel.selected_columns.clear();
                sel.column_selection_anchor = None;
                sel.selected_result_rows.clear();
                sel.selected_result_row = None;
                sel.selection_anchor_row = None;
                sel.cell_selection_anchor = None;
                sel.cell_selection_current = None;
                sel.cell_selection_typing = false;
                sel.cell_selection_input.clear();
                sel.cell_selection_is_null = false;
                sel.cell_selection_drag_started = false;
            }
            WorkspaceTab::Table(table_tab) => {
                table_tab.selected_columns.clear();
                table_tab.column_selection_anchor = None;
                table_tab.selected_preview_row = None;
                table_tab.selected_preview_rows.clear();
                table_tab.selection_anchor_row = None;
                clear_table_cell_selection(table_tab);
                table_tab.editing_cell = None;
            }
            WorkspaceTab::Dashboard => {}
            WorkspaceTab::CreateTable(_) => {}
            WorkspaceTab::SlowQuery(_) => {}
            WorkspaceTab::TableSummary(tab) => {
                tab.selected_indices.clear();
            }
            WorkspaceTab::SchemaSummary(tab) => {
                tab.selected_indices.clear();
            }
            WorkspaceTab::Routine(_) => {}
        }
        self.status_message = tr!("已清除选择").into();
    }

    /// 当前活动页签是否有矩形选区
    pub(super) fn has_cell_selection(&self) -> bool {
        match self.tabs.get(self.active_tab) {
            Some(WorkspaceTab::Query(q)) => {
                q.result_selections.get(q.selected_result_index)
                    .map_or(false, |sel| sel.cell_selection_anchor.is_some() && sel.cell_selection_current.is_some())
            }
            Some(WorkspaceTab::Table(t)) => {
                t.cell_selection_anchor.is_some() && t.cell_selection_current.is_some()
            }
            _ => false,
        }
    }

    /// 构建多行 INSERT 语句（MySQL/PostgreSQL）
    pub(super) fn build_batch_insert_sql(
        table: &TableRef,
        columns: &[ColumnDefinition],
        database_kind: DatabaseKind,
        start_index: usize,
        count: usize,
        null_columns: &std::collections::HashSet<String>,
        default_columns: &std::collections::HashSet<String>,
        constraints: &std::collections::HashMap<String, ColumnConstraint>,
        id_offsets: &std::collections::HashMap<String, i64>,
    ) -> String {
        // 本批跳过的 default_value 列集合：用户指定 + 有默认值的列 30% 概率随机跳过
        use std::collections::hash_map::DefaultHasher;
        use std::hash::{Hash, Hasher};
        let mut skip_cols = default_columns.clone();
        for col in columns {
            if col.default_value.is_some() && !skip_cols.contains(&col.name) {
                let mut h = DefaultHasher::new();
                col.name.hash(&mut h);
                start_index.hash(&mut h);
                if h.finish() % 100 < 30 {
                    skip_cols.insert(col.name.clone());
                }
            }
        }

        let mut all_rows = Vec::new();
        let mut common_cols: Option<Vec<String>> = None;

        for i in 0..count {
            let (col_names, values) = Self::generate_test_row(columns, database_kind, start_index + i, &skip_cols, null_columns, constraints, id_offsets);
            if common_cols.is_none() {
                common_cols = Some(col_names.clone());
            }
            all_rows.push(values);
        }

        let cols = common_cols.unwrap_or_default();
        let col_list: Vec<String> = cols.iter().map(|c| quote_identifier(database_kind, c)).collect();
        let col_list = col_list.join(", ");
        let table_name = Self::format_table_name(table, database_kind);

        let values_str: Vec<String> = all_rows
            .iter()
            .map(|row| format!("({})", row.join(", ")))
            .collect();

        format!("INSERT INTO {} ({}) VALUES {}", table_name, col_list, values_str.join(", "))
    }

    /// 构建 MongoDB insertMany 命令字符串
    pub(super) fn build_mongo_insert_command(
        table: &TableRef,
        fields: &[(String, String)],
        start_index: usize,
        count: usize,
        constraints: &std::collections::HashMap<String, ColumnConstraint>,
    ) -> String {
        let mut docs = Vec::new();
        for i in 0..count {
            let mut doc_fields = Vec::new();
            for (field_name, field_type) in fields {
                if field_name == "_id" {
                    continue;
                }
                let value = if let Some(constraint) = constraints.get(field_name) {
                    Self::generate_constrained_value(constraint, field_type, start_index + i, field_name, true)
                } else {
                    Self::generate_mongo_value(field_type, start_index + i, field_name)
                };
                doc_fields.push(format!("\"{}\": {}", field_name, value));
            }
            docs.push(format!("{{{}}}", doc_fields.join(", ")));
        }
        format!("db.{}.insertMany([{}])", table.table, docs.join(", "))
    }

pub(super) fn refresh_active_table_preview(&mut self, reload_definition: bool) {
        let Some(WorkspaceTab::Table(tab)) = self.tabs.get_mut(self.active_tab) else {
            return;
        };

        let tab_id = tab.id.clone();
        let table = tab.table.clone();
        let database_kind = tab.database_kind;

        // 关闭限制时无分页概念，强制回到第 1 页
        if !tab.preview_limit_enabled && tab.current_page != 0 {
            tab.current_page = 0;
            tab.mongo_page_cursors.clear();
        }

        // Show spinner immediately by clearing old data
        tab.error = None;
        tab.preview = None;
        tab.editing_cell = None;
        tab.pending_cell_changes.clear();
        let definition_for_filter = tab.definition.clone();
        if reload_definition {
            tab.definition = None;
        }
        self.status_message = tr!("正在刷新...").into();
        self.status_level = StatusLevel::Pending;

        let services = self.services.clone();
        let handle = self.runtime.handle().clone();
        let (sender, receiver) = mpsc::channel();
        self.pending_table_preview.push((tab_id.clone(), receiver));

        // MongoDB 游标分页：无排序或按 _id 排序时使用 _id 游标，避免 skip() 性能问题
        let sort_active_clauses: Vec<_> = tab.preview_sort.clauses.iter().filter(|c| c.enabled && c.column.is_some()).collect();
        let use_cursor_pagination = database_kind == DatabaseKind::MongoDb
            && (sort_active_clauses.is_empty()
                || (sort_active_clauses.len() == 1
                    && sort_active_clauses[0].column.as_deref() == Some("_id")));
        let cursor_id = if tab.preview_limit_enabled && use_cursor_pagination && tab.current_page > 0 {
            tab.mongo_page_cursors.get(tab.current_page.saturating_sub(1)).cloned()
        } else {
            None
        };

        let offset = if !tab.preview_limit_enabled || cursor_id.is_some() {
            None
        } else {
            Some(tab.current_page * tab.preview_page_size.max(1) as usize)
        };
        let cursor_ref = cursor_id.as_deref();
        let preview_limit = if tab.preview_limit_enabled {
            Some(tab.preview_page_size.max(1))
        } else {
            None
        };

        let _display_sql = build_table_preview_display_sql(
            database_kind,
            &table,
            &tab.preview_filter,
            &tab.preview_sort,
            preview_limit,
            offset,
            definition_for_filter.as_ref(),
            cursor_ref,
        );
        let preview_sql = build_table_preview_sql(
            database_kind,
            &table,
            &tab.preview_filter,
            &tab.preview_sort,
            preview_limit,
            offset,
            definition_for_filter.as_ref(),
            cursor_ref,
        );
        handle.spawn(async move {
            let t_ui = std::time::Instant::now();
            let execution = QueryExecution {
                connection_id: table.connection_id.clone(),
                database: table.database.clone(),
                sql: preview_sql,
            };
            let (definition, preview) = if reload_definition {
                let (def, prev) = tokio::join!(
                    services.load_table_definition(&table),
                    services.execute_sql_no_history(execution),
                );
                (Some(def.map_err(|error| error.to_string())), prev.map_err(|error| error.to_string()))
            } else {
                (None, services.execute_sql_no_history(execution).await.map_err(|error| error.to_string()))
            };
            tracing::info!("[UI] refresh_table_preview 整体耗时: {}ms (reload_def={})", t_ui.elapsed().as_millis(), reload_definition);
            let _ = sender.send(TablePreviewLoadResult {
                tab_id,
                table_name: table.table.clone(),
                definition,
                preview,
                reloaded_definition: reload_definition,
            });
        });
    }

    /// 记录数据页的筛选条件到历史（按表隔离，每表上限 20 条）
    pub(super) fn record_table_filter_history(
        &mut self,
        connection_id: &str,
        database: &Option<String>,
        schema: &Option<String>,
        table: &str,
        state: &TableFilterState,
    ) {
        // 仅记录有效条件（存在启用且完整填写的条件）
        if table_filter_summary(state).is_none() {
            return;
        }
        let key = table_history_key(connection_id, database, schema, table);
        let entry = TableFilterHistoryEntry {
            connection_id: connection_id.to_string(),
            database: database.clone(),
            schema: schema.clone(),
            table: table.to_string(),
            state: state.clone(),
            recorded_at: chrono::Utc::now(),
        };
        // 去重：同表同条件不重复记录，仅更新时间戳并移到最前
        let entry_json = serde_json::to_string(&entry.state).unwrap_or_default();
        let list = self.filter_history.entry(key).or_default();
        list.retain(|e| serde_json::to_string(&e.state).unwrap_or_default() != entry_json);
        list.insert(0, entry);
        if list.len() > MAX_FILTER_SORT_HISTORY {
            list.truncate(MAX_FILTER_SORT_HISTORY);
        }
        save_versioned_json(&self.services, "table_filter_history", &self.filter_history);
    }

    /// 记录数据页的排序条件到历史（按表隔离，每表上限 20 条）
    pub(super) fn record_table_sort_history(
        &mut self,
        connection_id: &str,
        database: &Option<String>,
        schema: &Option<String>,
        table: &str,
        state: &TableSortState,
    ) {
        // 仅记录有效条件（存在启用且完整填写的条件）
        if table_sort_summary(state).is_none() {
            return;
        }
        let key = table_history_key(connection_id, database, schema, table);
        let entry = TableSortHistoryEntry {
            connection_id: connection_id.to_string(),
            database: database.clone(),
            schema: schema.clone(),
            table: table.to_string(),
            state: state.clone(),
            recorded_at: chrono::Utc::now(),
        };
        // 去重：同表同条件不重复记录，仅更新时间戳并移到最前
        let entry_json = serde_json::to_string(&entry.state).unwrap_or_default();
        let list = self.sort_history.entry(key).or_default();
        list.retain(|e| serde_json::to_string(&e.state).unwrap_or_default() != entry_json);
        list.insert(0, entry);
        if list.len() > MAX_FILTER_SORT_HISTORY {
            list.truncate(MAX_FILTER_SORT_HISTORY);
        }
        save_versioned_json(&self.services, "table_sort_history", &self.sort_history);
    }

pub(super) fn test_connection_form(&mut self) {
        if self.connection_form.kind == DatabaseKind::Postgres
            && self.connection_form.default_database.trim().is_empty()
        {
            self.connection_test_result = Some((false, tr!("默认数据库为必填项").into()));
            return;
        }
        let input = self.connection_form.to_input();
        let services = self.services.clone();
        let handle = self.runtime.handle().clone();
        let (sender, receiver) = mpsc::channel();
        self.pending_test_connection = Some(receiver);
        handle.spawn(async move {
            let result = match services.test_connection(input).await {
                Ok(_) => (true, tr!("连接测试成功").into()),
                Err(error) => (false, tr!("连接测试失败: {}", error)),
            };
            let _ = sender.send(result);
        });
    }

pub(super) fn save_connection_form(&mut self) {
        if self.connection_form.kind == DatabaseKind::Postgres
            && self.connection_form.default_database.trim().is_empty()
        {
            self.connection_test_result = Some((false, tr!("默认数据库为必填项").into()));
            return;
        }
        let input = self.connection_form.to_input();
        let result = if let Some(connection_id) = self.editing_connection_id.clone() {
            self.services.update_connection(&connection_id, input)
        } else {
            self.services.save_connection(input)
        };
        match result {
            Ok(_) => {
                self.is_connection_dialog_open = false;
                self.editing_connection_id = None;
                self.connection_form = ConnectionFormState::default();
                self.refresh_connections();
                self.status_message = tr!("连接已保存").into();
            }
            Err(error) => {
                self.connection_test_result = Some((false, tr!("保存连接失败: {}", error)));
            }
        }
    }

    /// 解除默认 1000 行限制，按上次执行模式重跑一次
    pub(super) fn execute_last_query_unlimited(&mut self) {
        let mode = match self.tabs.get(self.active_tab) {
            Some(WorkspaceTab::Query(tab)) => {
                if self.pending_query_executions.contains_key(&tab.id) {
                    self.status_message = tr!("该标签页已有语句正在执行").into();
                    return;
                }
                tab.last_execute_mode.clone()
            }
            _ => None,
        };
        let Some(mode) = mode else { return };
        if let Some(WorkspaceTab::Query(tab)) = self.tabs.get_mut(self.active_tab) {
            tab.force_unlimited_once = true;
        }
        self.execute_current_query(mode);
    }

/// 重新执行当前结果页对应的语句：即使编辑器内容已改动，也重跑产生该结果的 SQL。
pub(super) fn refresh_active_result(&mut self) {
    let Some(WorkspaceTab::Query(tab)) = self.tabs.get(self.active_tab) else {
        return;
    };
    if self.pending_query_executions.contains_key(&tab.id) {
        self.status_message = tr!("该标签页已有语句正在执行").into();
        return;
    }
    let Some(sql) = refresh_statement(tab) else {
        self.status_message = tr!("没有可重新执行的查询").into();
        return;
    };
    self.execute_current_query(ExecuteMode::Explicit(sql));
}

pub(super) fn execute_current_query(&mut self, mode: ExecuteMode) {
        // 文件标签页执行前先落盘，避免磁盘脚本落后于编辑器内容
        self.flush_file_tab_at(self.active_tab);
        // 重新执行会替换结果集，行号随之变化；有未保存的单元格修改时先拦住，
        // 否则这些修改会被静默丢弃。
        let has_unsaved_cells = self.tabs.get(self.active_tab).is_some_and(|tab| match tab {
            WorkspaceTab::Query(query_tab) => query_tab
                .edit_context
                .as_ref()
                .is_some_and(|ctx| ctx.has_unsaved_changes()),
            _ => false,
        });
        if has_unsaved_cells {
            self.status_level = StatusLevel::Error;
            self.status_message = tr!("有未保存的修改，请先保存或取消后再执行").into();
            return;
        }

        let Some(tab) = self.tabs.get_mut(self.active_tab) else {
            return;
        };
        let WorkspaceTab::Query(query_tab) = tab else {
            return;
        };
        // 执行状态按标签页隔离：别的标签页在跑不影响这里，同一标签页禁止并发执行。
        if self.pending_query_executions.contains_key(&query_tab.id) {
            self.status_message = tr!("该标签页已有语句正在执行").into();
            return;
        }
        // 记录本次执行模式，供结果区「显示全部」原样重跑
        query_tab.last_execute_mode = Some(mode.clone());
        let skip_row_limit = std::mem::take(&mut query_tab.force_unlimited_once);
        let Some(connection_id) = query_tab.connection_id.clone() else {
            self.status_level = StatusLevel::Error;
            self.status_message = tr!("请先选择一个连接").into();
            return;
        };
        let query_only = query_tab.query_only;

        // 如果底部面板被隐藏，重置编辑器高度
        if query_tab.editor_height.is_some() && query_tab.editor_height.unwrap() > 300.0 {
            query_tab.editor_height = Some(200.0);
        }

        let sql = match mode {
            ExecuteMode::Whole => query_tab.sql.trim().to_string(),
            ExecuteMode::Explicit(s) => s,
            ExecuteMode::Selection(selected) => {
                if let Some(sql) = selected {
                    if sql.trim().is_empty() {
                        self.status_message = tr!("请先选中要执行的语句").into();
                        query_tab
                            .messages
                            .push(tr!("未执行：请先在编辑器中选中要执行的语句").into());
                        return;
                    }
                    sql
                } else {
                    self.status_message = tr!("请先选中要执行的语句").into();
                    query_tab
                        .messages
                        .push(tr!("未执行：请先在编辑器中选中要执行的语句").into());
                    return;
                }
            }
        };

        if sql.trim().is_empty() {
            self.status_message = tr!("没有可执行的语句").into();
            query_tab
                .messages
                .push(tr!("未执行：未检测到选中语句").into());
            return;
        }

        // 按分号拆分为多条独立语句，过滤掉 DELIMITER 命令（客户端指令，非 SQL）
        let kind = self.database_kind_for_connection(&connection_id);
        let statements: Vec<String> = split_sql_statements_for(&sql, kind)
            .into_iter()
            .filter(|s| parse_delimiter_cmd(s.trim()).is_none())
            .collect();
        if statements.is_empty() {
            self.status_message = tr!("没有可执行的语句").into();
            return;
        }

        // 检测是否为 EXPLAIN 查询
        let is_explain = statements.iter().any(|s| is_explain_query(s));
        // 先释放 query_tab 的可变借用，再调用 self 的方法
        // 「仅查询」模式：只要有一条非查询语句就整体拦截，避免误改数据
        if query_only
            && let Some(blocked) = find_query_only_violation(&statements, kind)
        {
            let snippet: String = blocked.chars().take(80).collect();
            self.status_level = StatusLevel::Error;
            self.status_message = tr!("「仅查询」模式下只能执行查询语句").into();
            if let Some(WorkspaceTab::Query(query_tab)) = self.tabs.get_mut(self.active_tab) {
                query_tab.messages.push(
                    tr!(
                        "未执行：`{}` 不是查询语句；需执行写操作请先取消工具栏「仅查询」",
                        snippet
                    )
                    .into(),
                );
            }
            return;
        }
        // 重新获取可变引用
        let query_tab = match self.tabs.get_mut(self.active_tab) {
            Some(WorkspaceTab::Query(q)) => q,
            _ => return,
        };
        // 记录本次完整执行批次，供结果区刷新原样重跑（多语句时保留所有结果页）
        query_tab.last_execute_batch = Some(sql.clone());

        // 清空上一轮的结果页，避免多次执行后结果标签不断累积；
        // 本次执行内部的多条语句仍各自占用一个结果页
        close_query_results(query_tab, 0, QueryResultCloseScope::All);
        query_tab.executed_statements.clear();
        query_tab.run_result_count = 0;
        query_tab.error = None;
        query_tab.messages.clear();
        query_tab.explain_tree = None;
        query_tab.is_explain = is_explain;
        query_tab.explain_view_mode = ExplainViewMode::Tree;
        query_tab.query_explain_json = None;
        query_tab.edit_context = None;
        query_tab.edit_context_pending = false;
        query_tab.row_limit_applied = false;
        // Postgres 需要 FORMAT JSON
        let statements: Vec<String> = if is_explain && kind == DatabaseKind::Postgres {
            statements.iter().map(|s| transform_explain_for_postgres(s)).collect()
        } else {
            statements
        };

        // 默认给没有 LIMIT 的只读查询追加 LIMIT 1000（工具栏「限制 1000 行」可关闭）
        let (statements, row_limit_applied) =
            if query_tab.limit_result_rows && !is_explain && !skip_row_limit {
            let mut applied = false;
            let limited: Vec<String> = statements
                .into_iter()
                .map(|statement| match apply_default_row_limit(&statement, kind) {
                    Some(limited) => {
                        applied = true;
                        limited
                    }
                    None => statement,
                })
                .collect();
            (limited, applied)
        } else {
            (statements, false)
        };
        query_tab.row_limit_applied = row_limit_applied;
        if row_limit_applied {
            query_tab.messages.push(
                tr!("已默认限制前 1000 行；可在工具栏取消「限制 1000 行」以查询全部").into(),
            );
        }

        // 执行开始：打开消息面板
        query_tab.active_bottom_tab = QueryBottomTab::Messages;
        query_tab.open_bottom_panel();

        let tab_id = query_tab.id.clone();
        let session_id = tab_id.clone();
        let database = query_tab.database.clone();
        let services = self.services.clone();
        let handle = self.runtime.handle().clone();
        let (sender, receiver) = mpsc::channel();
        let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        self.pending_query_executions
            .insert(tab_id.clone(), receiver);
        query_tab.cancel_flag = Some(cancel.clone());
        self.status_message = tr!("正在执行...").into();
        let explain_flag = is_explain;

        handle.spawn(async move {
            let total = statements.len();
            let mut idx: usize = 0;
            let mut last_statement = String::new();
            // 逐条执行：每条完成即推送结果，保持用户变量持久性
            let completed = services
                .execute_sql_batch_streaming(
                    &connection_id,
                    database.as_deref(),
                    statements.clone(),
                    Some(session_id.as_str()),
                    cancel,
                    |statement, result| {
                        last_statement = statement.clone();
                        let result = result.map_err(|e| e.to_string());
                        let is_err = result.is_err();
                        let is_last = idx == total - 1 || is_err;
                        let _ = sender.send(QueryExecutionLoadResult {
                            tab_id: tab_id.clone(),
                            connection_id: connection_id.clone(),
                            sql: statement.clone(),
                            statement: statement.clone(),
                            result,
                            is_last,
                            is_explain: explain_flag,
                            cancelled: false,
                        });
                        idx += 1;
                        !is_err
                    },
                )
                .await;
            // 被取消时补一条收尾消息，让结果区显示「已取消」并恢复工具栏状态
            if !completed {
                let _ = sender.send(QueryExecutionLoadResult {
                    tab_id,
                    connection_id,
                    sql: last_statement.clone(),
                    statement: last_statement,
                    result: Err(tr!("已取消").to_string()),
                    is_last: true,
                    is_explain: explain_flag,
                    cancelled: true,
                });
            }
        });
    }

pub(super) fn execute_explain_query(&mut self, mode: ExecuteMode) {
        let Some(tab) = self.tabs.get(self.active_tab) else { return };
        let WorkspaceTab::Query(query_tab) = tab else { return };

        let sql = match mode {
            ExecuteMode::Whole => query_tab.sql.trim().to_string(),
            ExecuteMode::Selection(Some(ref s)) if !s.trim().is_empty() => s.clone(),
            _ => {
                self.status_message = tr!("请先选中要执行的语句").into();
                return;
            }
        };
        if sql.is_empty() {
            self.status_message = tr!("没有可执行的语句").into();
            return;
        }

        let Some(connection_id) = query_tab.connection_id.clone() else {
            self.status_message = tr!("请先选择一个连接").into();
            return;
        };
        let kind = self.database_kind_for_connection(&connection_id);

        // 逐条加 EXPLAIN：整段只拼一次前缀时，后续语句会被 execute_current_query
        // 按分号拆开后真实执行。
        let statements = build_explain_statements(&sql, kind);
        if statements.is_empty() {
            self.status_message = tr!("没有可执行的语句").into();
            return;
        }
        self.execute_current_query(ExecuteMode::Explicit(statements.join(";\n")));
    }

pub(super) fn trigger_sql_dump(
        &mut self,
        connection_id: String,
        database: Option<String>,
        schema: Option<String>,
        table: Option<String>,
        is_view: bool,
        db_kind: DatabaseKind,
        include_data: bool,
    ) {
        if self.sql_dump_task.is_some() {
            self.status_level = StatusLevel::Error;
            self.status_message = tr!("已有转储任务正在进行").into();
            return;
        }
        let suffix = if include_data { "structure_data" } else { "structure" };
        let default_name = table.as_deref().unwrap_or("database_dump");
        let dialog = if db_kind == DatabaseKind::MongoDb {
            FileDialog::new()
                .add_filter("MongoDB Shell", &["js"])
                .set_file_name(format!("{default_name}_{suffix}.js"))
        } else {
            FileDialog::new()
                .add_filter("SQL", &["sql"])
                .set_file_name(format!("{default_name}_{suffix}.sql"))
        };
        let Some(path) = dialog.save_file() else {
            return;
        };

        let services = self.services.clone();
        let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let cancel_for_task = cancel.clone();
        let (sender, receiver) = std::sync::mpsc::channel();
        let progress_sender = sender.clone();
        let handle = self.runtime.handle().clone();
        let path_clone = path.clone();
        let path_clone_for_status = path.clone();

        handle.spawn(async move {
            let mut on_progress = move |progress: app_services::DumpProgress| {
                let _ = progress_sender.send(SqlDumpEvent::Progress(progress));
            };
            let result = if let Some(table_name) = &table {
                // Single table dump
                let table_ref = core_domain::TableRef {
                    connection_id: connection_id.clone(),
                    database: database.clone(),
                    schema: schema.clone(),
                    table: table_name.clone(),
                    is_view,
                };
                services
                    .dump_table_sql_to_file(
                        &table_ref,
                        include_data,
                        db_kind,
                        &path_clone,
                        &cancel_for_task,
                        &mut on_progress,
                    )
                    .await
            } else {
                // Database dump (all tables)
                let db = database.as_deref().unwrap_or("");
                services
                    .dump_database_sql_to_file(
                        &connection_id,
                        db,
                        schema.as_deref(),
                        include_data,
                        db_kind,
                        &path_clone,
                        &cancel_for_task,
                        &mut on_progress,
                    )
                    .await
            };
            let _ = sender.send(SqlDumpEvent::Done(result.map_err(|e| e.to_string())));
        });

        self.sql_dump_task = Some(SqlDumpTask {
            receiver,
            cancel,
            progress: app_services::DumpProgress {
                table_index: 0,
                table_total: 0,
                table_name: String::new(),
                bytes_written: 0,
                table_done: false,
            },
            started: std::time::Instant::now(),
            path: path_clone_for_status,
        });
        self.status_level = StatusLevel::Pending;
        self.status_message = tr!("正在生成转储…").into();
    }

    /// 请求取消正在进行的转储；取消在下一个安全检查点生效。
    pub(super) fn cancel_sql_dump(&mut self) {
        if let Some(task) = &self.sql_dump_task {
            task.cancel
                .store(true, std::sync::atomic::Ordering::Relaxed);
            self.status_level = StatusLevel::Pending;
            self.status_message = tr!("正在取消转储…").into();
        }
    }

pub(super) fn refresh_active_workspace(&mut self) {
        if let Some(WorkspaceTab::Table(tab)) = self.tabs.get(self.active_tab)
            && !tab.pending_cell_changes.is_empty()
        {
            self.status_level = StatusLevel::Error;
            self.status_message = tr!("有未保存的修改，请先保存后再刷新、排序或翻页").into();
            return;
        }
        match self.tabs.get_mut(self.active_tab) {
            Some(WorkspaceTab::Table(_)) => {
                self.refresh_active_table_preview(true);
                self.status_message = tr!("已刷新当前表数据").into();
            }
            Some(WorkspaceTab::Query(tab)) => {
                let selected = tab.cursor_range.and_then(|r| {
                    if !r.is_empty() {
                        Some(r.slice_str(&tab.sql).to_string())
                    } else {
                        None
                    }
                });
                if selected.as_deref().map_or(false, |s| !s.trim().is_empty()) {
                    self.execute_current_query(ExecuteMode::Selection(selected));
                } else {
                    self.execute_current_query(ExecuteMode::Whole);
                }
            }
            Some(WorkspaceTab::CreateTable(_)) => {}
            Some(WorkspaceTab::TableSummary(tab)) => {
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
                self.status_message = if tab.database_kind == DatabaseKind::MongoDb { tr!("正在刷新集合信息...").into() } else { tr!("正在刷新表信息...").into() };
            }
            Some(WorkspaceTab::SchemaSummary(tab)) => {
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
            Some(WorkspaceTab::Dashboard) | Some(WorkspaceTab::SlowQuery(_)) | Some(WorkspaceTab::Routine(_)) | None => {
                self.refresh_connections();
                self.status_message = tr!("已刷新连接列表").into();
            }
        }
    }

pub(super) fn get_result_data_sample(&self, max_rows: usize) -> String {
        let tab = match self.tabs.get(self.active_tab) {
            Some(WorkspaceTab::Query(tab)) => tab,
            _ => return String::new(),
        };
        let result = match tab.result.as_ref() {
            Some(r) => r,
            None => return String::new(),
        };
        let mut output = String::new();
        // 表头
        for (i, col) in result.columns.iter().enumerate() {
            if i > 0 { output.push('\t'); }
            output.push_str(col);
        }
        output.push('\n');
        // 数据行
        for (row_idx, row) in result.rows.iter().enumerate() {
            if row_idx >= max_rows { break; }
            for (i, col) in result.columns.iter().enumerate() {
                if i > 0 { output.push('\t'); }
                if let Some(cell) = row.get(col) {
                    output.push_str(&cell.display_text());
                }
            }
            output.push('\n');
        }
        output
    }

pub(super) fn populate_schema_cache(&mut self, connection_id: &str) {
        // Recursively walk the entire tree: Connection → Database → Schema → Table/View
        let roots = self.roots_by_connection.get(connection_id).cloned();
        let mut stack: Vec<ExplorerNode> = roots.unwrap_or_default();

        while let Some(node) = stack.pop() {
            match node.node_type {
                ExplorerNodeType::Database => {
                    self.schema_cache.add_database(connection_id, node.name.clone());
                }
                ExplorerNodeType::Schema => {
                    self.schema_cache.add_schema(connection_id, node.name.clone());
                }
                ExplorerNodeType::Table | ExplorerNodeType::View => {
                    let is_view = matches!(node.node_type, ExplorerNodeType::View);
                    self.schema_cache.add_table(
                        connection_id,
                        node.database.as_deref(),
                        node.schema.as_deref(),
                        node.name.clone(),
                        is_view,
                    );
                }
                _ => {}
            }
            // Push children so we traverse the full depth
            if let Some(children) = self.children_by_node.get(&node.id) {
                for child in children {
                    stack.push(child.clone());
                }
            }
        }
    }

pub(super) fn prepare_batch_save_data(&self) -> (Option<BatchSaveData>, AppServices, tokio::runtime::Handle) {
        let services = self.services.clone();
        let handle = self.runtime.handle().clone();
        let Some(WorkspaceTab::Table(tab)) = self.tabs.get(self.active_tab) else {
            return (None, services, handle);
        };
        if tab.pending_cell_changes.is_empty() {
            return (None, services, handle);
        }
        let mut changes_by_row: std::collections::HashMap<usize, Vec<(String, PendingCellChange)>> = std::collections::HashMap::new();
        for ((row_idx, col), change) in &tab.pending_cell_changes {
            changes_by_row.entry(*row_idx).or_default().push((col.clone(), change.clone()));
        }
        let rows = tab.preview.as_ref().map(|p| p.rows.clone()).unwrap_or_default();
        let data = BatchSaveData {
            changes_by_row,
            database_kind: tab.database_kind,
            table: tab.table.clone(),
            definition: tab.definition.clone(),
            rows,
            mongo_types: tab.preview.as_ref().map(|p| p.mongo_types.clone()).unwrap_or_default(),
            tab_id: tab.id.clone(),
        };
        (Some(data), services, handle)
    }

    /// 检测查询是否为简单单表 SELECT，若是则初始化编辑上下文并异步加载表定义。
    ///
    /// 需要访问数据库才能确定的两种情况（`EXECUTE stmt` 回查、表名被变量截断）
    /// 一律放到后台任务，绝不在 UI 线程上等数据库往返。
    pub(super) fn try_init_query_edit_context(&mut self, trigger: QueryEditContextTrigger) {
        if let Some(WorkspaceTab::Query(tab)) = self
            .tabs
            .iter_mut()
            .find(|t| matches!(t, WorkspaceTab::Query(q) if q.id == trigger.tab_id))
        {
            tab.edit_context_pending = true;
        }
        let db_kind = self.database_kind_for_connection(&trigger.connection_id);
        let is_execute = trigger.sql.trim().to_ascii_lowercase().starts_with("execute ");

        let execute_variable = is_execute
            .then(|| Self::execute_variable_name(&trigger))
            .flatten();

        // 纯本地解析：直接 SELECT，或 EXECUTE + SET @var = CONCAT(...) 拼出的动态 SQL。
        // 后者完全不依赖连接会话，避免 SELECT @var 落到连接池的另一条连接上。
        let local_resolved: Option<(TableRef, String)> = if is_execute {
            prepared_statement_sql(&trigger.sql, &trigger.all_statements).and_then(|sql| {
                analyze_simple_select(
                    &sql,
                    &trigger.connection_id,
                    trigger.database.as_deref(),
                    db_kind,
                )
                .map(|table| (table, sql))
            })
        } else {
            parse_simple_select_table_with_context(
                &trigger.sql,
                &trigger.all_statements,
                &trigger.connection_id,
                trigger.database.as_deref(),
                db_kind,
            )
            .or_else(|| {
                parse_simple_select_table(
                    &trigger.sql,
                    &trigger.connection_id,
                    trigger.database.as_deref(),
                    db_kind,
                )
                .map(|tr| (tr, trigger.sql.clone()))
            })
        };

        let execute_lookup = execute_variable.is_some() && local_resolved.is_none();
        let partial_lookup = local_resolved
            .as_ref()
            .is_some_and(|(tr, _)| self.needs_partial_table_lookup(tr, &trigger, db_kind));

        if !execute_lookup && !partial_lookup {
            self.finish_query_edit_context(trigger, local_resolved, None, None);
            return;
        }

        let services = self.services.clone();
        let handle = self.runtime.handle().clone();
        let (sender, receiver) = mpsc::channel();
        self.pending_edit_context_resolve.push(receiver);
        let task_trigger = trigger.clone();
        let partial_candidate = local_resolved.as_ref().map(|(tr, _)| tr.clone());
        handle.spawn(async move {
            let resolved_sql = if execute_lookup {
                match Self::execute_variable_name(&task_trigger) {
                    Some(var_name) => {
                        let sql = format!("SELECT {var_name}");
                        match services
                            .execute_sql_no_history(QueryExecution {
                                connection_id: task_trigger.connection_id.clone(),
                                database: task_trigger.database.clone(),
                                sql,
                            })
                            .await
                        {
                            Ok(result) => result
                                .rows
                                .first()
                                .and_then(|row| row.values().next()?.as_text())
                                .map(|s| s.to_string())
                                .filter(|sql| !sql.is_empty()),
                            Err(_) => None,
                        }
                    }
                    None => None,
                }
            } else {
                None
            };

            let partial_table = match (partial_lookup, partial_candidate.as_ref()) {
                (true, Some(candidate)) => {
                    Self::resolve_partial_table_in_db(&services, candidate, &task_trigger, db_kind)
                        .await
                }
                _ => None,
            };

            let _ = sender.send(EditContextResolution {
                trigger: task_trigger,
                resolved_sql,
                partial_table,
            });
        });
    }

    /// 解析完成后确定表引用并异步加载表定义。
    pub(super) fn finish_query_edit_context(
        &mut self,
        trigger: QueryEditContextTrigger,
        local_resolved: Option<(TableRef, String)>,
        resolved_sql: Option<String>,
        partial_table: Option<TableRef>,
    ) {
        let db_kind = self.database_kind_for_connection(&trigger.connection_id);

        let resolved = match resolved_sql {
            Some(sql) => analyze_simple_select(
                &sql,
                &trigger.connection_id,
                trigger.database.as_deref(),
                db_kind,
            )
            .map(|tr| (tr, sql)),
            None => local_resolved,
        };

        let (table_ref, source_sql) = match resolved {
            Some((tr, sql)) => (Some(tr), sql),
            None => (None, trigger.sql.clone()),
        };

        // 如果表名/模式名以 _ 结尾（被变量截断），尝试在 schema cache 中前缀匹配，
        // 再退回到后台已经查到的结果。
        let table_ref = table_ref.and_then(|tr| {
            let needs_resolve =
                tr.table.ends_with('_') || tr.schema.as_ref().is_some_and(|s| s.ends_with('_'));
            if needs_resolve {
                resolve_partial_table_ref(&tr, &self.schema_cache, &trigger).or(partial_table)
            } else {
                Some(tr)
            }
        });
        let Some(table_ref) = table_ref else {
            // 非简单查询，清除编辑上下文
            if let Some(WorkspaceTab::Query(tab)) = self
                .tabs
                .iter_mut()
                .find(|t| matches!(t, WorkspaceTab::Query(q) if q.id == trigger.tab_id))
            {
                tab.edit_context = None;
                tab.edit_context_pending = false;
                let sel = tab.current_selections_mut();
                sel.cell_selection_anchor = None;
                sel.cell_selection_current = None;
                sel.cell_selection_typing = false;
                sel.cell_selection_input.clear();
                sel.cell_selection_is_null = false;
            }
            return;
        };

        // 不立即创建 edit_context（等定义加载完成后在 poll_query_definition 中创建）
        // 这样旧的 edit_context 保持可见，避免工具栏闪烁导致表格跳动

        // 异步加载表定义
        let services = self.services.clone();
        let handle = self.runtime.handle().clone();
        let (sender, receiver) = mpsc::channel();
        self.pending_query_definition.push(receiver);
        let tab_id = trigger.tab_id;
        let result_index = trigger.result_index;
        let tr = table_ref.clone();
        let sk = source_sql.clone();
        handle.spawn(async move {
            let definition = services
                .load_table_definition(&table_ref)
                .await
                .map_err(|error| error.to_string());
            let _ = sender.send(QueryDefinitionLoadResult {
                tab_id,
                result_index,
                definition,
                table_ref: tr,
                db_kind,
                source_sql: sk,
            });
        });
    }

    /// 表名以 `_` 结尾且本地缓存无法确定时，才需要查库。
    fn needs_partial_table_lookup(
        &self,
        table: &TableRef,
        trigger: &QueryEditContextTrigger,
        db_kind: DatabaseKind,
    ) -> bool {
        let needs_resolve =
            table.table.ends_with('_') || table.schema.as_ref().is_some_and(|s| s.ends_with('_'));
        if !needs_resolve {
            return false;
        }
        if !matches!(db_kind, DatabaseKind::MySql | DatabaseKind::Postgres) {
            return false;
        }
        if resolve_partial_table_ref(table, &self.schema_cache, trigger).is_some() {
            return false;
        }
        // 表清单已完整加载时，缓存里没有就是真的没有。
        !self.schema_cache.has_tables(&table.connection_id)
    }

    /// 轮询编辑上下文的后台解析结果。
    pub(super) fn poll_edit_context_resolve(&mut self) {
        let mut index = 0;
        while index < self.pending_edit_context_resolve.len() {
            let received = self.pending_edit_context_resolve[index].try_recv();
            match received {
                Ok(result) => {
                    self.pending_edit_context_resolve.remove(index);
                    self.finish_query_edit_context(
                        result.trigger,
                        None,
                        result.resolved_sql,
                        result.partial_table,
                    );
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    index += 1;
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.pending_edit_context_resolve.remove(index);
                }
            }
        }
    }

    /// 当 schema cache 中找不到匹配的表时，查询数据库 information_schema 前缀匹配。
    /// 该函数在后台任务里执行，不能调用 `block_on`。
    async fn resolve_partial_table_in_db(
        services: &AppServices,
        partial: &TableRef,
        trigger: &QueryEditContextTrigger,
        db_kind: DatabaseKind,
    ) -> Option<TableRef> {
        let partial_schema = partial.schema.as_deref().unwrap_or("");
        let partial_table = &partial.table;
        let schema_pattern = format!("{partial_schema}%");
        let table_pattern = format!("{partial_table}%");

        let sql = match db_kind {
            DatabaseKind::MySql => format!(
                "SELECT table_schema, table_name FROM information_schema.tables WHERE table_schema LIKE '{}' AND table_name LIKE '{}' LIMIT 10",
                schema_pattern.replace('\'', "''"),
                table_pattern.replace('\'', "''"),
            ),
            DatabaseKind::Postgres => format!(
                "SELECT table_schema, table_name FROM information_schema.tables WHERE table_schema LIKE '{}' AND table_name LIKE '{}' LIMIT 10",
                schema_pattern.replace('\'', "''"),
                table_pattern.replace('\'', "''"),
            ),
            DatabaseKind::MongoDb | DatabaseKind::Sqlite => return None,
        };

        let result = services
            .execute_sql_no_history(QueryExecution {
                connection_id: partial.connection_id.clone(),
                database: trigger.database.clone(),
                sql,
            })
            .await
            .ok()?;

        let row = result.rows.first()?;
        let schema_val = row.get("table_schema").and_then(|v| v.as_text()).unwrap_or("");
        let table_val = row.get("table_name").and_then(|v| v.as_text()).unwrap_or("");
        if table_val.is_empty() {
            return None;
        }
        Some(TableRef {
            connection_id: partial.connection_id.clone(),
            database: trigger.database.clone(),
            schema: if schema_val.is_empty() {
                None
            } else {
                Some(schema_val.to_string())
            },
            table: table_val.to_string(),
            is_view: false,
        })
    }

    /// 从 `EXECUTE stmt` 回溯到 `PREPARE stmt FROM @var` 的变量名。
    fn execute_variable_name(trigger: &QueryEditContextTrigger) -> Option<String> {
        let trimmed = trigger.sql.trim();
        let stmt_name = trimmed[8..].split_whitespace().next().unwrap_or("");
        let stmt_lower = stmt_name.to_ascii_lowercase();
        let var_name = extract_prepare_var_name(&stmt_lower, &trigger.all_statements)?;
        has_variable_definition(&var_name, &trigger.all_statements).then_some(var_name)
    }

    /// 根据当前筛选标签返回对应的数据源
    pub(super) fn summary_display_items(tab: &TableSummaryTabState) -> &Vec<driver_api::TableSummary> {
        match tab.filter {
            SummaryFilter::Tables | SummaryFilter::Views => &tab.table_summaries,
            SummaryFilter::Procedures | SummaryFilter::Functions => &tab.routine_summaries,
        }
    }

    pub(super) fn active_table_row_contexts(
        &self,
        row_indices: &[usize],
    ) -> Option<(
        DatabaseKind,
        TableRef,
        Option<TableDefinition>,
        Vec<BTreeMap<String, QueryCellValue>>,
    )> {
        let WorkspaceTab::Table(tab) = self.tabs.get(self.active_tab)? else {
            return None;
        };
        if row_indices.is_empty() {
            return None;
        }
        let mut rows = Vec::with_capacity(row_indices.len());
        for row_index in row_indices {
            rows.push(tab.preview.as_ref()?.rows.get(*row_index)?.clone());
        }
        Some((
            self.database_kind_for_connection(&tab.table.connection_id),
            tab.table.clone(),
            tab.definition.clone(),
            rows,
        ))
    }

    /// 直接在内存中应用 DDL 操作结果，无需重新连接数据库
    pub(super) fn apply_ddl_to_cache(&mut self, conn_id: &str, action: &DdlAction, _new_name: &str) {
        match action {
            DdlAction::CreateDatabase { .. }
            | DdlAction::DropDatabase { .. }
            | DdlAction::RenameDatabase { .. } => {
                // 不清 roots_by_connection，让旧数据继续显示，避免树闪烁/折叠
                self.database_cache.remove(conn_id);
                self.children_by_node.retain(|k, _| !k.starts_with(conn_id));
                // 标记加载中，侧边栏显示 spinner
                self.loading_connections.insert(conn_id.to_string());
                // 清除可能阻塞的旧请求，确保新请求一定发出
                self.pending_database_list.clear();
                self.request_list_databases(Some(conn_id.to_string()));
            }
            DdlAction::CreateSchema { database, .. }
            | DdlAction::RenameSchema { database, .. }
            | DdlAction::DropSchema { database, .. } => {
                let prefix = format!("{}:{}", conn_id, database);
                self.children_by_node.retain(|k, _| !k.starts_with(&prefix));
            }
            DdlAction::DropTable { connection_id, database, schema, kind, .. }
            | DdlAction::RenameTable { connection_id, database, schema, kind, .. }
            | DdlAction::CopyTable { connection_id, database, schema, kind, .. } => {
                // 清除父节点的 children 缓存，并触发重新加载
                let parent_id = match kind {
                    core_domain::DatabaseKind::Postgres => {
                        if let Some(s) = schema {
                            format!("pg-schema:{}:{}:{}", connection_id, database, s)
                        } else {
                            format!("pg-db:{}:{}", connection_id, database)
                        }
                    }
                    core_domain::DatabaseKind::MongoDb => {
                        format!("mongo-db:{}:{}", connection_id, database)
                    }
                    core_domain::DatabaseKind::Sqlite => {
                        format!("sqlite-db:{}:{}", connection_id, database)
                    }
                    _ => format!("mysql-db:{}:{}", connection_id, database),
                };
                self.children_by_node.remove(&parent_id);
                self.children_by_node.remove(&format!("pg-db:{}:{}", connection_id, database));
                self.reload_node_children(&conn_id, &parent_id);
            }
            DdlAction::DropRoutine { connection_id, database, schema, kind, .. } => {
                let parent_id = match kind {
                    core_domain::DatabaseKind::Postgres => {
                        if let Some(s) = schema {
                            format!("pg-schema:{}:{}:{}", connection_id, database, s)
                        } else {
                            format!("pg-db:{}:{}", connection_id, database)
                        }
                    }
                    _ => format!("mysql-db:{}:{}", connection_id, database),
                };
                self.children_by_node.remove(&parent_id);
                self.reload_node_children(&conn_id, &parent_id);
            }
            DdlAction::TruncateTable { .. } => {
                // 清空不影响表结构，无需刷新侧边栏树
            }
        }
    }

    /// 将筛选历史还原到当前活动数据页并刷新
    pub(super) fn apply_filter_history(&mut self, state: &TableFilterState) {
        if let Some(WorkspaceTab::Table(tab)) = self.tabs.get_mut(self.active_tab) {
            tab.preview_filter = state.clone();
            let columns = table_filter_columns(tab);
            ensure_table_filter_column(&mut tab.preview_filter, &columns);
            tab.current_page = 0;
            tab.mongo_page_cursors.clear();
            tab.show_preview_filter = true;
        }
        self.pending_refresh_active_table = Some(false);
    }

    /// 将排序历史还原到当前活动数据页并刷新
    pub(super) fn apply_sort_history(&mut self, state: &TableSortState) {
        if let Some(WorkspaceTab::Table(tab)) = self.tabs.get_mut(self.active_tab) {
            tab.preview_sort = state.clone();
            let columns = table_filter_columns(tab);
            ensure_table_sort_column(&mut tab.preview_sort, &columns);
            tab.current_page = 0;
            tab.mongo_page_cursors.clear();
            tab.show_preview_sort = true;
        }
        self.pending_refresh_active_table = Some(false);
    }

    pub(super) fn confirm_pending_delete_rows(&mut self) {
        let Some(pending) = self.pending_delete_confirmation.take() else {
            return;
        };
        if self.active_tab != pending.active_tab {
            self.status_message = tr!("删除确认已过期，请重新选择记录").into();
            return;
        }
        self.delete_active_table_rows(&pending.row_indices);
    }

    /// 当前活动数据页的表维度历史 key
    pub(super) fn current_table_history_key(&self) -> Option<String> {
        match self.tabs.get(self.active_tab) {
            Some(WorkspaceTab::Table(tab)) => Some(table_history_key(
                &tab.table.connection_id,
                &tab.table.database,
                &tab.table.schema,
                &tab.table.table,
            )),
            _ => None,
        }
    }

    pub(super) fn autocomplete_table_load_key(table_ref: &TableRef) -> String {
        format!(
            "{}|{}|{}|{}",
            table_ref.connection_id,
            table_ref.database.as_deref().unwrap_or(""),
            table_ref.schema.as_deref().unwrap_or(""),
            table_ref.table
        )
    }

    pub(super) fn execute_copy_table(&mut self, node: &ExplorerNode, include_data: bool) {
        let new_name = self.compute_copy_table_name(node);
        let action = DdlAction::CopyTable {
            connection_id: node.connection_id.clone(),
            database: node.database.clone().unwrap_or_default(),
            schema: node.schema.clone(),
            name: node.name.clone(),
            new_name: new_name.clone(),
            include_data,
            is_view: matches!(node.node_type, ExplorerNodeType::View),
            kind: self.database_kind_for_connection(&node.connection_id),
        };
        self.spawn_ddl_action(action, String::new(), String::new(), String::new(), String::new());
    }

    pub(super) fn execute_create_table(&mut self) {
        let Some(WorkspaceTab::CreateTable(tab)) = self.tabs.get_mut(self.active_tab) else {
            return;
        };
        if tab.table_name.trim().is_empty() {
            tab.error = Some(tr!("请输入表名").into());
            return;
        }
        if tab.loading {
            return;
        }
        let sql = generate_create_table_sql(tab);
        let connection_id = tab.connection_id.clone();
        let database = Some(tab.database.clone());
        tab.loading = true;
        tab.error = None;
        self.status_message = tr!("正在创建表...").into();

        let services = self.services.clone();
        let handle = self.runtime.handle().clone();
        let (sender, receiver) = mpsc::channel();
        self.pending_create_table = Some(receiver);

        handle.spawn(async move {
            let result = services.execute_sql_no_history(QueryExecution {
                connection_id,
                database,
                sql,
            }).await;
            let _ = sender.send(result.map(|r| {
                let _ = r.affected_rows;
            }).map_err(|e| e.to_string()));
        });
    }

    pub(super) fn export_active_result(&mut self, format: ExportFormat) {
        let db_kind = match self.tabs.get(self.active_tab) {
            Some(WorkspaceTab::Table(tab)) => Some(tab.database_kind),
            Some(WorkspaceTab::Query(tab)) => tab.connection_id.as_deref()
                .map(|cid| self.database_kind_for_connection(cid)),
            _ => None,
        };
        let is_mongo = db_kind == Some(DatabaseKind::MongoDb);
        let (filter_name, extensions): (&str, &[&str]) = match format {
            ExportFormat::Csv => ("CSV", &["csv"]),
            ExportFormat::Xlsx => ("Excel", &["xlsx"]),
            ExportFormat::Sql if is_mongo => ("MongoDB Shell", &["js"]),
            ExportFormat::Sql => ("SQL", &["sql"]),
        };
        let Some(path) = FileDialog::new().add_filter(filter_name, extensions).save_file() else {
            return;
        };
        let result = match self.tabs.get(self.active_tab) {
            Some(WorkspaceTab::Query(tab)) => tab.result.clone(),
            Some(WorkspaceTab::Table(tab)) => tab.preview.clone(),
            Some(WorkspaceTab::CreateTable(_)) | Some(WorkspaceTab::Dashboard) | Some(WorkspaceTab::SlowQuery(_)) | Some(WorkspaceTab::TableSummary(_)) | Some(WorkspaceTab::SchemaSummary(_)) | Some(WorkspaceTab::Routine(_)) => None,
            None => None,
        };
        let Some(result) = result else {
            self.status_message = tr!("当前没有可导出的结果").into();
            return;
        };
        let res = match format {
            ExportFormat::Csv => self.services.export_query_result_csv(&result, &path),
            ExportFormat::Xlsx => self.services.export_query_result_xlsx(&result, &path),
            ExportFormat::Sql => {
                let table_name = match self.tabs.get(self.active_tab) {
                    Some(WorkspaceTab::Table(tab)) => tab.table.table.clone(),
                    _ => "query_result".to_string(),
                };
                if is_mongo {
                    self.services.export_query_result_mongo(&result, &table_name, &path)
                } else {
                    // 查询结果没有列类型信息，导出时按连接方言转义标识符和字符串
                    let kind = db_kind.unwrap_or(DatabaseKind::MySql);
                    self.services.export_query_result_sql(&result, &table_name, kind, &path)
                }
            }
        };
        match res {
            Ok(_) => self.status_message = tr!("已导出到 {}", path.display()),
            Err(error) => self.status_message = tr!("导出失败: {}", error),
        }
    }

    /// 保存后重新执行查询 SQL 以刷新结果
    pub(super) fn re_execute_query_tab_sql(&mut self, source_sql: &str) {
        // 只有简单 SELECT 才能重新执行；EXECUTE/PREPARE 等动态 SQL 无法直接重跑
        let lower = source_sql.trim().to_ascii_lowercase();
        if !lower.starts_with("select ") {
            // 清除编辑状态但不重新执行
            if let Some(WorkspaceTab::Query(tab)) = self.tabs.get_mut(self.active_tab) {
                if let Some(ref mut ctx) = tab.edit_context {
                    ctx.editing_cell = None;
                    ctx.pending_cell_changes.clear();
                }
            }
            return;
        }
        let is_query_tab =
            matches!(self.tabs.get(self.active_tab), Some(WorkspaceTab::Query(_)));
        if !is_query_tab {
            return;
        }
        // 走统一的异步执行通道重跑：此前在 UI 线程 block_on 执行 SELECT，
        // 慢查询会直接把界面卡住。
        self.execute_current_query(ExecuteMode::Explicit(source_sql.to_string()));
    }

    pub(super) fn request_delete_active_table_rows(&mut self, mut row_indices: Vec<usize>) {
        let Some(WorkspaceTab::Table(tab)) = self.tabs.get(self.active_tab) else {
            return;
        };
        if tab.table.is_view {
            self.status_message = tr!("视图暂不支持删除记录").into();
            return;
        }
        row_indices.sort_unstable();
        row_indices.dedup();
        if row_indices.is_empty() {
            self.status_message = tr!("请先选择要删除的记录").into();
            return;
        }
        self.pending_delete_confirmation = Some(PendingDeleteConfirmation {
            active_tab: self.active_tab,
            table_name: tab.title.clone(),
            row_indices,
            confirm_on_enter: false,
        });
    }

    pub(super) fn save_pending_insert_row(&mut self) {
        let Some(WorkspaceTab::Table(tab)) = self.tabs.get(self.active_tab) else {
            return;
        };
        if tab.table.is_view {
            self.status_message = tr!("视图暂不支持新增记录").into();
            return;
        }
        let database_kind = tab.database_kind;
        let columns = table_editable_columns(tab);
        let Some(values) = tab.pending_insert_row.as_ref() else {
            self.status_message = tr!("当前没有新增记录").into();
            return;
        };
        let table = tab.table.clone();
        let values = values.clone();
        let Some(sql) =
            build_insert_sql_for_pending_row(database_kind, &table, &columns, &values)
        else {
            self.status_message = tr!("请至少填写一个字段后再保存").into();
            return;
        };
        self.spawn_table_mutation(sql, tr!("新增记录成功"), TableMutationFollowUp::InsertRow);
    }

    /// 保存查询页的单元格修改（后台执行，结果由 poll_query_batch_save 处理）
    pub(super) fn save_query_tab_cell_changes(&mut self) {
        if !self.pending_query_batch_save_result.is_empty() {
            self.status_message = tr!("正在保存修改...").into();
            return;
        }
        let database_kind: DatabaseKind;
        let table: TableRef;
        let definition: Option<TableDefinition>;
        let source_sql: String;
        let mut sql_statements: Vec<String> = Vec::new();

        if let Some(WorkspaceTab::Query(tab)) = self.tabs.get(self.active_tab) {
            let Some(ref edit_ctx) = tab.edit_context else {
                return;
            };
            if edit_ctx.pending_cell_changes.is_empty() {
                self.status_message = tr!("没有待保存的修改").into();
                return;
            }
            database_kind = edit_ctx.database_kind;
            table = edit_ctx.table_ref.clone();
            definition = edit_ctx.definition.clone();
            source_sql = edit_ctx.source_sql.clone();
            let rows = tab.result.as_ref().map(|r| r.rows.clone()).unwrap_or_default();
            let pk_columns: Vec<String> = definition.as_ref()
                .map(|def| def.columns.iter().filter(|c| c.primary_key).map(|c| c.name.clone()).collect())
                .unwrap_or_default();
            // 没有主键时无法安全定位行（整行匹配会把重复行一起改掉），直接拒绝。
            if database_kind != DatabaseKind::MongoDb && pk_columns.is_empty() {
                self.status_level = StatusLevel::Error;
                self.status_message =
                    tr!("该表没有主键，无法安全定位行，已禁止保存").into();
                return;
            }

            // 按行分组
            let mut changes_by_row: std::collections::BTreeMap<usize, Vec<(&String, &PendingCellChange)>> = std::collections::BTreeMap::new();
            for ((row_idx, col), change) in &edit_ctx.pending_cell_changes {
                changes_by_row.entry(*row_idx).or_default().push((col, change));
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
                                QueryCellValue::Bytes(bytes) => {
                                    binary_sql_literal(bytes, database_kind)
                                }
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
        } else {
            return;
        }

        if sql_statements.is_empty() {
            return;
        }

        // 逐条在后台执行：此前在 UI 线程 block_on，一次保存几十个单元格修改时
        // 会有几十次同步数据库往返，界面直接卡住。
        let tab_id = match self.tabs.get(self.active_tab) {
            Some(WorkspaceTab::Query(tab)) => tab.id.clone(),
            _ => return,
        };
        let services = self.services.clone();
        let handle = self.runtime.handle().clone();
        let (sender, receiver) = mpsc::channel();
        self.pending_query_batch_save_result.push(receiver);
        self.status_message = tr!("正在保存修改...").into();
        let connection_id = table.connection_id.clone();
        let database = table.database.clone();
        handle.spawn(async move {
            let mut success = 0usize;
            let mut last_error: Option<String> = None;
            for sql in sql_statements {
                match services
                    .execute_sql(QueryExecution {
                        connection_id: connection_id.clone(),
                        database: database.clone(),
                        sql,
                    })
                    .await
                {
                    Ok(result) => {
                        // 0 行受影响说明目标行已被改/删，不能对用户报成功。
                        if result.affected_rows == Some(0) {
                            last_error =
                                Some(tr!("语句未影响任何行，记录可能已被修改或删除").to_string());
                        } else {
                            success += 1;
                        }
                    }
                    Err(error) => last_error = Some(error.to_string()),
                }
            }
            let _ = sender.send(QueryBatchSaveResult {
                tab_id,
                success,
                error: last_error,
                source_sql,
            });
        });
    }

    pub(super) fn start_generate_data(&mut self) {
        let Some(WorkspaceTab::Table(tab)) = self.tabs.get_mut(self.active_tab) else {
            return;
        };
        let total: usize = match tab.generate_data_count.parse() {
            Ok(n) if n > 0 => n,
            _ => return,
        };

        let table = tab.table.clone();
        let database_kind = tab.database_kind;
        let definition = tab.definition.clone();
        let services = self.services.clone();
        let handle = self.runtime.handle().clone();
        let null_columns = tab.generate_data_null_columns.clone();
        let default_columns = tab.generate_data_default_columns.clone();
        let constraints = tab.generate_data_constraints.clone();

        let cancel = Arc::new(AtomicBool::new(false));
        let (sender, receiver) = mpsc::channel();

        tab.generate_data_running = true;
        tab.generate_data_progress = Some(GenerateDataProgress { completed: 0, total });
        self.generate_data_receiver = Some(receiver);
        self.generate_data_cancel = Some(cancel.clone());
        self.generate_data_tab_id = Some(tab.id.clone());

        handle.spawn(async move {
            let batch_size = 100usize;

            if database_kind == DatabaseKind::MongoDb {
                let fields = DesktopApp::sample_mongo_fields(&services, &table).await;
                let mut completed = 0usize;
                while completed < total {
                    if cancel.load(std::sync::atomic::Ordering::Relaxed) {
                        let _ = sender.send(GenerateDataEvent::Done(Ok(completed)));
                        return;
                    }
                    let count = batch_size.min(total - completed);
                    let cmd = DesktopApp::build_mongo_insert_command(&table, &fields, completed, count, &constraints);
                    let execution = QueryExecution {
                        connection_id: table.connection_id.clone(),
                        database: table.database.clone(),
                        sql: cmd,
                    };
                    match services.execute_sql_no_history(execution).await {
                        Ok(_) => {
                            completed += count;
                            let _ = sender.send(GenerateDataEvent::Progress { completed, total });
                        }
                        Err(e) => {
                            let _ = sender.send(GenerateDataEvent::Done(Err(e.to_string())));
                            return;
                        }
                    }
                }
                let _ = sender.send(GenerateDataEvent::Done(Ok(completed)));
            } else {
                let Some(def) = definition else {
                    let _ = sender.send(GenerateDataEvent::Done(Err(tr!("表定义未加载").to_string())));
                    return;
                };
                // 查询自增列当前最大值（未使用默认值的）
                let mut id_offsets: std::collections::HashMap<String, i64> = std::collections::HashMap::new();
                for col in &def.columns {
                    if col.auto_increment && !default_columns.contains(&col.name) {
                        let q = format!("SELECT COALESCE(MAX({}), 0) AS max_val FROM {}",
                            quote_identifier(database_kind, &col.name),
                            DesktopApp::format_table_name(&table, database_kind));
                        let exec = QueryExecution {
                            connection_id: table.connection_id.clone(),
                            database: table.database.clone(),
                            sql: q,
                        };
                        if let Ok(result) = services.execute_sql_no_history(exec).await {
                            if let Some(row) = result.rows.first() {
                                if let Some(cell) = row.get("max_val") {
                                    let val = cell.display_text();
                                    if let Ok(n) = val.parse::<i64>() {
                                        id_offsets.insert(col.name.clone(), n);
                                    }
                                }
                            }
                        }
                    }
                }
                let mut completed = 0usize;
                let mut retry_count = 0usize;
                let max_retries = 5usize;
                while completed < total {
                    if cancel.load(std::sync::atomic::Ordering::Relaxed) {
                        let _ = sender.send(GenerateDataEvent::Done(Ok(completed)));
                        return;
                    }
                    let count = batch_size.min(total - completed);
                    let sql = DesktopApp::build_batch_insert_sql(&table, &def.columns, database_kind, completed, count, &null_columns, &default_columns, &constraints, &id_offsets);
                    let execution = QueryExecution {
                        connection_id: table.connection_id.clone(),
                        database: table.database.clone(),
                        sql,
                    };
                    match services.execute_sql_no_history(execution).await {
                        Ok(_) => {
                            completed += count;
                            retry_count = 0;
                            let _ = sender.send(GenerateDataEvent::Progress { completed, total });
                        }
                        Err(e) => {
                            let err_msg = e.to_string().to_lowercase();
                            // 唯一约束冲突时重试
                            if retry_count < max_retries && (err_msg.contains("duplicate") || err_msg.contains("unique")) {
                                retry_count += 1;
                                // 增加偏移量后重试
                                for val in id_offsets.values_mut() {
                                    *val += 10000;
                                }
                                continue;
                            }
                            let _ = sender.send(GenerateDataEvent::Done(Err(e.to_string())));
                            return;
                        }
                    }
                }
                let _ = sender.send(GenerateDataEvent::Done(Ok(completed)));
            }
        });
    }

    pub(super) fn stop_generate_data(&mut self) {
        if let Some(ref cancel) = self.generate_data_cancel {
            cancel.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        self.generate_data_tab_id = None;
    }

    /// 在后台执行表数据页的写语句（新增/删除行），避免慢 SQL 卡住 UI。
    pub(super) fn spawn_table_mutation(
        &mut self,
        sql: String,
        success_message: impl Into<String>,
        follow_up: TableMutationFollowUp,
    ) {
        if !self.pending_table_mutation.is_empty() {
            self.status_message = tr!("当前已有语句正在执行").into();
            return;
        }
        let Some(WorkspaceTab::Table(tab)) = self.tabs.get(self.active_tab) else {
            return;
        };
        let tab_id = tab.id.clone();
        let connection_id = tab.table.connection_id.clone();
        let database = tab.table.database.clone();
        let success_message = success_message.into();
        let services = self.services.clone();
        let handle = self.runtime.handle().clone();
        let (sender, receiver) = mpsc::channel();
        self.pending_table_mutation.push(receiver);
        self.status_level = StatusLevel::Pending;
        self.status_message = tr!("正在执行…").into();
        handle.spawn(async move {
            let outcome = services
                .execute_sql_no_history(QueryExecution {
                    connection_id,
                    database,
                    sql,
                })
                .await;
            let (affected, error) = match outcome {
                Ok(result) => (result.affected_rows.unwrap_or(0), None),
                Err(error) => (0, Some(error.to_string())),
            };
            let _ = sender.send(TableMutationResult {
                tab_id,
                success_message,
                affected,
                follow_up,
                error,
            });
        });
    }


    pub(super) fn delete_active_table_rows(&mut self, row_indices: &[usize]) {
        let Some((database_kind, table, definition, rows)) =
            self.active_table_row_contexts(row_indices)
        else {
            return;
        };
        if table.is_view {
            self.status_message = tr!("视图暂不支持删除记录").into();
            return;
        }
        let sql = if database_kind == DatabaseKind::MongoDb {
            let match_docs: Option<Vec<String>> = rows
                .iter()
                .map(|row| build_mongo_row_match_doc(definition.as_ref(), row))
                .collect();
            let Some(docs) = match_docs else {
                self.status_message = tr!("无法定位当前记录，不能直接删除").into();
                return;
            };
            if docs.len() == 1 {
                format!("db.{}.deleteOne({{ {} }})", table.table, docs[0])
            } else {
                let or_list = docs
                    .iter()
                    .map(|d| format!("{{ {d} }}"))
                    .collect::<Vec<_>>()
                    .join(", ");
                format!("db.{}.deleteMany({{ $or: [{or_list}] }})", table.table)
            }
        } else {
            // 检查是否单主键，可以优化为 WHERE pk IN (...)
            let pk_columns: Vec<String> = definition.as_ref()
                .map(|def| def.columns.iter().filter(|c| c.primary_key).map(|c| c.name.clone()).collect())
                .unwrap_or_default();
            if pk_columns.len() == 1 {
                let pk_name = &pk_columns[0];
                let pk_values: Vec<String> = rows.iter()
                    .filter_map(|row| row.get(pk_name.as_str()))
                    .map(|v| match v {
                                QueryCellValue::Bytes(bytes) => {
                                    binary_sql_literal(bytes, database_kind)
                                }
                                _ => sql_string_literal(v.as_text().unwrap_or_default(), database_kind),
                            })
                    .collect();
                format!(
                    "DELETE FROM {}\nWHERE {} IN ({})",
                    qualified_table_name(database_kind, &table),
                    quote_identifier(database_kind, pk_name),
                    pk_values.join(", ")
                )
            } else {
                let where_clauses = rows
                    .iter()
                    .map(|row| build_table_row_match_clause(database_kind, definition.as_ref(), row, &table))
                    .collect::<Option<Vec<_>>>();
                let Some(where_clauses) = where_clauses else {
                    self.status_message = tr!("无法定位当前记录，不能直接删除").into();
                    return;
                };
                format!(
                    "DELETE FROM {}\nWHERE {}",
                    qualified_table_name(database_kind, &table),
                    where_clauses
                        .iter()
                        .map(|clause| format!("({clause})"))
                        .collect::<Vec<_>>()
                        .join("\n   OR ")
                )
            }
        };
        let success_message = if row_indices.len() > 1 {
            tr!("删除 {} 条记录成功", row_indices.len())
        } else {
            tr!("删除记录成功").into()
        };
        self.spawn_table_mutation(sql, success_message, TableMutationFollowUp::DeleteRows);
    }

}
