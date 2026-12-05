//! 侧边栏交互：连接树加载/展开、重命名、拖拽排序、连接管理。
//!
//! 从 app/mod.rs 拆出；通过 `use super::*` 访问 DesktopApp 的状态与私有方法。

use super::*;
use super::slow_query::*;
use super::sql_build::*;
use i18n::tr;

impl DesktopApp {
pub(super) fn refresh_connections(&mut self) {
        match self.services.list_connections() {
            Ok(connections) => self.connections = connections,
            Err(error) => self.status_message = tr!("刷新连接失败: {}", error),
        }
    }

pub(super) fn disconnect_connection(&mut self, connection_id: &str) {
        let name = self.connection_name(connection_id);
        self.services.disconnect_connection(connection_id);
        self.collapse_connection_tree(connection_id);
        self.active_connections.remove(connection_id);
        self.loading_connections.remove(connection_id);
        self.cache_loaded_connections.remove(connection_id);
        self.schema_cache.clear();
        // 清理选中状态避免自动重连
        if self.selected_connection.as_deref() == Some(connection_id) {
            self.selected_connection = None;
        }
        if self.selected_tree_item.as_deref() == Some(connection_id) {
            self.selected_tree_item = None;
        }
        // 取消该连接的 pending 树加载，避免后台任务完成后意外恢复
        self.pending_connection_tree.clear();
        // 取消在途的 schema 预加载 / 数据库列表任务，防止关闭连接后继续遍历真实数据库
        self.pending_schema_load.clear();
        self.pending_database_list.clear();
        // 若定位目标属于该连接，清除定位标记，避免侧边栏每帧重新触发连接
        if self
            .sidebar_locate_node
            .as_ref()
            .is_some_and(|target| target.split(':').nth(1) == Some(connection_id))
        {
            self.sidebar_locate_node = None;
        }
        self.status_message = tr!("已关闭 {}", name);
    }

pub(super) fn connection_name(&self, connection_id: &str) -> String {
        self.connections
            .iter()
            .find(|c| c.id == connection_id)
            .map(|c| c.name.clone())
            .unwrap_or_else(|| connection_id.to_string())
    }

pub(super) fn request_load_connection_tree(&mut self, connection_id: String) {
        // 清除"用户主动断开"标记，允许后续 set_connected() 正常生效
        self.services.clear_user_disconnect(&connection_id);
        self.selected_connection = Some(connection_id.clone());
        self.selected_tree_item = Some(connection_id.clone());
        // 仅在连接尚未激活时显示 loading（已激活时 pool 会复用，速度很快）
        if !self.active_connections.contains_key(&connection_id) {
            self.loading_connections.insert(connection_id.clone());
        }
        self.status_message = tr!("正在连接 {}...", self.connection_name(&connection_id));
        let services = self.services.clone();
        let handle = self.runtime.handle().clone();
        let (sender, receiver) = mpsc::channel();
        self.pending_connection_tree.push(receiver);

        // #region debug-point B:load-connection-tree
        let started_at = Instant::now();
        debug_report(
            "pre-fix",
            "B",
            "app.rs:load_connection_tree:start",
            tr!("[DEBUG] 开始加载连接树"),
            format!("connection_id={connection_id}"),
        );
        // #endregion
        handle.spawn(async move {
            let result = services
                .load_connection_tree(&connection_id)
                .await
                .map_err(|error| error.to_string());
            let elapsed_ms = started_at.elapsed().as_millis();
            match &result {
                Ok(nodes) => {
                    // #region debug-point B:load-connection-tree
                    debug_report(
                        "pre-fix",
                        "B",
                        "app.rs:load_connection_tree:ok",
                        tr!("[DEBUG] 加载连接树成功"),
                        format!(
                            "connection_id={connection_id};root_count={};elapsed_ms={elapsed_ms}",
                            nodes.len()
                        ),
                    );
                    // #endregion
                }
                Err(error) => {
                    // #region debug-point B:load-connection-tree
                    debug_report(
                        "pre-fix",
                        "B",
                        "app.rs:load_connection_tree:err",
                        tr!("[DEBUG] 加载连接树失败"),
                        format!(
                            "connection_id={connection_id};elapsed_ms={elapsed_ms};error={error}"
                        ),
                    );
                    // #endregion
                }
            }
            let _ = sender.send(ConnectionTreeLoadResult {
                connection_id: connection_id.clone(),
                result,
            });
            // 预热连接池：建立一个额外连接，避免首次打开表时两个并发查询争抢同一个连接
            let _ = services.prewarm_connection(&connection_id).await;
        });
    }

pub(super) fn request_list_databases(&mut self, connection_id: Option<String>) {
        let Some(connection_id) = connection_id else { return };
        // 允许不同连接并发请求；同一连接的重复请求由调用方 loading_connections 去重。
        let services = self.services.clone();
        let handle = self.runtime.handle().clone();
        let (sender, receiver) = mpsc::channel();
        self.pending_database_list.push(receiver);
        handle.spawn(async move {
            let result = services
                .load_connection_tree(&connection_id)
                .await
                .map_err(|error| error.to_string());
            let (databases, roots) = match result {
                Ok(nodes) => {
                    let dbs: Vec<String> = nodes
                        .iter()
                        .filter(|n| n.node_type == core_domain::ExplorerNodeType::Database)
                        .map(|n| n.name.clone())
                        .collect();
                    (Ok(dbs), Ok(nodes))
                }
                Err(e) => (Err(e.clone()), Err(e)),
            };
            let _ = sender.send(DatabaseListResult { connection_id, databases, roots });
        });
    }

pub(super) fn load_connection_tree(&mut self, connection_id: &str) {
        self.request_load_connection_tree(connection_id.to_string());
    }

pub(super) fn selected_sidebar_connection(&self) -> Option<&ConnectionProfile> {
        let selected_id = self.selected_tree_item.as_deref()?;
        self.connections
            .iter()
            .find(|connection| connection.id == selected_id)
    }

pub(super) fn selected_sidebar_node(&self) -> Option<ExplorerNode> {
        let selected_id = self.selected_tree_item.as_deref()?;
        self.roots_by_connection
            .values()
            .flatten()
            .find(|node| node.id == selected_id)
            .cloned()
            .or_else(|| {
                self.children_by_node
                    .values()
                    .flatten()
                    .find(|node| node.id == selected_id)
                    .cloned()
            })
    }

