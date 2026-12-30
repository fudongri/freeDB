use anyhow::{anyhow, Result};
use base64::Engine;
use chrono::Utc;
use connection_store::ConnectionStore;
use core_domain::{
    AppError, ConnectionProfile, ConnectionProfileInput, DatabaseKind, ExplorerNode,
    ExplorerNodeType, QueryExecution, QueryResult, SavedQueryEntry, SslMode, TableChangeSet,
    TableDefinition, TableRef, UiStateValue,
};
use export_service::ExportService;
use history_store::HistoryStore;
use i18n::tr;
use metadata_cache::{CachedEntry, MetadataCache};
use quick_xml::events::{BytesDecl, BytesEnd, BytesStart, BytesText, Event};
use quick_xml::Writer;
use secure_store::SecureStore;
use serde::Deserialize;
use session_manager::{SessionManager, SessionStatus};
use parking_lot::Mutex;
use std::collections::HashMap;
use std::io::{BufWriter, Cursor, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tracing::warn;
use uuid::Uuid;

/// 连接 URI 的密文前缀。带此前缀说明是 SecureStore 加密后的值；
/// 没有前缀的是旧版本明文（读取时自动迁移为密文）。
const URI_CIPHER_PREFIX: &str = "freedb-enc:v1:";
const SSH_PASSWORD_KEY: &str = "ssh-password:";
const SSH_PASSPHRASE_KEY: &str = "ssh-passphrase:";
const PROXY_PASSWORD_KEY: &str = "proxy-password:";
const TLS_KEY_PASSWORD_KEY: &str = "tls-key-password:";

/// 表单中输入的附加凭据，不随连接配置落库明文。
struct InputSecrets {
    ssh_password: Option<String>,
    ssh_passphrase: Option<String>,
    proxy_password: Option<String>,
    ssl_client_key_password: Option<String>,
}

impl InputSecrets {
    fn from_input(input: &ConnectionProfileInput) -> Self {
        Self {
            ssh_password: input.ssh_password.clone(),
            ssh_passphrase: input.ssh_passphrase.clone(),
            proxy_password: input.proxy_password.clone(),
            ssl_client_key_password: input.ssl_client_key_password.clone(),
        }
    }
}

#[derive(Clone)]
pub struct AppServices {
    connection_store: ConnectionStore,
    history_store: HistoryStore,
    secure_store: SecureStore,
    metadata_cache: MetadataCache,
    export_service: ExportService,
    session_manager: SessionManager,
    /// 「不保存密码」的连接：口令只留在内存，进程退出即失效。
    session_passwords: Arc<Mutex<HashMap<String, String>>>,
}

impl AppServices {
    pub fn new() -> Result<Self> {
        let connection_store = ConnectionStore::new()?;
        let shared_conn = connection_store.shared_conn();
        Ok(Self {
            metadata_cache: MetadataCache::new(shared_conn)?,
            connection_store,
            history_store: HistoryStore::new()?,
            secure_store: SecureStore::new()?,
            export_service: ExportService,
            session_manager: SessionManager::default(),
            session_passwords: Arc::new(Mutex::new(HashMap::new())),
        })
    }

    pub fn list_connections(&self) -> Result<Vec<ConnectionProfile>> {
        let mut profiles = self.connection_store.list_connections()?;
        for profile in &mut profiles {
            let legacy_plaintext = self.open_connection_uri(profile);
            profile.password_saved = self
                .secure_store
                .load_password(&profile.id)?
                .is_some();
            self.attach_connection_secrets(profile)?;
            if legacy_plaintext {
                // 旧库里的 URI 是明文（可能内嵌口令），首次读取时顺手迁移成密文。
                let mut sealed = profile.clone();
                match self.seal_connection_uri(&mut sealed) {
                    Ok(()) => {
                        if let Err(error) = self.connection_store.update_connection(&sealed) {
                            warn!(connection_id = %profile.id, error = %error, "连接 URI 迁移失败");
                        }
                    }
                    Err(error) => {
                        warn!(connection_id = %profile.id, error = %error, "连接 URI 加密失败，保持明文");
                    }
                }
            }
        }
        Ok(profiles)
    }

    /// 把连接 URI 加密后落库；无 URI 或已是密文时原样返回。
    fn seal_connection_uri(&self, profile: &mut ConnectionProfile) -> Result<()> {
        let Some(uri) = profile.connection_uri.clone().filter(|uri| !uri.is_empty()) else {
            return Ok(());
        };
        if uri.starts_with(URI_CIPHER_PREFIX) {
            return Ok(());
        }
        profile.connection_uri = Some(format!(
            "{URI_CIPHER_PREFIX}{}",
            self.secure_store.encrypt_text(&uri)?
        ));
        Ok(())
    }

    /// 就地解密连接 URI。返回 true 表示读到的是旧版明文，调用方应回写加密。
    fn open_connection_uri(&self, profile: &mut ConnectionProfile) -> bool {
        let Some(uri) = profile.connection_uri.clone() else {
            return false;
        };
        if uri.is_empty() {
            return false;
        }
        let Some(encoded) = uri.strip_prefix(URI_CIPHER_PREFIX) else {
            return true;
        };
        match self.secure_store.decrypt_text(encoded) {
            Ok(plaintext) => {
                profile.connection_uri = Some(plaintext);
                false
            }
            Err(error) => {
                // 主密钥丢失/密文损坏：按"未配置 URI"处理，避免把密文当连接串使用。
                warn!(connection_id = %profile.id, error = %error, "连接 URI 解密失败，按未配置处理");
                profile.connection_uri = None;
                false
            }
        }
    }

    pub fn save_connection(&self, input: ConnectionProfileInput) -> Result<ConnectionProfile> {
        validate_connection_input(&input)?;
        self.ensure_unique_connection_name(&input.name, None)?;
        let password = input.password.clone();
        let saved_secrets = InputSecrets::from_input(&input);
        let profile = ConnectionProfile::from_input(Uuid::new_v4().to_string(), input);
        if profile.password_saved {
            if let Some(password) = password {
                self.secure_store.save_password(&profile.id, &password)?;
            }
            self.session_passwords.lock().remove(&profile.id);
        } else {
            self.secure_store.delete_password(&profile.id)?;
            // 「不保存密码」时仍允许本次运行内使用：口令只放内存，不落盘。
            if let Some(password) = password {
                self.session_passwords
                    .lock()
                    .insert(profile.id.clone(), password);
            }
        }
        self.persist_connection_secrets(&profile.id, &saved_secrets)?;
        let mut stored = profile.clone();
        self.seal_connection_uri(&mut stored)?;
        self.connection_store.save_connection(&stored)?;
        Ok(profile)
    }

    pub fn update_connection(
        &self,
        connection_id: &str,
        input: ConnectionProfileInput,
    ) -> Result<ConnectionProfile> {
        validate_connection_input(&input)?;
        self.ensure_unique_connection_name(&input.name, Some(connection_id))?;
        let saved_secrets = InputSecrets::from_input(&input);
        let mut profile = self
            .connection_store
            .get_connection(connection_id)?
            .ok_or_else(|| anyhow!("connection not found"))?;
        profile.name = input.name;
        profile.kind = input.kind;
        profile.group_name = input.group_name;
        profile.host = input.host;
        profile.port = input.port;
        profile.username = input.username;
        profile.default_database = input.default_database;
        profile.password_saved = input.save_password;
        profile.ssl_mode = input.ssl_mode;
        profile.direct_connection = input.direct_connection;
        profile.replica_set = input.replica_set;
        profile.connection_uri = input.connection_uri;
        profile.file_path = input.file_path;
        profile.ssh_tunnel = input.ssh_tunnel;
        profile.proxy = input.proxy;
        profile.ssl_ca_cert = input.ssl_ca_cert;
        profile.ssl_client_cert = input.ssl_client_cert;
        profile.ssl_client_key = input.ssl_client_key;
        profile.mongo_auth_source = input.mongo_auth_source;
        profile.mongo_read_preference = input.mongo_read_preference;
        profile.ssh_password = input.ssh_password;
        profile.ssh_passphrase = input.ssh_passphrase;
        profile.proxy_password = input.proxy_password;
        profile.ssl_client_key_password = input.ssl_client_key_password;
        profile.updated_at = Utc::now();

        if profile.password_saved {
            if let Some(password) = input.password {
                self.secure_store.save_password(&connection_id, &password)?;
            }
            self.session_passwords.lock().remove(connection_id);
        } else {
            self.secure_store.delete_password(connection_id)?;
            if let Some(password) = input.password {
                self.session_passwords
                    .lock()
                    .insert(connection_id.to_string(), password);
            }
        }
        self.persist_connection_secrets(connection_id, &saved_secrets)?;
        let mut stored = profile.clone();
        self.seal_connection_uri(&mut stored)?;
        self.connection_store.update_connection(&stored)?;
        // 网络/TLS/密码变更后旧连接池不能继续复用，断开让下次连接使用新配置
        self.session_manager.disconnect_connection(connection_id);
        Ok(profile)
    }

    pub fn delete_connection(&self, connection_id: &str) -> Result<()> {
        self.connection_store.delete_connection(connection_id)?;
        self.secure_store.delete_password(connection_id)?;
        for prefix in [SSH_PASSWORD_KEY, SSH_PASSPHRASE_KEY, PROXY_PASSWORD_KEY, TLS_KEY_PASSWORD_KEY] {
            let _ = self.secure_store.delete_password(&format!("{prefix}{connection_id}"));
        }
        self.session_passwords.lock().remove(connection_id);
        self.session_manager.disconnect_connection(connection_id);
        Ok(())
    }

    fn ensure_unique_connection_name(&self, name: &str, exclude_id: Option<&str>) -> Result<()> {
        let existing = self.connection_store.list_connections()?;
        let duplicate = existing.iter().any(|c| {
            c.name == name && exclude_id.map_or(true, |id| c.id != id)
        });
        if duplicate {
            return Err(anyhow!("{}", tr!("连接名称 \"{}\" 已存在", name)));
        }
        Ok(())
    }

    pub async fn test_connection(&self, input: ConnectionProfileInput) -> Result<()> {
        validate_connection_input(&input)?;
        // SQLite 无需密码，与 require_saved_password 的 SQLite 分支保持一致
        let password = if input.kind == DatabaseKind::Sqlite {
            String::new()
        } else {
            input
                .password
                .clone()
                .ok_or_else(|| anyhow!("{}", tr!("测试连接需要密码")))?
        };
        let mut profile = ConnectionProfile::from_input("test-connection".into(), input);
        profile.password_saved = false;
        self.session_manager
            .test_connection(&profile, &password)
            .await
            .map_err(into_anyhow)
    }

    pub async fn load_connection_tree(&self, connection_id: &str) -> Result<Vec<ExplorerNode>> {
        let profile = self.require_connection(connection_id)?;
        let password = self.require_saved_password(&profile)?;
        let nodes = self
            .session_manager
            .load_connection_tree(&profile, &password)
            .await
            .map_err(into_anyhow)?;
        if let Err(error) = self.connection_store.set_last_used_at(connection_id, Utc::now()) {
            warn!(
                connection_id = connection_id,
                error = %error,
                "failed to persist connection last_used_at"
            );
        }
        Ok(nodes)
    }

    pub async fn list_databases(&self, connection_id: &str) -> Result<Vec<String>> {
        let nodes = self.load_connection_tree(connection_id).await?;
        let databases: Vec<String> = nodes
            .into_iter()
            .filter(|n| n.node_type == core_domain::ExplorerNodeType::Database)
            .map(|n| n.name)
            .collect();
        Ok(databases)
    }

    /// Recursively load all Table/View nodes for a connection (does not rely on GUI cache).
    pub async fn load_all_schema_tables(
        &self,
        connection_id: &str,
    ) -> Result<Vec<ExplorerNode>> {
        let roots = self.load_connection_tree(connection_id).await?;
        // profile/密码只取一次，整棵树遍历复用，避免每个节点重复查 freedb.sqlite3
        let profile = self.require_connection(connection_id)?;
        let password = self.require_saved_password(&profile)?;
        let mut result = Vec::new();
        // BFS: Database → Schema (PG) → Table/View
        let mut queue: Vec<ExplorerNode> = roots;
        while let Some(node) = queue.pop() {
            // 连接已断开则提前终止，避免关闭连接后仍继续遍历真实数据库
            if self.connection_status(connection_id).state == core_domain::ConnectionState::Disconnected {
                break;
            }
            match node.node_type {
                core_domain::ExplorerNodeType::Table | core_domain::ExplorerNodeType::View => {
                    result.push(node);
                }
                // 只展开可展开节点（Database/Schema）。MySQL 的 Procedure/Function 节点
                // 无子节点，若对它们调用 list_children 会返回整库内容造成 BFS 死循环。
                _ if node.expandable => {
                    let children = self
                        .load_node_children_with(&profile, &password, &node)
                        .await
                        .unwrap_or_default();
                    queue.extend(children);
                }
                _ => {}
            }
        }
        Ok(result)
    }

    /// 带预取的 profile/密码加载子节点，供批量遍历复用
    async fn load_node_children_with(
        &self,
        profile: &ConnectionProfile,
        password: &str,
        node: &ExplorerNode,
    ) -> Result<Vec<ExplorerNode>> {
        self.session_manager
            .load_node_children(profile, password, node)
            .await
            .map_err(into_anyhow)
    }

    pub async fn load_node_children(
        &self,
        connection_id: &str,
        node: &ExplorerNode,
    ) -> Result<Vec<ExplorerNode>> {
        let profile = self.require_connection(connection_id)?;
        let password = self.require_saved_password(&profile)?;
        self.session_manager
            .load_node_children(&profile, &password, node)
            .await
            .map_err(into_anyhow)
    }

    pub fn load_cached_metadata(&self, connection_id: &str) -> Vec<CachedEntry> {
        self.metadata_cache
            .load_for_connection(connection_id)
            .unwrap_or_default()
    }

    pub fn save_metadata_cache(&self, connection_id: &str, entries: &[CachedEntry]) {
        if let Err(error) = self.metadata_cache.save_for_connection(connection_id, entries) {
            warn!(error = %error, "failed to save metadata cache");
        }
    }

    /// 只保存表清单（表名/视图标记），保留已有列缓存。
    pub fn save_metadata_table_list(&self, connection_id: &str, entries: &[CachedEntry]) {
        if let Err(error) = self.metadata_cache.save_table_list(connection_id, entries) {
            warn!(error = %error, "failed to save metadata table list");
        }
    }

    /// DDL 之后清空某连接的持久化元数据缓存（表列表/列定义）。
    pub fn clear_metadata_cache(&self, connection_id: &str) {
        if let Err(error) = self.metadata_cache.clear_connection(connection_id) {
            warn!(connection_id, error = %error, "清空元数据缓存失败");
        }
    }

    pub fn merge_metadata_cache(&self, connection_id: &str, entries: &[CachedEntry]) {
        if let Err(error) = self.metadata_cache.merge_for_connection(connection_id, entries) {
            warn!(error = %error, "failed to merge metadata cache");
        }
    }

    pub async fn search_objects(
        &self,
        connection_id: &str,
        keyword: &str,
    ) -> Result<Vec<ExplorerNode>> {
        let roots = self.load_connection_tree(connection_id).await?;
        let mut matches = Vec::new();
        for root in roots {
            if root.name.to_ascii_lowercase().contains(&keyword.to_ascii_lowercase()) {
                matches.push(root.clone());
            }
            let children = self.load_node_children(connection_id, &root).await.unwrap_or_default();
            for child in children {
                if child.name.to_ascii_lowercase().contains(&keyword.to_ascii_lowercase()) {
                    matches.push(child.clone());
                }
                if child.expandable {
                    let grandchildren = self
                        .load_node_children(connection_id, &child)
                        .await
                        .unwrap_or_default();
                    for grandchild in grandchildren {
                        if grandchild
                            .name
                            .to_ascii_lowercase()
                            .contains(&keyword.to_ascii_lowercase())
                        {
                            matches.push(grandchild);
                        }
                    }
                }
            }
        }
        Ok(matches)
    }

    pub async fn load_table_definition(&self, table: &TableRef) -> Result<TableDefinition> {
        let profile = self.require_connection(&table.connection_id)?;
        let password = self.require_saved_password(&profile)?;
        self.session_manager
            .load_table_definition(&profile, &password, table)
            .await
            .map_err(into_anyhow)
    }

    /// 批量加载多张表的定义，供补全预取使用。
    ///
    /// 连接 profile 与密码只解析一次：逐表调用 `load_table_definition` 会让每张表
    /// 都去读一次连接配置和密码存储（共享 SQLite 连接），批量预取时会把 UI 线程
    /// 抢锁拖慢。
    pub async fn load_table_definitions(
        &self,
        connection_id: &str,
        tables: &[TableRef],
    ) -> Vec<(TableRef, Result<TableDefinition, String>)> {
        let prepared = self
            .require_connection(connection_id)
            .and_then(|profile| {
                self.require_saved_password(&profile)
                    .map(|password| (profile, password))
            });
        let (profile, password) = match prepared {
            Ok(pair) => pair,
            Err(error) => {
                let message = error.to_string();
                return tables
                    .iter()
                    .cloned()
                    .map(|table| (table, Err(message.clone())))
                    .collect();
            }
        };
        let mut results = Vec::with_capacity(tables.len());
        for table in tables {
            let definition = self
                .session_manager
                .load_table_definition(&profile, &password, table)
                .await
                .map_err(|error| error.to_string());
            results.push((table.clone(), definition));
        }
        results
    }

    pub async fn load_routine_definition(&self, routine: &core_domain::RoutineRef) -> Result<core_domain::RoutineDefinition> {
        let profile = self.require_connection(&routine.connection_id)?;
        let password = self.require_saved_password(&profile)?;
        self.session_manager
            .load_routine_definition(&profile, &password, routine)
            .await
            .map_err(into_anyhow)
    }

    pub async fn open_table_preview(&self, table: &TableRef, limit: u32) -> Result<QueryResult> {
        let profile = self.require_connection(&table.connection_id)?;
        let password = self.require_saved_password(&profile)?;
        self.session_manager
            .preview_table(&profile, &password, table, limit)
            .await
            .map_err(into_anyhow)
    }

    pub async fn execute_sql(&self, execution: QueryExecution) -> Result<QueryResult> {
        self.execute_sql_inner(execution, true, None).await
    }

    /// 在指定标签页会话中执行 SQL：事务、`SET` 变量、临时表只影响该标签页。
    pub async fn execute_sql_in_session(
        &self,
        execution: QueryExecution,
        session: &str,
    ) -> Result<QueryResult> {
        self.execute_sql_inner(execution, true, Some(session)).await
    }

    /// 执行 SQL 但不记录查询历史（表数据预览/编辑、DDL、生成数据等非查询编辑器场景）
    pub async fn execute_sql_no_history(&self, execution: QueryExecution) -> Result<QueryResult> {
        self.execute_sql_inner(execution, false, None).await
    }

    async fn execute_sql_inner(
        &self,
        execution: QueryExecution,
        record_history: bool,
        session: Option<&str>,
    ) -> Result<QueryResult> {
        let profile = self.require_connection(&execution.connection_id)?;
        let password = self.require_saved_password(&profile)?;
        let result = self
            .session_manager
            .execute_sql(&profile, &password, execution.clone(), session)
            .await;
        if record_history {
            let (elapsed_ms, success) = match &result {
                Ok(r) => (r.elapsed_ms, true),
                Err(_) => (0, false),
            };
            if let Err(error) = self.history_store.append(&execution.connection_id, &execution.sql, elapsed_ms, success) {
                warn!(
                    connection_id = execution.connection_id.as_str(),
                    error = %error,
                    "failed to persist query history"
                );
            }
        }
        result.map_err(into_anyhow)
    }

    /// 批量执行 SQL 语句，所有语句在同一个连接上按顺序执行
    pub async fn execute_sql_batch(
        &self,
        connection_id: &str,
        database: Option<&str>,
        statements: Vec<String>,
    ) -> Vec<Result<QueryResult>> {
        self.execute_sql_batch_inner(connection_id, database, statements, true).await
    }

    /// 批量执行 SQL 但不记录查询历史（DDL 等非查询编辑器场景）
    pub async fn execute_sql_batch_no_history(
        &self,
        connection_id: &str,
        database: Option<&str>,
        statements: Vec<String>,
    ) -> Vec<Result<QueryResult>> {
        self.execute_sql_batch_inner(connection_id, database, statements, false).await
    }

    async fn execute_sql_batch_inner(
        &self,
        connection_id: &str,
        database: Option<&str>,
        statements: Vec<String>,
        record_history: bool,
    ) -> Vec<Result<QueryResult>> {
        let profile = match self.require_connection(connection_id) {
            Ok(p) => p,
            Err(e) => return statements.into_iter().map(|_| Err(anyhow::anyhow!("{}", e))).collect(),
        };
        let password = match self.require_saved_password(&profile) {
            Ok(p) => p,
            Err(e) => return statements.into_iter().map(|_| Err(anyhow::anyhow!("{}", e))).collect(),
        };
        let results = self
            .session_manager
            .execute_sql_batch(&profile, &password, connection_id, database, statements.clone(), None)
            .await;
        // 记录历史
        if record_history {
            for (stmt, result) in statements.iter().zip(results.iter()) {
                let (elapsed_ms, success) = match result {
                    Ok(r) => (r.elapsed_ms, true),
                    Err(_) => (0, false),
                };
                if let Err(error) = self.history_store.append(connection_id, stmt, elapsed_ms, success) {
                    warn!(
                        connection_id = connection_id,
                        error = %error,
                        "failed to persist query history"
                    );
                }
            }
        }
        results.into_iter().map(|r| r.map_err(into_anyhow)).collect()
    }

    /// 逐条执行 SQL，每条完成即通过回调返回结果（用于实时推送消息）
    /// `cancel` 置位后中断在途语句；返回值 true 表示全部执行完毕，false 表示被取消/提前停止
    pub async fn execute_sql_batch_streaming(
        &self,
        connection_id: &str,
        database: Option<&str>,
        statements: Vec<String>,
        session: Option<&str>,
        cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
        mut on_result: impl FnMut(String, Result<QueryResult>) -> bool,
    ) -> bool {
        let profile = match self.require_connection(connection_id) {
            Ok(p) => p,
            Err(e) => {
                let msg = e.to_string();
                for stmt in statements { if !on_result(stmt, Err(anyhow::anyhow!("{}", msg))) { break; } }
                return false;
            }
        };
        let password = match self.require_saved_password(&profile) {
            Ok(p) => p,
            Err(e) => {
                let msg = e.to_string();
                for stmt in statements { if !on_result(stmt, Err(anyhow::anyhow!("{}", msg))) { break; } }
                return false;
            }
        };
        let history_store = self.history_store.clone();
        let conn_id = connection_id.to_string();
        self.session_manager
            .execute_sql_batch_streaming(&profile, &password, connection_id, database, statements, session, cancel, move |stmt, result| {
                let (elapsed_ms, success) = match &result {
                    Ok(r) => (r.elapsed_ms, true),
                    Err(_) => (0, false),
                };
                if let Err(error) = history_store.append(&conn_id, &stmt, elapsed_ms, success) {
                    warn!(connection_id = %conn_id, error = %error, "failed to persist query history");
                }
                on_result(stmt, result.map_err(into_anyhow))
            })
            .await
    }

    pub async fn apply_table_changes(&self, changes: TableChangeSet) -> Result<QueryResult> {
        let profile = self.require_connection(&changes.table.connection_id)?;
        let password = self.require_saved_password(&profile)?;
        self.session_manager
            .apply_table_changes(&profile, &password, changes)
            .await
            .map_err(into_anyhow)
    }

    pub async fn show_processlist(&self, connection_id: &str) -> Result<Vec<core_domain::ProcessInfo>> {
        let profile = self.require_connection(connection_id)?;
        let password = self.require_saved_password(&profile)?;
        self.session_manager
            .show_processlist(&profile, &password)
            .await
            .map_err(into_anyhow)
    }

    pub fn list_all_query_history(&self, limit: usize) -> Result<Vec<history_store::HistoryEntry>> {
        Ok(self.history_store.list_all(limit)?)
    }

    pub fn clear_all_query_history(&self) -> Result<usize> {
        Ok(self.history_store.clear_all()?)
    }

    pub fn save_query(
        &self,
        connection_id: &str,
        database: Option<&str>,
        title: &str,
        sql_text: &str,
    ) -> Result<SavedQueryEntry> {
        let title = title.trim();
        // 只把 trim 结果用于校验和生成标题：编辑器里的空行属于用户内容，原样落库。
        let sql_text = saved_query_text(sql_text)?;
        let title = if title.is_empty() {
            build_saved_query_title(sql_text.trim())
        } else {
            title.to_string()
        };
        let connection_name = self
            .connection_store
            .get_connection(connection_id)?
            .map(|c| c.name);
        let record = self.history_store.save_query(
            connection_id, database, &title, sql_text, connection_name.as_deref(),
        )?;
        Ok(SavedQueryEntry {
            id: record.id,
            connection_id: record.connection_id,
            database: record.database,
            title: record.title,
            sql_text: record.sql_text,
            saved_at: record.saved_at,
            sort_order: record.sort_order,
            connection_name: record.connection_name,
        })
    }

    pub fn list_saved_queries(&self, connection_id: &str) -> Result<Vec<SavedQueryEntry>> {
        Ok(self
            .history_store
            .list_saved_queries(connection_id, 100)?
            .into_iter()
            .map(|record| SavedQueryEntry {
                id: record.id,
                connection_id: record.connection_id,
                database: record.database,
                title: record.title,
                sql_text: record.sql_text,
                saved_at: record.saved_at,
                sort_order: record.sort_order,
                connection_name: record.connection_name,
            })
            .collect())
    }

    pub fn list_all_saved_queries(&self) -> Result<Vec<SavedQueryEntry>> {
        Ok(self
            .history_store
            .list_all_saved_queries(200)?
            .into_iter()
            .map(|record| SavedQueryEntry {
                id: record.id,
                connection_id: record.connection_id,
                database: record.database,
                title: record.title,
                sql_text: record.sql_text,
                saved_at: record.saved_at,
                sort_order: record.sort_order,
                connection_name: record.connection_name,
            })
            .collect())
    }

    pub fn rename_saved_query(&self, id: &str, title: &str) -> Result<()> {
        let title = title.trim();
        if title.is_empty() {
            return Err(anyhow!("{}", tr!("查询名称不能为空")));
        }
        self.history_store.rename_saved_query(id, title)
    }

    pub fn update_saved_query(&self, id: &str, sql_text: &str, connection_id: &str, database: Option<&str>) -> Result<()> {
        // 与保存一致：仅用 trim 判空，落库保留原文（含首尾空行）。
        if sql_text.trim().is_empty() {
            return Err(anyhow!("{}", tr!("语句内容不能为空")));
        }
        let connection_name = self
            .connection_store
            .get_connection(connection_id)?
            .map(|c| c.name);
        self.history_store.update_saved_query(id, sql_text, connection_id, database, connection_name.as_deref())
    }

    pub fn delete_saved_query(&self, id: &str) -> Result<()> {
        self.history_store.delete_saved_query(id)
    }

    pub fn update_saved_query_sort_orders(&self, updates: &[(String, i32)]) -> Result<()> {
        self.history_store.update_saved_query_sort_orders(updates)
    }

    pub fn list_tree_order(&self) -> Result<Vec<(String, i32)>> {
        self.history_store.list_tree_order()
    }

    pub fn update_tree_orders(&self, updates: &[(String, i32)]) -> Result<()> {
        self.history_store.update_tree_orders(updates)
    }

    pub fn export_query_result_csv(
        &self,
        result: &QueryResult,
        path: impl AsRef<Path>,
    ) -> Result<()> {
        self.export_service.export_query_result_csv(result, path)
    }

    pub fn export_query_result_xlsx(
        &self,
        result: &QueryResult,
        path: impl AsRef<Path>,
    ) -> Result<()> {
        self.export_service.export_query_result_xlsx(result, path)
    }

    pub fn export_query_result_sql(
        &self,
        result: &QueryResult,
        table_name: &str,
        db_kind: DatabaseKind,
        path: impl AsRef<Path>,
    ) -> Result<()> {
        self.export_service
            .export_query_result_sql(result, table_name, db_kind, path)
    }

    pub fn export_query_result_mongo(
        &self,
        result: &QueryResult,
        collection: &str,
        path: impl AsRef<Path>,
    ) -> Result<()> {
        self.export_service.export_query_result_mongo(result, collection, path)
    }

    /// 单表转储：边格式化边写文件，先写临时文件再原子替换目标。
    ///
    /// `cancel` 置位后会在安全检查点尽快返回 `转储已取消`；临时文件由 `AtomicFile`
    /// 的 Drop 清理，不会留下半截文件。
    pub async fn dump_table_sql_to_file(
        &self,
        table: &TableRef,
        include_data: bool,
        db_kind: DatabaseKind,
        path: &Path,
        cancel: &std::sync::atomic::AtomicBool,
        on_progress: &mut (dyn FnMut(DumpProgress) + Send),
    ) -> Result<()> {
        ensure_dump_not_cancelled(cancel)?;
        let profile = self.require_connection(&table.connection_id)?;
        let password = self.require_saved_password(&profile)?;
        on_progress(DumpProgress {
            table_index: 1,
            table_total: 1,
            table_name: table.table.clone(),
            bytes_written: 0,
            table_done: false,
        });

        let table_def = self
            .session_manager
            .load_table_definition(&profile, &password, table)
            .await
            .map_err(into_anyhow)?;

        let data = if include_data {
            Some(
                self.session_manager
                    .dump_table_all_data(&profile, &password, table)
                    .await
                    .map_err(into_anyhow)?,
            )
        } else {
            None
        };

        ensure_dump_not_cancelled(cancel)?;
        let sql = export_service::sql_dump::dump_table_sql(
            &table.table,
            table.schema.as_deref(),
            &table_def,
            data.as_ref(),
            db_kind,
            include_data,
        );
        write_file_atomically(path, &sql)?;
        on_progress(DumpProgress {
            table_index: 1,
            table_total: 1,
            table_name: table.table.clone(),
            bytes_written: sql.len() as u64,
            table_done: true,
        });
        Ok(())
    }

    /// 整库转储：逐表格式化并写入文件，写完一张表就释放它的数据，
    /// 峰值内存从"所有表之和"降到"最大的那张表"。
    pub async fn dump_database_sql_to_file(
        &self,
        connection_id: &str,
        database: &str,
        schema: Option<&str>,
        include_data: bool,
        db_kind: DatabaseKind,
        path: &Path,
        cancel: &std::sync::atomic::AtomicBool,
        on_progress: &mut (dyn FnMut(DumpProgress) + Send),
    ) -> Result<()> {
        ensure_dump_not_cancelled(cancel)?;
        let profile = self.require_connection(connection_id)?;
        let password = self.require_saved_password(&profile)?;

        // Build a parent node to list children (tables/views)
        let parent = ExplorerNode {
            id: String::new(),
            connection_id: connection_id.to_string(),
            name: database.to_string(),
            node_type: ExplorerNodeType::Database,
            parent_id: None,
            database: Some(database.to_string()),
            schema: schema.map(|s| s.to_string()),
            expandable: true,
            loaded: false,
        };

        let children = self
            .session_manager
            .load_node_children(&profile, &password, &parent)
            .await
            .map_err(into_anyhow)?;

        // MySQL/MongoDB 的数据库子节点就是表；PostgreSQL 多一层 Schema，
        // 需要展开后再导出，否则整库导出会得到 0 张表且不报错。
        let mut table_nodes = Vec::new();
        for child in children {
            match child.node_type {
                ExplorerNodeType::Table => table_nodes.push(child),
                ExplorerNodeType::Schema => {
                    let schema_children = self
                        .session_manager
                        .load_node_children(&profile, &password, &child)
                        .await
                        .map_err(into_anyhow)?;
                    table_nodes.extend(
                        schema_children
                            .into_iter()
                            .filter(|node| matches!(node.node_type, ExplorerNodeType::Table)),
                    );
                }
                _ => {}
            }
        }

        let mut out = AtomicFile::create(path)?;
        out.write(&export_service::sql_dump::dump_database_header(
            table_nodes.len(),
            db_kind,
        ))?;
        let total = table_nodes.len();
        on_progress(DumpProgress {
            table_index: 0,
            table_total: total,
            table_name: String::new(),
            bytes_written: out.written(),
            table_done: false,
        });

        for (index, child) in table_nodes.iter().enumerate() {
            ensure_dump_not_cancelled(cancel)?;
            let table_ref = TableRef {
                connection_id: connection_id.to_string(),
                database: Some(database.to_string()),
                schema: child
                    .schema
                    .clone()
                    .or_else(|| schema.map(|s| s.to_string())),
                table: child.name.clone(),
                is_view: false,
            };
            on_progress(DumpProgress {
                table_index: index + 1,
                table_total: total,
                table_name: child.name.clone(),
                bytes_written: out.written(),
                table_done: false,
            });
            let table_def = self
                .session_manager
                .load_table_definition(&profile, &password, &table_ref)
                .await
                .map_err(into_anyhow)?;

            // 数据只在这一张表的生命周期内存活，写完即释放。
            let data = if include_data {
                Some(
                    self.session_manager
                        .dump_table_all_data(&profile, &password, &table_ref)
                        .await
                        .map_err(into_anyhow)?,
                )
            } else {
                None
            };

            ensure_dump_not_cancelled(cancel)?;
            out.write(&export_service::sql_dump::dump_table_sql(
                &table_ref.table,
                table_ref.schema.as_deref(),
                &table_def,
                data.as_ref(),
                db_kind,
                include_data,
            ))?;
            out.write("\n")?;
            on_progress(DumpProgress {
                table_index: index + 1,
                table_total: total,
                table_name: child.name.clone(),
                bytes_written: out.written(),
                table_done: false,
            });
        }

        out.write(&export_service::sql_dump::dump_database_footer(db_kind))?;
        out.finish()
    }

    /// 释放标签页会话（关闭标签页 / 切换连接时调用）。
    pub fn evict_session(&self, session: &str) {
        self.session_manager.evict_session(session);
    }

    pub fn disconnect_connection(&self, connection_id: &str) {
        self.session_manager.disconnect_connection(connection_id);
    }

    /// 在 tokio runtime 启动后调用
    pub fn start_keepalive(&self) {
        self.session_manager.start_keepalive();
    }

    /// 预热连接池：后台建立一个额外连接，供并发操作复用。
    pub async fn prewarm_connection(&self, connection_id: &str) -> Result<()> {
        let profile = self.require_connection(connection_id)?;
        let password = self.require_saved_password(&profile)?;
        let db = profile.default_database.clone();
        self.session_manager.prewarm_connection(&profile, &password, db.as_deref()).await;
        Ok(())
    }

    pub fn connection_status(&self, connection_id: &str) -> SessionStatus {
        self.session_manager.connection_status(connection_id)
    }

    pub fn clear_user_disconnect(&self, connection_id: &str) {
        self.session_manager.clear_user_disconnect(connection_id);
    }

    // ── DDL 操作 ──

    pub async fn create_database(&self, connection_id: &str, name: &str, charset: Option<&str>, collation: Option<&str>) -> Result<()> {
        let profile = self.require_connection(connection_id)?;
        let password = self.require_saved_password(&profile)?;
        self.session_manager.create_database(&profile, &password, name, charset, collation).await.map_err(into_anyhow)
    }

    pub async fn rename_database(&self, connection_id: &str, old_name: &str, new_name: &str) -> Result<()> {
        let profile = self.require_connection(connection_id)?;
        let password = self.require_saved_password(&profile)?;
        self.session_manager.rename_database(&profile, &password, old_name, new_name).await.map_err(into_anyhow)
    }

    pub async fn drop_database(&self, connection_id: &str, name: &str) -> Result<()> {
        let profile = self.require_connection(connection_id)?;
        let password = self.require_saved_password(&profile)?;
        self.session_manager.drop_database(&profile, &password, name).await.map_err(into_anyhow)
    }

    pub async fn create_schema(&self, connection_id: &str, database: &str, name: &str) -> Result<()> {
        let profile = self.require_connection(connection_id)?;
        let password = self.require_saved_password(&profile)?;
        self.session_manager.create_schema(&profile, &password, database, name).await.map_err(into_anyhow)
    }

    pub async fn rename_schema(&self, connection_id: &str, database: &str, old_name: &str, new_name: &str) -> Result<()> {
        let profile = self.require_connection(connection_id)?;
        let password = self.require_saved_password(&profile)?;
        self.session_manager.rename_schema(&profile, &password, database, old_name, new_name).await.map_err(into_anyhow)
    }

    pub async fn drop_schema(&self, connection_id: &str, database: &str, name: &str) -> Result<()> {
        let profile = self.require_connection(connection_id)?;
        let password = self.require_saved_password(&profile)?;
        self.session_manager.drop_schema(&profile, &password, database, name).await.map_err(into_anyhow)
    }

    pub async fn rename_table(&self, connection_id: &str, database: &str, schema: Option<&str>, old_name: &str, new_name: &str) -> Result<()> {
        let profile = self.require_connection(connection_id)?;
        let password = self.require_saved_password(&profile)?;
        self.session_manager.rename_table(&profile, &password, database, schema, old_name, new_name).await.map_err(into_anyhow)
    }

    pub async fn load_tables_summary(&self, connection_id: &str, database: &str, schema: Option<&str>) -> Result<Vec<driver_api::TableSummary>> {
        let profile = self.require_connection(connection_id)?;
        let password = self.require_saved_password(&profile)?;
        self.session_manager
            .load_tables_summary(&profile, &password, database, schema)
            .await
            .map_err(into_anyhow)
    }

    pub async fn load_routines_summary(&self, connection_id: &str, database: &str, schema: Option<&str>) -> Result<Vec<driver_api::TableSummary>> {
        let profile = self.require_connection(connection_id)?;
        let password = self.require_saved_password(&profile)?;
        self.session_manager
            .load_routines_summary(&profile, &password, database, schema)
            .await
            .map_err(into_anyhow)
    }

    pub async fn load_schemas_summary(&self, connection_id: &str, database: &str) -> Result<Vec<driver_api::SchemaSummary>> {
        let profile = self.require_connection(connection_id)?;
        let password = self.require_saved_password(&profile)?;
        self.session_manager
            .load_schemas_summary(&profile, &password, database)
            .await
            .map_err(into_anyhow)
    }

    pub async fn load_collection_stats(&self, connection_id: &str, database: &str, collection: &str) -> Result<Option<(Option<i64>, Option<i64>, Option<i64>, Option<i64>)>> {
        let profile = self.require_connection(connection_id)?;
        let password = self.require_saved_password(&profile)?;
        self.session_manager
            .load_collection_stats(&profile, &password, database, collection)
            .await
            .map_err(into_anyhow)
    }

    pub fn save_ui_state(&self, key: &str, value: &str) -> Result<()> {
        if let Err(error) = self.connection_store.save_ui_state(UiStateValue {
            key: key.to_string(),
            value: value.to_string(),
        }) {
            warn!(key = key, error = %error, "failed to persist ui state");
        }
        Ok(())
    }

    pub fn load_ui_state(&self, key: &str) -> Result<Option<String>> {
        self.connection_store.load_ui_state(key)
    }

    pub fn update_sort_orders(&self, orders: &[(String, i64)]) -> Result<()> {
        self.connection_store.update_sort_orders(orders)
    }

    pub fn load_password(&self, connection_id: &str) -> Result<Option<String>> {
        self.secure_store.load_password(connection_id)
    }

    pub fn save_password(&self, id: &str, password: &str) -> Result<()> {
        self.secure_store.save_password(id, password)?;
        Ok(())
    }

    pub fn delete_password(&self, id: &str) -> Result<()> {
        self.secure_store.delete_password(id)?;
        Ok(())
    }

    fn attach_connection_secrets(&self, profile: &mut ConnectionProfile) -> Result<()> {
        let connection_id = profile.id.clone();
        let load = |prefix: &str| -> Result<Option<String>> {
            self.secure_store
                .load_password(&format!("{prefix}{connection_id}"))
                .map_err(|error| anyhow!(error))
        };
        profile.ssh_password = load(SSH_PASSWORD_KEY)?;
        profile.ssh_passphrase = load(SSH_PASSPHRASE_KEY)?;
        profile.proxy_password = load(PROXY_PASSWORD_KEY)?;
        profile.ssl_client_key_password = load(TLS_KEY_PASSWORD_KEY)?;
        Ok(())
    }

    fn persist_connection_secrets(&self, connection_id: &str, secrets: &InputSecrets) -> Result<()> {
        let items = [
            (SSH_PASSWORD_KEY, secrets.ssh_password.as_deref()),
            (SSH_PASSPHRASE_KEY, secrets.ssh_passphrase.as_deref()),
            (PROXY_PASSWORD_KEY, secrets.proxy_password.as_deref()),
            (TLS_KEY_PASSWORD_KEY, secrets.ssl_client_key_password.as_deref()),
        ];
        for (prefix, value) in items {
            let key = format!("{prefix}{connection_id}");
            match value.filter(|text| !text.is_empty()) {
                Some(text) => self.secure_store.save_password(&key, text)?,
                None => {
                    let _ = self.secure_store.delete_password(&key);
                }
            }
        }
        Ok(())
    }

    fn require_connection(&self, connection_id: &str) -> Result<ConnectionProfile> {
        let mut profile = self
            .connection_store
            .get_connection(connection_id)?
            .ok_or_else(|| anyhow!("connection not found"))?;
        self.open_connection_uri(&mut profile);
        self.attach_connection_secrets(&mut profile)?;
        Ok(profile)
    }

    fn require_saved_password(&self, profile: &ConnectionProfile) -> Result<String> {
        // SQLite 无需密码，直接返回空密码，避免误报"未保存密码"
        if profile.kind == DatabaseKind::Sqlite {
            return Ok(String::new());
        }
        if let Some(password) = self.secure_store.load_password(&profile.id)? {
            return Ok(password);
        }
        if let Some(password) = self.session_passwords.lock().get(&profile.id) {
            return Ok(password.clone());
        }
        Err(anyhow!(
            "{}",
            tr!("该连接没有可用的密码：请在连接设置中保存密码，或重新输入密码")
        ))
    }

    pub fn export_config(&self, path: &Path, passphrase: &str) -> Result<()> {
        if passphrase.trim().is_empty() {
            return Err(anyhow!("{}", tr!("导出密码不能为空")));
        }
        let connections = self.list_connections()?;
        let all_queries = self.history_store.list_all_saved_queries(10_000)?;

        let mut w = Writer::new(Cursor::new(Vec::new()));
        w.write_event(Event::Decl(BytesDecl::new("1.0", Some("UTF-8"), None)))?;
        write_start(&mut w, "FreeDBConfig")?;

        // Connections（直接作为 FreeDBConfig 的子元素，不使用包装元素）
        for conn in &connections {
            // 口令统一放进加密的 secretsEncrypted 字段，不在 XML 中留下明文。
            let mut secrets = serde_json::Map::new();
            if let Some(password) = self.secure_store.load_password(&conn.id)? {
                if !password.is_empty() {
                    secrets.insert("dbPassword".into(), serde_json::Value::String(password));
                }
            }
            if let Some(password) = conn.ssh_password.clone().filter(|value| !value.is_empty()) {
                secrets.insert("sshPassword".into(), serde_json::Value::String(password));
            }
            if let Some(passphrase) = conn.ssh_passphrase.clone().filter(|value| !value.is_empty()) {
                secrets.insert("sshPassphrase".into(), serde_json::Value::String(passphrase));
            }
            if let Some(password) = conn.proxy_password.clone().filter(|value| !value.is_empty()) {
                secrets.insert("proxyPassword".into(), serde_json::Value::String(password));
            }
            if let Some(password) = conn.ssl_client_key_password.clone().filter(|value| !value.is_empty()) {
                secrets.insert("sslClientKeyPassword".into(), serde_json::Value::String(password));
            }
            if let Some(raw_uri) = conn.connection_uri.as_deref() {
                if redact_connection_uri(raw_uri) != raw_uri {
                    secrets.insert("connectionUri".into(), serde_json::Value::String(raw_uri.to_string()));
                }
            }

            let mut tag = BytesStart::new("Connection");
            tag.push_attribute(("originalId", conn.id.as_str()));
            w.write_event(Event::Start(tag))?;
            write_elem(&mut w, "name", &conn.name)?;
            write_elem(&mut w, "kind", conn.kind.as_str())?;
            if let Some(ref g) = conn.group_name {
                write_elem(&mut w, "groupName", g)?;
            }
            write_elem(&mut w, "host", &conn.host)?;
            write_elem(&mut w, "port", &conn.port.to_string())?;
            write_elem(&mut w, "username", &conn.username)?;
            if !secrets.is_empty() {
                let json = serde_json::Value::Object(secrets).to_string();
                let encrypted = secure_store::encrypt_text_with_passphrase(&json, passphrase)?;
                write_elem(&mut w, "secretsEncrypted", &encrypted)?;
            }
            if let Some(ref db) = conn.default_database {
                write_elem(&mut w, "defaultDatabase", db)?;
            }
            write_elem(&mut w, "sslMode", conn.ssl_mode.as_str())?;
            write_elem(&mut w, "directConnection", if conn.direct_connection { "true" } else { "false" })?;
            if let Some(ref rs) = conn.replica_set {
                write_elem(&mut w, "replicaSet", rs)?;
            }
            if let Some(ref uri) = conn.connection_uri {
                // URI 对外打码；完整的含口令 URI 已放入 secretsEncrypted。
                write_elem(&mut w, "connectionUri", &redact_connection_uri(uri))?;
            }
            if let Some(ref fp) = conn.file_path {
                write_elem(&mut w, "filePath", fp)?;
            }
            // SSH/代理/TLS 配置不含口令，随连接一起导出
            if let Some(ref ssh) = conn.ssh_tunnel {
                let json = serde_json::to_string(ssh).unwrap_or_default();
                write_elem(&mut w, "sshTunnel", &json)?;
            }
            if let Some(ref proxy) = conn.proxy {
                let json = serde_json::to_string(proxy).unwrap_or_default();
                write_elem(&mut w, "proxy", &json)?;
            }
            if let Some(ref ca) = conn.ssl_ca_cert {
                write_elem(&mut w, "sslCaCert", ca)?;
            }
            if let Some(ref cert) = conn.ssl_client_cert {
                write_elem(&mut w, "sslClientCert", cert)?;
            }
            if let Some(ref key) = conn.ssl_client_key {
                write_elem(&mut w, "sslClientKey", key)?;
            }
            if let Some(ref source) = conn.mongo_auth_source {
                write_elem(&mut w, "mongoAuthSource", source)?;
            }
            if let Some(ref pref) = conn.mongo_read_preference {
                write_elem(&mut w, "mongoReadPreference", pref)?;
            }
            write_end(&mut w, "Connection")?;
        }

        // SavedQueries（直接作为 FreeDBConfig 的子元素）
        for q in &all_queries {
            write_start(&mut w, "Query")?;
            write_elem(&mut w, "connectionId", &q.connection_id)?;
            if let Some(ref db) = q.database {
                write_elem(&mut w, "database", db)?;
            }
            write_elem(&mut w, "title", &q.title)?;
            write_elem(&mut w, "sqlText", &q.sql_text)?;
            write_end(&mut w, "Query")?;
        }

        write_end(&mut w, "FreeDBConfig")?;

        let xml = String::from_utf8(w.into_inner().into_inner())
            .map_err(|e| anyhow!("xml encoding error: {e}"))?;
        write_file_atomically(path, &xml)?;
        // 导出文件含明文口令，限制为仅当前用户可读写。
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
        }
        Ok(())
    }

    pub fn import_config(&self, path: &Path, passphrase: &str) -> Result<ImportResult> {
        let content = std::fs::read_to_string(path)?;
        let bundle: ConfigBundle = quick_xml::de::from_str(&content)?;

        if bundle.connections.is_empty() && bundle.saved_queries.is_empty() {
            return Err(anyhow!("{}", tr!("配置文件中没有数据")));
        }

        let mut id_map: std::collections::HashMap<String, String> = std::collections::HashMap::new();
        // 原始连接 ID → 连接名（供导入时补全 connection_name 快照）
        let mut name_map: std::collections::HashMap<String, String> = std::collections::HashMap::new();

        let mut skipped_queries = 0usize;
        for conn in &bundle.connections {
            let new_id = Uuid::new_v4().to_string();
            let kind_value = conn.kind.as_deref().unwrap_or("mysql");
            let kind = DatabaseKind::from_db_value(kind_value).map_err(|_| {
                anyhow!(
                    "{}",
                    tr!("配置文件中存在不支持的数据库类型: {}", kind_value)
                )
            })?;
            let ssl_mode = conn
                .ssl_mode
                .as_deref()
                .and_then(|value| SslMode::from_db_value(value).ok())
                .unwrap_or(SslMode::Prefer);
            let port: u16 = match conn.port.as_deref() {
                Some(value) if !value.trim().is_empty() => value.trim().parse().map_err(|_| {
                    anyhow!("{}", tr!("配置文件中的端口不是合法数字: {}", value))
                })?,
                _ => default_port(kind),
            };
            // 新版导出密码在 secretsEncrypted 中用导出密码加密；passwordPlain 与旧版
            // base64 密文 password 仅用于兼容旧文件。
            let secrets = if let Some(encrypted) = conn
                .secrets_encrypted
                .as_deref()
                .filter(|value| !value.trim().is_empty())
            {
                let json = secure_store::decrypt_text_with_passphrase(encrypted, passphrase)?;
                Some(serde_json::from_str::<ImportSecrets>(&json).map_err(|_| {
                    anyhow!("{}", tr!("导出文件中的密码数据格式错误"))
                })?)
            } else {
                None
            };
            let plain_password = secrets
                .as_ref()
                .and_then(|value| value.db_password.clone())
                .or_else(|| conn.password_plain.clone())
                .filter(|value| !value.is_empty());
            let imported_password = if let Some(password) = plain_password.as_deref() {
                self.secure_store.save_password(&new_id, password)?;
                true
            } else {
                conn.password
                    .as_deref()
                    .and_then(|encoded| {
                        let bytes = base64::engine::general_purpose::STANDARD.decode(encoded).ok()?;
                        self.secure_store
                            .import_encrypted_password(&new_id, &bytes)
                            .then_some(())
                    })
                    .is_some()
            };
            let connection_uri_value = secrets
                .as_ref()
                .and_then(|value| value.connection_uri.clone())
                .or_else(|| conn.connection_uri.clone());
            let profile = ConnectionProfile {
                id: new_id.clone(),
                name: conn.name.clone().unwrap_or_default(),
                kind,
                group_name: conn.group_name.clone(),
                host: conn.host.clone().unwrap_or_else(|| "127.0.0.1".into()),
                port,
                username: conn.username.clone().unwrap_or_default(),
                default_database: conn.default_database.clone(),
                password_saved: imported_password,
                ssl_mode,
                sort_order: 0,
                last_used_at: None,
                created_at: Utc::now(),
                updated_at: Utc::now(),
                direct_connection: conn
                    .direct_connection
                    .as_deref()
                    .map(|s| s == "true")
                    .unwrap_or(false),
                replica_set: conn.replica_set.clone(),
                connection_uri: connection_uri_value
                    .as_deref()
                    .map(strip_masked_uri_password),
                file_path: conn.file_path.clone(),
                ssh_tunnel: conn
                    .ssh_tunnel
                    .as_deref()
                    .and_then(|text| serde_json::from_str(text).ok()),
                proxy: conn
                    .proxy
                    .as_deref()
                    .and_then(|text| serde_json::from_str(text).ok()),
                ssl_ca_cert: conn.ssl_ca_cert.clone(),
                ssl_client_cert: conn.ssl_client_cert.clone(),
                ssl_client_key: conn.ssl_client_key.clone(),
                mongo_auth_source: conn.mongo_auth_source.clone(),
                mongo_read_preference: conn.mongo_read_preference.clone(),
                ssh_password: None,
                ssh_passphrase: None,
                proxy_password: None,
                ssl_client_key_password: None,
            };
            let mut stored = profile;
            self.seal_connection_uri(&mut stored)?;
            self.connection_store.save_connection(&stored)?;
            self.persist_connection_secrets(&new_id, &InputSecrets {
                ssh_password: secrets
                    .as_ref()
                    .and_then(|value| value.ssh_password.clone())
                    .or_else(|| conn.ssh_password.clone()),
                ssh_passphrase: secrets
                    .as_ref()
                    .and_then(|value| value.ssh_passphrase.clone())
                    .or_else(|| conn.ssh_passphrase.clone()),
                proxy_password: secrets
                    .as_ref()
                    .and_then(|value| value.proxy_password.clone())
                    .or_else(|| conn.proxy_password.clone()),
                ssl_client_key_password: secrets
                    .as_ref()
                    .and_then(|value| value.ssl_client_key_password.clone())
                    .or_else(|| conn.ssl_client_key_password.clone()),
            })?;
            // 记录旧 ID → 新 ID 映射（savedQueries 引用旧 connectionId）
            // 由于导出时 connectionId 是原始 ID，需要通过匹配来映射
            // 这里用顺序索引：第 i 个连接对应原始 ID
            id_map.insert(conn.original_id.clone().unwrap_or_default(), new_id);
            // 记录原始连接名，供保存查询的 connection_name 快照使用
            if let Some(name) = conn.name.clone() {
                name_map.insert(conn.original_id.clone().unwrap_or_default(), name);
            }
        }

        // 为保存的查询重新映射 connection_id
        for q in &bundle.saved_queries {
            let original_id = q.connection_id.as_deref().unwrap_or("");
            let Some(conn_id) = id_map.get(original_id).cloned() else {
                // 找不到归属连接的查询不再"随便挂到第一个连接"上，跳过并计数。
                skipped_queries += 1;
                continue;
            };
            self.history_store.save_query(
                &conn_id,
                q.database.as_deref(),
                q.title.as_deref().unwrap_or(""),
                q.sql_text.as_deref().unwrap_or(""),
                name_map.get(original_id).map(String::as_str),
            )?;
        }

        Ok(ImportResult {
            connections_added: bundle.connections.len(),
            queries_added: bundle.saved_queries.len().saturating_sub(skipped_queries),
            skipped_queries,
        })
    }
}

