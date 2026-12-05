/// SessionManager —— 管理数据库会话，内置连接池、自动重试、后台 keepalive。
///
/// 每次数据库操作都通过 acquire → 复用缓存连接 → ping 健康检查 流程。
/// 所有 DatabaseDriver 方法都通过池化 handle 执行，不再自行建连。
/// 遇到 transient 错误（连接断开、超时等）自动 exponential backoff 重试（最多 3 次）。
/// 后台每 60s 对所有缓存连接做 ping，清理死连接。
///
/// 用户 SQL 会带标签页会话 id：同一标签页始终复用同一条连接，事务、`SET` 变量、
/// 临时表只属于该标签页；元数据/DDL 等操作使用共享连接，不会被标签页事务阻塞。
use connection_pool::ConnectionPool;
use core_domain::{
    AppError, AppResult, ConnectionProfile, ConnectionState, DatabaseKind, ExplorerNode,
    QueryExecution, QueryResult, RetryConfig, TableChangeSet, TableDefinition, TableRef,
};
use driver_api::DatabaseDriver;
use parking_lot::{Mutex, RwLock};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::time::sleep;

/// 轮询取消标志：100ms 粒度足以让「停止」立即生效，比额外维护通知通道简单
async fn wait_cancel(cancel: &Arc<AtomicBool>) {
    loop {
        if cancel.load(Ordering::Relaxed) {
            return;
        }
        sleep(Duration::from_millis(100)).await;
    }
}

/// 内联重试+连接池复用循环。
///
/// $call 是一个表达式，其中 `$h` 绑定到 `&mut ConnectionHandle`，`$d` 绑定到 `&dyn DatabaseDriver`。
macro_rules! with_pool {
    ($self:expr, $profile:expr, $password:expr, $db:expr, $session:expr, $retryable:expr, $h:ident, $d:ident => $call:expr) => {{
        let mut last_err: Option<AppError> = None;
        #[allow(unused_assignments)]
        let mut result = Err(AppError::connection("retry exhausted"));
        for attempt in 0..=$self.retry.max_retries {
            if attempt > 0 {
                let backoff = $self.backoff_ms(attempt);
                tracing::info!(connection_id = %$profile.id, attempt, backoff_ms = backoff, "重试数据库操作");
                sleep(Duration::from_millis(backoff)).await;
                $self.set_reconnecting(&$profile.id, last_err.as_ref());
            }
            let handle = match $self.pool.acquire($profile, $password, $db, $session).await {
                Ok(h) => h,
                Err(e) => {
                    tracing::warn!(connection_id = %$profile.id, error = %e, "获取连接失败");
                    // 非临时性错误（如等待空闲连接超时）重试也不会好转，直接结束
                    let retryable_conn = $self.is_retryable(&e);
                    last_err = Some(e);
                    if !retryable_conn {
                        break;
                    }
                    continue;
                }
            };
            let mut guard = handle.lock().await;
            let $h: &mut driver_api::ConnectionHandle = &mut *guard;
            let $d: &dyn DatabaseDriver = match $profile.kind {
                DatabaseKind::Postgres => &$self.pool.postgres,
                DatabaseKind::MySql => &$self.pool.mysql,
                DatabaseKind::MongoDb => &$self.pool.mongodb,
                DatabaseKind::Sqlite => &$self.pool.sqlite,
            };
            match $call.await {
                Ok(val) => {
                    drop(guard);
                    $self.set_connected(&$profile.id);
                    result = Ok(val);
                    break;
                }
                Err(e) if $retryable && $self.is_retryable(&e) => {
                    drop(guard);
                    tracing::warn!(connection_id = %$profile.id, error = %e, "操作失败（可重试），驱逐连接");
                    $self.pool.evict_handle(&handle);
                    last_err = Some(e);
                }
                Err(e) => {
                    drop(guard);
                    tracing::error!(connection_id = %$profile.id, error = %e, "操作失败（不可重试）");
                    $self.set_failed(&$profile.id, &e);
                    result = Err(e);
                    break;
                }
            }
        }
        if result.is_err() {
            let err = last_err.unwrap_or_else(|| AppError::connection("retry exhausted"));
            tracing::error!(connection_id = %$profile.id, error = %err, "重试耗尽，操作最终失败");
            $self.set_failed(&$profile.id, &err);
        }
        result
    }};
}


#[derive(Debug, Clone)]
pub struct SessionStatus {
    pub state: ConnectionState,
    pub last_error: Option<String>,
}