        /// Build a SQL-qualified name for a tree node (Table/View → "db"."schema"."table" or "db"."table").
pub(super) fn sidebar_node_qualified_name(node: &ExplorerNode) -> String {
    match node.node_type {
        ExplorerNodeType::Table
        | ExplorerNodeType::View
        | ExplorerNodeType::Procedure
        | ExplorerNodeType::Function => {
            match (&node.database, &node.schema) {
                (Some(db), Some(schema)) => format!("{db}.{schema}.{}", node.name),
                (Some(db), None) => format!("{db}.{}", node.name),
                (None, Some(schema)) => format!("{schema}.{}", node.name),
                (None, None) => node.name.clone(),
            }
        }
        _ => node.name.clone(),
    }
}

pub(super) fn sidebar_node_copy_text(node: &ExplorerNode) -> String {
        Self::sidebar_node_qualified_name(node)
    }

pub(super) fn copy_sidebar_text(&mut self, ctx: &egui::Context, text: &str) {
        ctx.copy_text(text.to_string());
        self.status_message = tr!("已复制 {}", text);
    }

pub(super) fn copy_selected_sidebar_item(&mut self, ctx: &egui::Context) -> bool {
        if let Some(connection) = self.selected_sidebar_connection() {
            let text = connection.name.clone();
            self.copy_sidebar_text(ctx, &text);
            return true;
        }
        if let Some(node) = self.selected_sidebar_node() {
            let text = Self::sidebar_node_copy_text(&node);
            self.copy_sidebar_text(ctx, &text);
            return true;
        }
        false
    }

pub(super) fn start_tree_rename(&mut self, node: &ExplorerNode) {
        let kind = self.database_kind_for_connection(&node.connection_id);
        self.tree_rename = Some(TreeRenameState {
            node_id: node.id.clone(),
            connection_id: node.connection_id.clone(),
            database: node.database.clone().unwrap_or_default(),
            schema: node.schema.clone(),
            old_name: node.name.clone(),
            edit_value: node.name.clone(),
            is_view: matches!(node.node_type, ExplorerNodeType::View),
            kind,
            pending: None,
        });
    }

pub(super) fn commit_tree_rename(&mut self) {
        let Some(ref rename) = self.tree_rename else { return };
        let new_name = rename.edit_value.trim().to_string();
        if new_name.is_empty() || new_name == rename.old_name {
            self.tree_rename = None;
            return;
        }
        let action = DdlAction::RenameTable {
            connection_id: rename.connection_id.clone(),
            database: rename.database.clone(),
            schema: rename.schema.clone(),
            old_name: rename.old_name.clone(),
            is_view: rename.is_view,
            kind: rename.kind,
        };
        let services = self.services.clone();
        let handle = self.runtime.handle().clone();
        let (sender, receiver) = mpsc::channel();
        let conn_id = rename.connection_id.clone();
        let db = rename.database.clone();
        let schema = rename.schema.clone();
        let old = rename.old_name.clone();
        handle.spawn(async move {
            let result = services.rename_table(&conn_id, &db, schema.as_deref(), &old, &new_name).await;
            let _ = sender.send(result.map_err(|e| e.to_string()));
        });
        self.tree_rename.as_mut().unwrap().pending = Some((rename.connection_id.clone(), action, receiver));
    }

pub(super) fn collapse_connection_tree(&mut self, connection_id: &str) {
        // 移除连接自身的展开状态，使箭头图标恢复为 ▶
        self.expanded_nodes.remove(connection_id);

        let mut stack = self
            .roots_by_connection
            .get(connection_id)
            .cloned()
            .unwrap_or_default();

        while let Some(node) = stack.pop() {
            self.expanded_nodes.remove(&node.id);
            self.loading_nodes.remove(&node.id);
            if let Some(children) = self.children_by_node.remove(&node.id) {
                stack.extend(children);
            }
        }

        // 删除树结构但保留活跃标记，让双击可重新加载
        self.roots_by_connection.remove(connection_id);
        self.selected_tree_item = Some(connection_id.to_string());
        let name = self.connection_name(connection_id);
        self.status_message = tr!("已折叠连接 {}", name);
    }