fn validate_connection_input(input: &ConnectionProfileInput) -> Result<()> {
    if input.name.trim().is_empty() {
        return Err(anyhow!("{}", tr!("连接名称不能为空")));
    }
    match input.kind {
        DatabaseKind::Sqlite => {
            if input.file_path.as_deref().map(str::trim).unwrap_or("").is_empty() {
                return Err(anyhow!("{}", tr!("SQLite 文件路径不能为空")));
            }
        }
        _ => {
            if input.host.trim().is_empty() {
                return Err(anyhow!("{}", tr!("主机地址不能为空")));
            }
            if input.username.trim().is_empty() {
                return Err(anyhow!("{}", tr!("用户名不能为空")));
            }
            if let Some(ssh) = input.ssh_tunnel.as_ref().filter(|ssh| ssh.enabled) {
                if ssh.host.trim().is_empty() {
                    return Err(anyhow!("{}", tr!("SSH 主机不能为空")));
                }
                if ssh.username.trim().is_empty() {
                    return Err(anyhow!("{}", tr!("SSH 用户名不能为空")));
                }
                if ssh.auth_method == core_domain::SshAuthMethod::PrivateKey
                    && ssh.private_key_path.trim().is_empty()
                {
                    return Err(anyhow!("{}", tr!("SSH 私钥文件不能为空")));
                }
            }
            if let Some(proxy) = input.proxy.as_ref().filter(|proxy| proxy.enabled) {
                if proxy.host.trim().is_empty() {
                    return Err(anyhow!("{}", tr!("代理主机不能为空")));
                }
                if proxy.port == 0 {
                    return Err(anyhow!("{}", tr!("代理端口必须大于 0")));
                }
            }
        }
    }
    Ok(())
}