#[derive(Clone)]
pub struct SessionManager {
    pool: Arc<ConnectionPool>,
    statuses: Arc<RwLock<HashMap<String, SessionStatus>>>,
    disconnected_by_user: Arc<RwLock<HashSet<String>>>,
    /// 带有会话状态的标签页会话 id（事务 / `SET` / `USE` / 临时表 / 锁 / XA 等）。
    /// 一旦标记就保持到该会话被驱逐或连接断开：换连接重放会读到错误快照，
    /// 后续 COMMIT 也会落在另一条连接上而失败。
    session_dirty: Arc<Mutex<HashSet<String>>>,
    retry: RetryConfig,
}

impl Default for SessionManager {
    fn default() -> Self {
        Self::with_retry_config(RetryConfig::default())
    }
}

impl SessionManager {
    pub fn with_retry_config(retry: RetryConfig) -> Self {
        let pool = Arc::new(ConnectionPool::new(retry.keepalive_interval_secs));
        Self {
            pool,
            statuses: Arc::new(RwLock::new(HashMap::new())),
            disconnected_by_user: Arc::new(RwLock::new(HashSet::new())),
            session_dirty: Arc::new(Mutex::new(HashSet::new())),
            retry,
        }
    }

    pub fn start_keepalive(&self) {
        self.pool.start_keepalive();
    }

    /// 预热连接池：后台建立一个额外连接，供并发操作复用，避免首次打开表时两个查询争抢同一个连接。
    pub async fn prewarm_connection(
        &self,
        profile: &ConnectionProfile,
        password: &str,
        database: Option<&str>,
    ) {
        if let Err(e) = self.pool.prewarm(profile, password, database).await {
            tracing::warn!(connection_id = %profile.id, error = %e, "连接池预热失败（不影响正常使用）");
        }
    }

    fn driver(&self, kind: DatabaseKind) -> &dyn DatabaseDriver {
        match kind {
            DatabaseKind::MySql => &self.pool.mysql,
            DatabaseKind::Postgres => &self.pool.postgres,
            DatabaseKind::MongoDb => &self.pool.mongodb,
            DatabaseKind::Sqlite => &self.pool.sqlite,
        }
    }

    fn backoff_ms(&self, attempt: u32) -> u64 {
        self.retry
            .base_delay_ms
            .saturating_mul(2u64.saturating_pow(attempt.saturating_sub(1)))
            .min(self.retry.max_delay_ms)
    }

    fn is_retryable(&self, error: &AppError) -> bool {
        error.is_transient()
    }

    /// 该会话是否允许自动重试。会话一旦带上事务/`SET`/临时表等状态，
    /// 换连接重放会读到错误快照，因此禁止自动重试；共享连接不承载会话状态，不限制。
    fn is_retryable_session(&self, session: Option<&str>) -> bool {
        match session {
            Some(session) => !self.session_dirty.lock().contains(session),
            None => true,
        }
    }

    fn mark_session_dirty(&self, session: &str) {
        self.session_dirty.lock().insert(session.to_string());
    }

    /// 语句执行成功后按需标记会话状态（保守策略：一旦标记保持到会话被释放）
    fn note_session_statement(&self, session: Option<&str>, sql: &str) {
        if let Some(session) = session {
            if statement_dirties_session(sql) {
                self.mark_session_dirty(session);
            }
        }
    }

    fn clear_session_dirty(&self, session: &str) {
        self.session_dirty.lock().remove(session);
    }

    fn clear_all_session_dirty(&self) {
        self.session_dirty.lock().clear();
    }

    // ── 公共 API ──

    pub async fn test_connection(
        &self,
        profile: &ConnectionProfile,
        password: &str,
    ) -> AppResult<()> {
        let result = self
            .driver(profile.kind)
            .test_connection(profile, password)
            .await;
        self.store_status(profile.id.clone(), &result);
        result
    }

    pub async fn load_connection_tree(
        &self,
        profile: &ConnectionProfile,
        password: &str,
    ) -> AppResult<Vec<ExplorerNode>> {
        let db = profile.default_database.as_deref();
        let mut roots = with_pool!(self, profile, password, db, None, true, h, d => d.list_roots(h, &profile.id))?;
        // PostgreSQL 连接固定绑定 default_database，点开其它库实际看到的是默认库的
        // schema 和同名表；只暴露当前真正连着的库，避免展示错误数据。
        if profile.kind == DatabaseKind::Postgres {
            let effective_db = profile.default_database.as_deref().unwrap_or("postgres");
            roots.retain(|node| node.database.as_deref() == Some(effective_db));
        }
        Ok(roots)
    }