    /// 通过节点 ID 查找已展开的父节点并重新加载其 children
    pub(super) fn reload_node_children(&mut self, connection_id: &str, node_id: &str) {
        if let Some(node) = self.find_expanded_node(connection_id, node_id) {
            self.children_by_node.remove(&node.id);
            self.load_children(connection_id, &node);
        }
    }

    /// 在已展开的树中递归查找指定 ID 的节点
    pub(super) fn find_expanded_node(&self, connection_id: &str, node_id: &str) -> Option<ExplorerNode> {
        let roots = self.roots_by_connection.get(connection_id)?;
        let mut stack: Vec<&ExplorerNode> = roots.iter().collect();
        while let Some(node) = stack.pop() {
            if node.id == node_id {
                return Some(node.clone());
            }
            if let Some(children) = self.children_by_node.get(&node.id) {
                stack.extend(children.iter());
            }
        }
        None
    }

pub(super) fn load_children(&mut self, connection_id: &str, node: &ExplorerNode) {
        // #region debug-point C:load-children
        debug_report(
            "pre-fix",
            "C",
            "app.rs:load_children:start",
            tr!("[DEBUG] 开始加载节点子级"),
            format!(
                "connection_id={connection_id};node_id={};node_name={}",
                node.id, node.name
            ),
        );
        // #endregion
        self.loading_nodes.insert(node.id.clone());
        let services = self.services.clone();
        let handle = self.runtime.handle().clone();
        let node_id = node.id.clone();
        let node_clone = node.clone();
        let conn_id = connection_id.to_string();
        let (sender, receiver) = mpsc::channel();
        self.pending_node_children.push(receiver);
        let started_at = Instant::now();
        handle.spawn(async move {
            let result = services
                .load_node_children(&conn_id, &node_clone)
                .await
                .map_err(|error| error.to_string());
            let elapsed_ms = started_at.elapsed().as_millis();
            match &result {
                Ok(children) => {
                    debug_report(
                        "pre-fix",
                        "C",
                        "app.rs:load_children:ok",
                        tr!("[DEBUG] 加载节点子级成功"),
                        format!(
                            "connection_id={conn_id};node_id={node_id};child_count={};elapsed_ms={elapsed_ms}",
                            children.len()
                        ),
                    );
                }
                Err(error) => {
                    debug_report(
                        "pre-fix",
                        "C",
                        "app.rs:load_children:err",
                        tr!("[DEBUG] 加载节点子级失败"),
                        format!(
                            "connection_id={conn_id};node_id={node_id};elapsed_ms={elapsed_ms};error={error}"
                        ),
                    );
                }
            }
            // 异步追加到缓存
            if let Ok(ref children) = result {
                let entries: Vec<CachedEntry> = children
                    .iter()
                    .filter(|n| matches!(n.node_type, ExplorerNodeType::Table | ExplorerNodeType::View))
                    .map(|n| CachedEntry {
                        database: n.database.clone(),
                        schema: n.schema.clone(),
                        table: n.name.clone(),
                        is_view: matches!(n.node_type, ExplorerNodeType::View),
                        columns: vec![],
                    })
                    .collect();
                if !entries.is_empty() {
                    services.merge_metadata_cache(&conn_id, &entries);
                }
            }
            let _ = sender.send(NodeChildrenResult { node_id, result });
        });
    }

pub(super) fn format_table_name(table: &TableRef, db_kind: DatabaseKind) -> String {
        match db_kind {
            DatabaseKind::MySql => {
                if let Some(ref db) = table.database {
                    format!("{}.{}", quote_identifier(db_kind, db), quote_identifier(db_kind, &table.table))
                } else {
                    quote_identifier(db_kind, &table.table)
                }
            }
            DatabaseKind::Postgres => {
                if let Some(ref schema) = table.schema {
                    format!("{}.{}", quote_identifier(db_kind, schema), quote_identifier(db_kind, &table.table))
                } else {
                    quote_identifier(db_kind, &table.table)
                }
            }
            DatabaseKind::MongoDb => table.table.clone(),
            DatabaseKind::Sqlite => quote_identifier(db_kind, &table.table),
        }
    }