/// 原子写文本文件：先写 `<path>.tmp` 并落盘，再 rename 覆盖目标。
/// 磁盘写满/进程中断时不会破坏已有文件。
fn write_file_atomically(path: &Path, text: &str) -> Result<()> {
    let mut file = AtomicFile::create(path)?;
    file.write(text)?;
    file.finish()
}

/// 带临时文件与自动清理的写入器。
/// 转储进度：`table_index` 从 1 开始；`table_total` 为 0 表示还在收集表清单。
#[derive(Debug, Clone)]
pub struct DumpProgress {
    pub table_index: usize,
    pub table_total: usize,
    pub table_name: String,
    pub bytes_written: u64,
    /// 当前表是否已写完（用于把进度条从「正在处理第 i 张」推进到「已处理 i 张」）。
    pub table_done: bool,
}

/// 转储的取消检查点；放在耗时操作之间，取消后尽快返回。
fn ensure_dump_not_cancelled(cancel: &std::sync::atomic::AtomicBool) -> Result<()> {
    if cancel.load(std::sync::atomic::Ordering::Relaxed) {
        return Err(anyhow!(tr!("转储已取消")));
    }
    Ok(())
}

struct AtomicFile {
    tmp: PathBuf,
    target: PathBuf,
    file: Option<BufWriter<std::fs::File>>,
    finished: bool,
    written: u64,
}