    pub async fn load_node_children(
        &self,
        profile: &ConnectionProfile,
        password: &str,
        node: &ExplorerNode,
    ) -> AppResult<Vec<ExplorerNode>> {
        let db = node.database.as_deref().or(profile.default_database.as_deref());
        with_pool!(self, profile, password, db, None, true, h, d => d.list_children(h, &profile.id, node))
    }

    pub async fn load_table_definition(
        &self,
        profile: &ConnectionProfile,
        password: &str,
        table: &TableRef,
    ) -> AppResult<TableDefinition> {
        let db = table.database.as_deref().or(profile.default_database.as_deref());
        with_pool!(self, profile, password, db, None, true, h, d => d.load_table_definition(h, table))
    }

    pub async fn load_routine_definition(
        &self,
        profile: &ConnectionProfile,
        password: &str,
        routine: &core_domain::RoutineRef,
    ) -> AppResult<core_domain::RoutineDefinition> {
        let db = routine.database.as_deref().or(profile.default_database.as_deref());
        with_pool!(self, profile, password, db, None, true, h, d => d.load_routine_definition(h, routine))
    }

    pub async fn preview_table(
        &self,
        profile: &ConnectionProfile,
        password: &str,
        table: &TableRef,
        limit: u32,
    ) -> AppResult<QueryResult> {
        let db = table.database.as_deref().or(profile.default_database.as_deref());
        with_pool!(self, profile, password, db, None, true, h, d => d.preview_table(h, table, limit))
    }

    /// 执行单条 SQL。
    ///
    /// `session` 为该 SQL 所属标签页的会话 id；传入后该标签页始终复用同一条连接，
    /// 事务/`SET` 变量/临时表不会泄漏到其它标签页。
    pub async fn execute_sql(
        &self,
        profile: &ConnectionProfile,
        password: &str,
        execution: QueryExecution,
        session: Option<&str>,
    ) -> AppResult<QueryResult> {
        let db_owned = execution.database.clone().or_else(|| profile.default_database.clone());
        let db: Option<&str> = db_owned.as_deref();
        let exec = execution;
        let retryable = is_retryable_statement(&exec.sql) && self.is_retryable_session(session);
        let result = with_pool!(self, profile, password, db, session, retryable, h, d => d.execute_sql(h, exec.clone()));
        if result.is_ok() {
            self.note_session_statement(session, &exec.sql);
        }
        result
    }

    /// 批量执行 SQL 语句，所有语句在同一个连接上按顺序执行。
    /// 用于保持 MySQL 用户变量（@var）在语句间的持久性。
    /// 遇到临时性连接错误时自动重连并重试当前语句（最多 max_retries 次）
    pub async fn execute_sql_batch(
        &self,
        profile: &ConnectionProfile,
        password: &str,
        connection_id: &str,
        database: Option<&str>,
        statements: Vec<String>,
        session: Option<&str>,
    ) -> Vec<AppResult<QueryResult>> {
        // 逐条执行时库名可能被 `use <db>` 改变，这里保持可变。
        let mut current_db: Option<String> = database
            .map(str::to_string)
            .or_else(|| profile.default_database.clone());
        let total = statements.len();
        let mut handle = match self.pool.acquire(profile, password, current_db.as_deref(), session).await {
            Ok(h) => h,
            Err(e) => {
                return statements.into_iter().map(|_| Err(e.clone_error())).collect();
            }
        };
        let mut results = Vec::with_capacity(statements.len());
        for stmt in statements {
            let mut attempt = 0u32;
            loop {
                let mut guard = handle.lock().await;
                let h: &mut driver_api::ConnectionHandle = &mut *guard;
                let d: &dyn DatabaseDriver = match profile.kind {
                    DatabaseKind::Postgres => &self.pool.postgres,
                    DatabaseKind::MySql => &self.pool.mysql,
                    DatabaseKind::MongoDb => &self.pool.mongodb,
                    DatabaseKind::Sqlite => &self.pool.sqlite,
                };
                let exec = QueryExecution {
                    connection_id: connection_id.to_string(),
                    database: current_db.clone(),
                    sql: stmt.clone(),
                };
                match d.execute_sql(h, exec).await {
                    Ok(r) => {
                        drop(guard);
                        if let Some(target) = r.switched_database.clone() {
                            current_db = Some(target);
                        }
                        self.note_session_statement(session, &stmt);
                        results.push(Ok(r));
                        break;
                    }
                    Err(e)
                        if is_retryable_statement(&stmt)
                            && self.is_retryable(&e)
                            && self.is_retryable_session(session)
                            && attempt < self.retry.max_retries =>
                    {
                        attempt += 1;
                        let backoff = self.backoff_ms(attempt);
                        tracing::warn!(
                            connection_id = %profile.id, attempt, backoff_ms = backoff, error = %e,
                            "操作失败（可重试），驱逐连接后重连"
                        );
                        drop(guard);
                        self.pool.evict_handle(&handle);
                        self.set_reconnecting(connection_id, Some(&e));
                        sleep(Duration::from_millis(backoff)).await;
                        match self.pool.acquire(profile, password, current_db.as_deref(), session).await {
                            Ok(h) => { handle = h; }
                            Err(acquire_err) => {
                                results.push(Err(acquire_err));
                                pad_unexecuted_results(&mut results, total);
                                return results;
                            }
                        }
                    }
                    Err(e) => {
                        drop(guard);
                        results.push(Err(e));
                        // 后续语句未执行：补成等长的错误，保证调用方可以按索引对齐
                        pad_unexecuted_results(&mut results, total);
                        return results;
                    }
                }
            }
        }
        self.set_connected(connection_id);
        results
    }