    /// 提交拖拽排序
    pub(super) fn commit_sidebar_drag_reorder(&mut self, target_index: usize) {
        let Some(source_id) = self.sidebar_drag_source.take() else {
            return;
        };
        let source_index = self
            .connections
            .iter()
            .position(|c| c.id == source_id);
        let Some(source_index) = source_index else {
            return;
        };
        if source_index == target_index {
            return;
        }
        // 从旧位置移除，插入到新位置
        let connection = self.connections.remove(source_index);
        let insert_at = if target_index > source_index {
            target_index - 1
        } else {
            target_index
        };
        self.connections.insert(insert_at, connection);

        // 重新分配 sort_order
        let orders: Vec<(String, i64)> = self
            .connections
            .iter()
            .enumerate()
            .map(|(i, c)| (c.id.clone(), i as i64))
            .collect();
        if let Err(error) = self.services.update_sort_orders(&orders) {
            self.status_message = tr!("排序更新失败: {}", error);
        }
    }

    /// 递归检查树中是否有节点名包含关键词
    pub(super) fn tree_contains_keyword(&self, connection_id: &str, keyword: &str) -> bool {
        if let Some(roots) = self.roots_by_connection.get(connection_id) {
            for root in roots {
                if self.node_or_children_match(root, keyword) {
                    return true;
                }
            }
        }
        false
    }

pub(super) fn node_or_children_match(&self, node: &ExplorerNode, keyword: &str) -> bool {
        if node.name.to_ascii_lowercase().contains(keyword) {
            return true;
        }
        if let Some(children) = self.children_by_node.get(&node.id) {
            for child in children {
                if self.node_or_children_match(child, keyword) {
                    return true;
                }
            }
        }
        false
    }

    /// 递归将匹配关键词的节点的所有祖先加入 expanded（返回 true 表示子树中有匹配）
    pub(super) fn collect_matching_ancestors(
        node: &ExplorerNode,
        keyword: &str,
        children_by_node: &HashMap<String, Vec<ExplorerNode>>,
        expanded: &mut HashSet<String>,
    ) -> bool {
        let self_matches = node.name.to_ascii_lowercase().contains(keyword);
        let mut child_matches = false;
        if let Some(children) = children_by_node.get(&node.id) {
            for child in children {
                if Self::collect_matching_ancestors(child, keyword, children_by_node, expanded) {
                    child_matches = true;
                }
            }
        }
        if self_matches || child_matches {
            expanded.insert(node.id.clone());
            true
        } else {
            false
        }
    }

pub(super) fn database_kind_for_connection(&self, connection_id: &str) -> DatabaseKind {
        self.connections
            .iter()
            .find(|connection| connection.id == connection_id)
            .map(|connection| connection.kind)
            .unwrap_or(DatabaseKind::MySql)
    }
}