impl AtomicFile {
    fn create(target: &Path) -> Result<Self> {
        let mut tmp = target.as_os_str().to_owned();
        tmp.push(".tmp");
        let tmp = PathBuf::from(tmp);
        let file = std::fs::File::create(&tmp)
            .map_err(|error| anyhow!(tr!("无法创建临时文件 {}: {}", tmp.display(), error)))?;
        Ok(Self {
            tmp,
            target: target.to_path_buf(),
            file: Some(BufWriter::new(file)),
            finished: false,
            written: 0,
        })
    }

    fn write(&mut self, text: &str) -> Result<()> {
        let file = self
            .file
            .as_mut()
            .ok_or_else(|| anyhow!("临时文件已关闭"))?;
        file.write_all(text.as_bytes())?;
        self.written += text.len() as u64;
        Ok(())
    }

    fn written(&self) -> u64 {
        self.written
    }

    fn finish(mut self) -> Result<()> {
        if let Some(mut file) = self.file.take() {
            file.flush()?;
            file.get_ref().sync_all()?;
            // 必须先关闭句柄：Windows 上无法重命名仍被打开的文件。
            drop(file);
        }
        if std::fs::rename(&self.tmp, &self.target).is_err() {
            // Windows 的 rename 不能覆盖已存在的目标文件，先删除再重试。
            let _ = std::fs::remove_file(&self.target);
            std::fs::rename(&self.tmp, &self.target)?;
        }
        self.finished = true;
        Ok(())
    }
}