    /// 逐条执行 SQL，每条完成即通过回调返回结果（用于实时推送消息）
    /// 遇到临时性连接错误时自动重连并重试当前语句（最多 max_retries 次）
    ///
    /// `cancel` 置位后立即中断在途语句：丢弃执行的 Future 并驱逐该连接的缓存，
    /// 句柄释放时 socket 关闭，数据库侧随之终止该语句。
    ///
    /// 返回 `true` 表示全部语句执行完毕，`false` 表示被取消或回调要求提前停止。
    // 参数确实较多：连接上下文 + 语句 + 会话 + 取消 + 回调；拆结构体收益不大
    #[allow(clippy::too_many_arguments)]
    pub async fn execute_sql_batch_streaming(
        &self,
        profile: &ConnectionProfile,
        password: &str,
        connection_id: &str,
        database: Option<&str>,
        statements: Vec<String>,
        session: Option<&str>,
        cancel: Arc<AtomicBool>,
        mut on_result: impl FnMut(String, AppResult<QueryResult>) -> bool,
    ) -> bool {
        let mut current_db: Option<String> = database
            .map(str::to_string)
            .or_else(|| profile.default_database.clone());
        let mut handle = match self.pool.acquire(profile, password, current_db.as_deref(), session).await {
            Ok(h) => h,
            Err(e) => {
                for stmt in statements {
                    if !on_result(stmt, Err(e.clone_error())) { break; }
                }
                return false;
            }
        };
        for stmt in statements {
            if cancel.load(Ordering::Relaxed) {
                return false;
            }
            let mut attempt = 0u32;
            loop {
                let d: &dyn DatabaseDriver = match profile.kind {
                    DatabaseKind::Postgres => &self.pool.postgres,
                    DatabaseKind::MySql => &self.pool.mysql,
                    DatabaseKind::MongoDb => &self.pool.mongodb,
                    DatabaseKind::Sqlite => &self.pool.sqlite,
                };
                let exec = QueryExecution {
                    connection_id: connection_id.to_string(),
                    database: current_db.clone(),
                    sql: stmt.clone(),
                };
                // 与取消信号竞争：取消时直接丢弃在途语句的 Future，而不是等它返回
                let outcome = {
                    let mut guard = handle.lock().await;
                    let h: &mut driver_api::ConnectionHandle = &mut *guard;
                    tokio::select! {
                        result = d.execute_sql(h, exec) => Some(result),
                        _ = wait_cancel(&cancel) => None,
                    }
                };
                let Some(result) = outcome else {
                    // 丢弃 Future 不会停止已经开始的执行：SQLite 的 blocking 任务
                    // 仍持有连接并可能提交。先显式中断，再驱逐。
                    if let Ok(guard) = handle.try_lock() {
                        guard.interrupt();
                    }
                    self.pool.evict_handle(&handle);
                    tracing::info!(connection_id = %profile.id, "查询已取消，已中断并驱逐连接");
                    return false;
                };
                match result {
                    Ok(result) => {
                        // `use <db>` 生效：后续语句必须切到目标库。
                        if let Some(target) = result.switched_database.clone() {
                            current_db = Some(target);
                        }
                        self.note_session_statement(session, &stmt);
                        if !on_result(stmt, Ok(result)) { return false; }
                        break;
                    }
                    Err(e)
                        if is_retryable_statement(&stmt)
                            && self.is_retryable(&e)
                            && self.is_retryable_session(session)
                            && attempt < self.retry.max_retries =>
                    {
                        attempt += 1;
                        let backoff = self.backoff_ms(attempt);
                        tracing::warn!(
                            connection_id = %profile.id,
                            attempt,
                            backoff_ms = backoff,
                            error = %e,
                            "操作失败（可重试），驱逐连接后重连"
                        );
                        self.pool.evict_handle(&handle);
                        self.set_reconnecting(connection_id, Some(&e));
                        sleep(Duration::from_millis(backoff)).await;
                        match self.pool.acquire(profile, password, current_db.as_deref(), session).await {
                            Ok(h) => { handle = h; }
                            Err(acquire_err) => {
                                tracing::error!(connection_id = %profile.id, error = %acquire_err, "重连失败");
                                on_result(stmt, Err(acquire_err));
                                return false;
                            }
                        }
                    }
                    Err(e) => {
                        if !on_result(stmt, Err(e)) { return false; }
                        break;
                    }
                }
            }
        }
        self.set_connected(connection_id);
        true
    }

    pub async fn apply_table_changes(
        &self,
        profile: &ConnectionProfile,
        password: &str,
        changes: TableChangeSet,
    ) -> AppResult<QueryResult> {
        let db = changes.table.database.as_deref().or(profile.default_database.as_deref());
        with_pool!(self, profile, password, db, None, true, h, d => d.apply_table_changes(h, changes.clone()))
    }

    pub async fn dump_table_all_data(
        &self,
        profile: &ConnectionProfile,
        password: &str,
        table: &TableRef,
    ) -> AppResult<QueryResult> {
        let db = table.database.as_deref().or(profile.default_database.as_deref());
        with_pool!(self, profile, password, db, None, true, h, d => d.dump_table_all_data(h, table))
    }

    pub async fn show_processlist(
        &self,
        profile: &ConnectionProfile,
        password: &str,
    ) -> AppResult<Vec<core_domain::ProcessInfo>> {
        let db = profile.default_database.as_deref();
        with_pool!(self, profile, password, db, None, true, h, d => d.show_processlist(h))
    }

    // ── DDL 操作 ──

    pub async fn create_database(
        &self,
        profile: &ConnectionProfile,
        password: &str,
        name: &str,
        charset: Option<&str>,
        collation: Option<&str>,
    ) -> AppResult<()> {
        let db = profile.default_database.as_deref();
        with_pool!(self, profile, password, db, None, true, h, d => d.create_database(h, name, charset, collation))
    }

    pub async fn rename_database(
        &self,
        profile: &ConnectionProfile,
        password: &str,
        old_name: &str,
        new_name: &str,
    ) -> AppResult<()> {
        let db = profile.default_database.as_deref();
        with_pool!(self, profile, password, db, None, true, h, d => d.rename_database(h, old_name, new_name))
    }

    pub async fn drop_database(
        &self,
        profile: &ConnectionProfile,
        password: &str,
        name: &str,
    ) -> AppResult<()> {
        let db = profile.default_database.as_deref();
        with_pool!(self, profile, password, db, None, true, h, d => d.drop_database(h, name))
    }

    pub async fn create_schema(
        &self,
        profile: &ConnectionProfile,
        password: &str,
        database: &str,
        name: &str,
    ) -> AppResult<()> {
        with_pool!(self, profile, password, Some(database), None, true, h, d => d.create_schema(h, database, name))
    }

    pub async fn rename_schema(
        &self,
        profile: &ConnectionProfile,
        password: &str,
        database: &str,
        old_name: &str,
        new_name: &str,
    ) -> AppResult<()> {
        with_pool!(self, profile, password, Some(database), None, true, h, d => d.rename_schema(h, database, old_name, new_name))
    }

    pub async fn drop_schema(
        &self,
        profile: &ConnectionProfile,
        password: &str,
        database: &str,
        name: &str,
    ) -> AppResult<()> {
        with_pool!(self, profile, password, Some(database), None, true, h, d => d.drop_schema(h, database, name))
    }

    pub async fn rename_table(
        &self,
        profile: &ConnectionProfile,
        password: &str,
        database: &str,
        schema: Option<&str>,
        old_name: &str,
        new_name: &str,
    ) -> AppResult<()> {
        with_pool!(self, profile, password, Some(database), None, true, h, d => d.rename_table(h, database, schema, old_name, new_name))
    }

    pub async fn load_tables_summary(
        &self,
        profile: &ConnectionProfile,
        password: &str,
        database: &str,
        schema: Option<&str>,
    ) -> AppResult<Vec<driver_api::TableSummary>> {
        with_pool!(self, profile, password, Some(database), None, true, h, d => d.load_tables_summary(h, database, schema))
    }

    pub async fn load_routines_summary(
        &self,
        profile: &ConnectionProfile,
        password: &str,
        database: &str,
        schema: Option<&str>,
    ) -> AppResult<Vec<driver_api::TableSummary>> {
        with_pool!(self, profile, password, Some(database), None, true, h, d => d.load_routines_summary(h, database, schema))
    }