impl Drop for AtomicFile {
    fn drop(&mut self) {
        self.file.take();
        if !self.finished {
            let _ = std::fs::remove_file(&self.tmp);
        }
    }
}

/// 保存查询的文本校验：只拒绝纯空白，返回原文（保留首尾空行）。
fn saved_query_text(sql_text: &str) -> Result<&str> {
    if sql_text.trim().is_empty() {
        return Err(anyhow!("{}", tr!("没有可保存的语句")));
    }
    Ok(sql_text)
}

/// 导出配置时隐藏 URI 中的口令：`scheme://user:pass@host` → `scheme://user:***@host`。
/// 导入时把导出打码的 `user:***@host` 还原成 `user@host`（口令留空，需用户重填），
/// 否则 `***` 会被当成真实口令存进连接配置。
fn strip_masked_uri_password(uri: &str) -> String {
    uri.replace(":***@", "@")
}

fn redact_connection_uri(uri: &str) -> String {
    let Some(scheme_end) = uri.find("://") else {
        return uri.to_string();
    };
    let rest_start = scheme_end + 3;
    let rest = &uri[rest_start..];
    let authority_end = rest.find('/').unwrap_or(rest.len());
    let authority = &rest[..authority_end];
    let Some(at) = authority.rfind('@') else {
        return uri.to_string();
    };
    let userinfo = &authority[..at];
    let Some(colon) = userinfo.find(':') else {
        return uri.to_string();
    };
    format!(
        "{}{}:***{}",
        &uri[..rest_start],
        &userinfo[..colon],
        &rest[at..]
    )
}