    pub async fn load_schemas_summary(
        &self,
        profile: &ConnectionProfile,
        password: &str,
        database: &str,
    ) -> AppResult<Vec<driver_api::SchemaSummary>> {
        with_pool!(self, profile, password, Some(database), None, true, h, d => d.load_schemas_summary(h, database))
    }

    pub async fn load_collection_stats(
        &self,
        profile: &ConnectionProfile,
        password: &str,
        database: &str,
        collection: &str,
    ) -> AppResult<Option<(Option<i64>, Option<i64>, Option<i64>, Option<i64>)>> {
        with_pool!(self, profile, password, Some(database), None, true, h, d => d.load_collection_stats(h, database, collection))
    }

    // ── 连接生命周期 ──

    /// 关闭标签页 / 切换连接时释放该标签页的会话连接。
    pub fn evict_session(&self, session: &str) {
        self.pool.evict_session(session);
        self.clear_session_dirty(session);
    }

    pub fn disconnect_connection(&self, connection_id: &str) {
        self.pool.evict(connection_id);
        // 只清理已随该连接一起被驱逐的会话标记：其它连接上的会话状态必须保留，
        // 否则它们会在事务中重新允许自动重试。
        let live: HashSet<String> = self.pool.live_sessions().into_iter().collect();
        self.session_dirty.lock().retain(|session| live.contains(session));
        self.disconnected_by_user
            .write()
            .insert(connection_id.to_string());
        self.statuses.write().insert(
            connection_id.to_string(),
            SessionStatus {
                state: ConnectionState::Disconnected,
                last_error: None,
            },
        );
    }

    pub fn disconnect_all(&self) {
        self.pool.disconnect_all();
        self.clear_all_session_dirty();
        let ids: Vec<String> = self.statuses.read().keys().cloned().collect();
        self.disconnected_by_user.write().extend(ids);
        self.statuses.write().clear();
    }

    pub fn clear_user_disconnect(&self, connection_id: &str) {
        self.disconnected_by_user.write().remove(connection_id);
    }

    pub fn connection_status(&self, connection_id: &str) -> SessionStatus {
        self.statuses
            .read()
            .get(connection_id)
            .cloned()
            .unwrap_or(SessionStatus {
                state: ConnectionState::Disconnected,
                last_error: None,
            })
    }

    fn store_status<T>(&self, id: String, result: &AppResult<T>) {
        self.statuses.write().insert(id, session_from_result(result));
    }

    fn set_connected(&self, id: &str) {
        if self.disconnected_by_user.read().contains(id) {
            return;
        }
        self.statuses.write().insert(
            id.to_string(),
            SessionStatus {
                state: ConnectionState::Connected,
                last_error: None,
            },
        );
    }

    fn set_failed(&self, id: &str, error: &AppError) {
        self.statuses.write().insert(
            id.to_string(),
            SessionStatus {
                state: ConnectionState::Failed,
                last_error: Some(error.to_string()),
            },
        );
    }

    fn set_reconnecting(&self, id: &str, error: Option<&AppError>) {
        if self.disconnected_by_user.read().contains(id) {
            return;
        }
        self.statuses.write().insert(
            id.to_string(),
            SessionStatus {
                state: ConnectionState::Reconnecting,
                last_error: error.map(|e| e.to_string()),
            },
        );
    }
}

fn session_from_result<T>(result: &AppResult<T>) -> SessionStatus {
    match result {
        Ok(_) => SessionStatus {
            state: ConnectionState::Connected,
            last_error: None,
        },
        Err(e) => SessionStatus {
            state: ConnectionState::Failed,
            last_error: Some(e.to_string()),
        },
    }
}

/// 只有只读语句允许自动重试。
///
/// 写语句在「服务端已执行成功、但响应包在连接断开前丢失」时重试会执行两次
/// （重复 INSERT），所以宁可把错误抛给用户。
fn is_retryable_statement(sql: &str) -> bool {
    let body = sql.trim();
    if body.is_empty() {
        return false;
    }
    let lower = body.to_ascii_lowercase();
    let first = lower
        .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .find(|token| !token.is_empty())
        .unwrap_or("");
    match first {
        "select" | "show" | "describe" | "desc" | "pragma" | "values" | "table" => true,
        // EXPLAIN ANALYZE 会真正执行语句
        "explain" => !lower.contains("analyze"),
        // Mongo Shell：db.xxx.find(...) 等只读方法
        "db" => {
            const READ_OPS: [&str; 10] = [
                "find(",
                "findone(",
                "count(",
                "countdocuments(",
                "estimateddocumentcount(",
                "distinct(",
                "listindexes(",
                "listcollections(",
                "explain(",
                "aggregate(",
            ];
            READ_OPS.iter().any(|op| lower.contains(op))
                && !lower.contains("$out")
                && !lower.contains("$merge")
        }
        // with 可能包含 data-modifying CTE，按保守策略不重试
        _ => false,
    }
}