/// 未填端口时按数据库类型给默认值。
fn default_port(kind: DatabaseKind) -> u16 {
    match kind {
        DatabaseKind::MySql => 3306,
        DatabaseKind::Postgres => 5432,
        DatabaseKind::MongoDb => 27017,
        DatabaseKind::Sqlite => 0,
    }
}

fn into_anyhow(error: AppError) -> anyhow::Error {
    anyhow!(error.to_string())
}

fn build_saved_query_title(sql_text: &str) -> String {
    let first_line = sql_text
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("");
    let compact = first_line.split_whitespace().collect::<Vec<_>>().join(" ");
    let char_count = compact.chars().count();
    if char_count > 36 {
        format!("{}...", compact.chars().take(36).collect::<String>())
    } else if compact.is_empty() {
        tr!("未命名查询").to_string()
    } else {
        compact
    }
}

// ── 配置导入导出辅助类型 ──

pub struct ImportResult {
    pub connections_added: usize,
    pub queries_added: usize,
    /// 因缺少归属连接而被跳过的查询数
    pub skipped_queries: usize,
}

#[derive(Deserialize)]
struct ConfigBundle {
    #[serde(rename = "Connection", default)]
    connections: Vec<ImportConnection>,
    #[serde(rename = "Query", default)]
    saved_queries: Vec<ImportQuery>,
}