/// 失败后把尚未执行的语句补成等长错误，保证返回数组与输入一一对应，
/// 调用方可以按索引判断哪些语句没执行。已成功/已失败的部分保持不变。
fn pad_unexecuted_results(results: &mut Vec<AppResult<QueryResult>>, total: usize) {
    let skipped = AppError::Query(
        i18n::tr!("前一条语句失败，本条未执行").to_string(),
    );
    while results.len() < total {
        results.push(Err(skipped.clone_error()));
    }
}

/// 去掉前导空白与简单注释（`--` / `#` / `/* */`），用于识别首关键字。
fn strip_leading_comments(sql: &str) -> &str {
    let mut rest = sql;
    loop {
        let trimmed = rest.trim_start();
        if let Some(after) = trimmed.strip_prefix("--").or_else(|| trimmed.strip_prefix('#')) {
            rest = after.split_once('\n').map_or("", |(_, tail)| tail);
        } else if let Some(after) = trimmed.strip_prefix("/*") {
            rest = after.split_once("*/").map_or("", |(_, tail)| tail);
        } else {
            return trimmed;
        }
    }
}

/// 语句是否会改变会话状态（事务 / `SET` / `USE` / 临时表 / 锁 / XA / 保存点等）。
/// 只做保守的启发式判断：命中即标记，避免在会话有状态时换连接重放。
fn statement_dirties_session(sql: &str) -> bool {
    let lower = sql.to_ascii_lowercase();
    let first = strip_leading_comments(&lower)
        .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .find(|token| !token.is_empty())
        .unwrap_or("");
    matches!(
        first,
        "begin" | "start" | "set" | "use" | "prepare" | "lock" | "xa" | "savepoint" | "release"
    ) || lower.contains("create temporary")
        || lower.contains("create temp table")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_read_statements_are_retryable() {
        for sql in [
            "SELECT * FROM t",
            "show tables",
            "DESCRIBE t",
            "PRAGMA table_info(t)",
            "EXPLAIN SELECT * FROM t",
            "VALUES (1)",
            "db.users.find({})",
            "db.users.countDocuments({})",
            "db.users.aggregate([{ $match: {} }])",
        ] {
            assert!(is_retryable_statement(sql), "{sql}");
        }
        for sql in [
            "INSERT INTO t VALUES (1)",
            "UPDATE t SET a = 1",
            "DELETE FROM t",
            "WITH c AS (SELECT 1) INSERT INTO t SELECT * FROM c",
            "EXPLAIN ANALYZE DELETE FROM t",
            "db.users.insertOne({})",
            "db.users.deleteMany({})",
            "db.users.aggregate([{ $out: 'x' }])",
            "",
        ] {
            assert!(!is_retryable_statement(sql), "{sql}");
        }
    }

    #[test]
    fn session_state_statements_are_detected() {
        for sql in [
            "BEGIN",
            "  start transaction",
            "SET @a = 1",
            "use shop",
            "PREPARE stmt FROM 'select 1'",
            "LOCK TABLES t WRITE",
            "XA START 'x'",
            "SAVEPOINT sp1",
            "RELEASE SAVEPOINT sp1",
            "CREATE TEMPORARY TABLE tmp (id int)",
            "create temp table tmp2 (id int)",
            "/* hint */ begin",
            "-- 注释\n set @x = 1",
            "# 注释\n use shop",
        ] {
            assert!(statement_dirties_session(sql), "{sql}");
        }
        for sql in [
            "SELECT 1",
            "INSERT INTO t VALUES (1)",
            "COMMIT",
            "ROLLBACK",
            "",
        ] {
            assert!(!statement_dirties_session(sql), "{sql}");
        }
    }

    #[test]
    fn dirty_session_blocks_retry_until_released() {
        let manager = SessionManager::default();
        assert!(manager.is_retryable_session(Some("tab-a")));
        assert!(manager.is_retryable_session(None), "共享连接不承载会话状态，不受限制");

        manager.mark_session_dirty("tab-a");
        assert!(!manager.is_retryable_session(Some("tab-a")));
        assert!(manager.is_retryable_session(Some("tab-b")), "其它标签页不受影响");

        manager.evict_session("tab-a");
        assert!(manager.is_retryable_session(Some("tab-a")), "释放会话后应恢复");

        manager.mark_session_dirty("tab-c");
        manager.disconnect_all();
        assert!(manager.is_retryable_session(Some("tab-c")), "断开全部连接后应清空标记");
    }

    fn sqlite_profile(id: &str, path: &std::path::Path) -> ConnectionProfile {
        ConnectionProfile::from_input(
            id.into(),
            core_domain::ConnectionProfileInput {
                name: id.into(),
                kind: DatabaseKind::Sqlite,
                file_path: Some(path.to_string_lossy().to_string()),
                ..Default::default()
            },
        )
    }

    fn temp_sqlite_path(tag: &str) -> std::path::PathBuf {
        let unique = format!(
            "{}-{}-{}",
            std::process::id(),
            tag,
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        std::env::temp_dir().join(format!("freedb-session-{unique}.sqlite3"))
    }

    /// 断开一个连接只应清理它自己的会话标记，不能影响其它连接上的事务状态。
    #[tokio::test]
    async fn disconnect_connection_only_clears_released_sessions() {
        let path_a = temp_sqlite_path("a");
        let path_b = temp_sqlite_path("b");
        let profile_a = sqlite_profile("conn-a", &path_a);
        let profile_b = sqlite_profile("conn-b", &path_b);
        let manager = SessionManager::default();

        for (profile, session) in [(&profile_a, "tab-a"), (&profile_b, "tab-b")] {
            manager
                .execute_sql(
                    profile,
                    "",
                    QueryExecution {
                        connection_id: profile.id.clone(),
                        database: None,
                        sql: "BEGIN".into(),
                    },
                    Some(session),
                )
                .await
                .unwrap();
            assert!(
                !manager.is_retryable_session(Some(session)),
                "BEGIN 成功后会话应标记为有状态"
            );
        }

        manager.disconnect_connection("conn-a");
        assert!(
            manager.is_retryable_session(Some("tab-a")),
            "连接被断开后其会话标记应清理"
        );
        assert!(
            !manager.is_retryable_session(Some("tab-b")),
            "其它连接上的会话状态必须保留"
        );

        manager.evict_session("tab-b");
        manager.disconnect_all();
        let _ = std::fs::remove_file(&path_a);
        let _ = std::fs::remove_file(&path_b);
    }

    #[test]
    fn padding_fills_result_array_to_statement_count() {
        let mut results: Vec<AppResult<QueryResult>> =
            vec![Err(AppError::Query("boom".into()))];
        pad_unexecuted_results(&mut results, 3);
        assert_eq!(results.len(), 3);

        let expected = i18n::tr!("前一条语句失败，本条未执行");
        for result in &results[1..] {
            match result {
                Err(AppError::Query(msg)) => assert_eq!(msg, expected),
                _ => panic!("未执行的语句应补为错误"),
            }
        }

        // 已有结果更长时不应被截断
        pad_unexecuted_results(&mut results, 1);
        assert_eq!(results.len(), 3);
    }

    /// 真跑一条失败语句，确认批量执行返回的数组与输入等长。
    #[tokio::test]
    async fn failed_batch_pads_unexecuted_statements() {
        let unique = format!(
            "{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let path = std::env::temp_dir().join(format!("freedb-session-batch-{unique}.sqlite3"));
        let profile = ConnectionProfile::from_input(
            "batch-test".into(),
            core_domain::ConnectionProfileInput {
                name: "batch-test".into(),
                kind: DatabaseKind::Sqlite,
                file_path: Some(path.to_string_lossy().to_string()),
                ..Default::default()
            },
        );
        let manager = SessionManager::default();
        let results = manager
            .execute_sql_batch(
                &profile,
                "",
                "batch-test",
                None,
                vec![
                    "CREATE TABLE t (id INTEGER)".to_string(),
                    "THIS IS NOT SQL".to_string(),
                    "SELECT 1".to_string(),
                ],
                Some("tab-batch"),
            )
            .await;

        assert_eq!(results.len(), 3, "结果数组必须与语句数等长");
        assert!(results[0].is_ok(), "第一条应执行成功");
        assert!(matches!(results[1], Err(AppError::Query(_))), "第二条语法错误");
        match &results[2] {
            Err(AppError::Query(msg)) => {
                assert_eq!(msg, i18n::tr!("前一条语句失败，本条未执行"))
            }
            _ => panic!("第三条应补为未执行错误"),
        }

        manager.evict_session("tab-batch");
        manager.disconnect_all();
        let _ = std::fs::remove_file(&path);
    }
}