#[derive(Deserialize)]
#[derive(Debug)]
struct ImportConnection {
    #[serde(rename = "@originalId")]
    original_id: Option<String>,
    #[serde(rename = "name")]
    name: Option<String>,
    #[serde(rename = "kind")]
    kind: Option<String>,
    #[serde(rename = "groupName")]
    group_name: Option<String>,
    #[serde(rename = "host")]
    host: Option<String>,
    #[serde(rename = "port")]
    port: Option<String>,
    #[serde(rename = "username")]
    username: Option<String>,
    #[serde(rename = "password")]
    password: Option<String>,
    #[serde(rename = "passwordPlain")]
    password_plain: Option<String>,
    #[serde(rename = "secretsEncrypted")]
    secrets_encrypted: Option<String>,
    #[serde(rename = "sshPassword")]
    ssh_password: Option<String>,
    #[serde(rename = "sshPassphrase")]
    ssh_passphrase: Option<String>,
    #[serde(rename = "proxyPassword")]
    proxy_password: Option<String>,
    #[serde(rename = "sslClientKeyPassword")]
    ssl_client_key_password: Option<String>,
    #[serde(rename = "defaultDatabase")]
    default_database: Option<String>,
    #[serde(rename = "sslMode")]
    ssl_mode: Option<String>,
    #[serde(rename = "directConnection")]
    direct_connection: Option<String>,
    #[serde(rename = "replicaSet")]
    replica_set: Option<String>,
    #[serde(rename = "connectionUri")]
    connection_uri: Option<String>,
    #[serde(rename = "filePath")]
    file_path: Option<String>,
    #[serde(rename = "sshTunnel")]
    ssh_tunnel: Option<String>,
    #[serde(rename = "proxy")]
    proxy: Option<String>,
    #[serde(rename = "sslCaCert")]
    ssl_ca_cert: Option<String>,
    #[serde(rename = "sslClientCert")]
    ssl_client_cert: Option<String>,
    #[serde(rename = "sslClientKey")]
    ssl_client_key: Option<String>,
    #[serde(rename = "mongoAuthSource")]
    mongo_auth_source: Option<String>,
    #[serde(rename = "mongoReadPreference")]
    mongo_read_preference: Option<String>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ImportSecrets {
    db_password: Option<String>,
    ssh_password: Option<String>,
    ssh_passphrase: Option<String>,
    proxy_password: Option<String>,
    ssl_client_key_password: Option<String>,
    connection_uri: Option<String>,
}

#[derive(Deserialize)]
#[derive(Debug)]
struct ImportQuery {
    #[serde(rename = "connectionId")]
    connection_id: Option<String>,
    #[serde(rename = "database")]
    database: Option<String>,
    #[serde(rename = "title")]
    title: Option<String>,
    #[serde(rename = "sqlText")]
    sql_text: Option<String>,
}

// ── XML 写入辅助函数 ──

fn write_start(w: &mut Writer<Cursor<Vec<u8>>>, tag: &str) -> Result<()> {
    w.write_event(Event::Start(BytesStart::new(tag)))?;
    Ok(())
}

fn write_end(w: &mut Writer<Cursor<Vec<u8>>>, tag: &str) -> Result<()> {
    w.write_event(Event::End(BytesEnd::new(tag)))?;
    Ok(())
}

fn write_elem(w: &mut Writer<Cursor<Vec<u8>>>, tag: &str, value: &str) -> Result<()> {
    w.write_event(Event::Start(BytesStart::new(tag)))?;
    w.write_event(Event::Text(BytesText::new(value)))?;
    w.write_event(Event::End(BytesEnd::new(tag)))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redacts_password_in_connection_uri() {
        assert_eq!(
            redact_connection_uri("mongodb://alice:secret@db.example.com:27017/app?authSource=admin"),
            "mongodb://alice:***@db.example.com:27017/app?authSource=admin"
        );
        // 没有口令时保持原样
        assert_eq!(
            redact_connection_uri("mongodb://db.example.com:27017/app"),
            "mongodb://db.example.com:27017/app"
        );
        assert_eq!(redact_connection_uri("not a uri"), "not a uri");
    }

    #[test]
    fn masked_uri_password_is_dropped_on_import() {
        assert_eq!(
            strip_masked_uri_password("mongodb://alice:***@db.example.com:27017/app"),
            "mongodb://alice@db.example.com:27017/app"
        );
        // 没有打码占位符时保持原样
        assert_eq!(
            strip_masked_uri_password("mongodb://alice@db.example.com/app"),
            "mongodb://alice@db.example.com/app"
        );
    }

    #[test]
    fn saved_query_keeps_surrounding_blank_lines() {
        let text = "\nSELECT 1;\n\n";
        assert_eq!(saved_query_text(text).unwrap(), text);
        assert!(saved_query_text(" \n\t").is_err());
    }

    #[test]
    fn dump_cancel_checkpoint_returns_early() {
        let cancel = std::sync::atomic::AtomicBool::new(false);
        assert!(ensure_dump_not_cancelled(&cancel).is_ok());
        cancel.store(true, std::sync::atomic::Ordering::Relaxed);
        let error = ensure_dump_not_cancelled(&cancel).unwrap_err();
        assert!(error.to_string().contains("转储已取消"));
    }

    #[test]
    fn atomic_file_tracks_written_bytes() {
        let dir = std::env::temp_dir().join(format!("freedb-atomic-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("out.sql");
        let mut file = AtomicFile::create(&path).unwrap();
        file.write("SELECT 1;").unwrap();
        assert_eq!(file.written(), 9);
        file.finish().unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "SELECT 1;");
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_dir(&dir);
    }

    #[test]
    fn default_ports_match_engine_defaults() {
        assert_eq!(default_port(DatabaseKind::MySql), 3306);
        assert_eq!(default_port(DatabaseKind::Postgres), 5432);
        assert_eq!(default_port(DatabaseKind::MongoDb), 27017);
    }
}
