use core_domain::{AppError, AppResult, ConnectionProfile, DatabaseKind};
use driver_api::{ConnectionHandle, ConnectionProvider};
use driver_mongodb::MongoDbDriver;
use driver_mysql::MySqlDriver;
use driver_postgres::PostgresDriver;
use driver_sqlite::SqliteDriver;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::SystemTime;
use tokio::sync::Mutex as AsyncMutex;
use tokio::time::{sleep, timeout, Duration};

const POOL_MAX_PER_KEY: usize = 5;
const PING_TIMEOUT_SECS: u64 = 3;
/// 池满时等待空闲连接的整体截止时间（秒）。超过后直接报错，避免无限等待。
const ACQUIRE_TIMEOUT_SECS: u64 = 30;
/// 空闲超过该时长（毫秒）的连接在复用前先验活。
/// 合盖休眠、切换网络（公司 Wi-Fi ↔ 家庭网络）后，池里的 TCP 连接会变成半开死连接，
/// 此时写进 socket 不会有任何报错，读则永远等不到回包。复用前 ping 一次即可发现并重建。
const IDLE_REVERIFY_MS: u64 = 10_000;

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// 池 key。`session` 非空时追加会话后缀，保证同一标签页始终复用同一条连接，
/// 从而把事务、`SET` 变量、临时表等会话状态隔离在标签页内部。
///
/// MongoDB 的连接没有可泄漏的会话状态（命令本身无状态），不参与会话隔离，
/// 避免为每个标签页单独创建 Client 及其后台监控任务。
fn pool_key(
    profile_id: &str,
    kind: DatabaseKind,
    database: Option<&str>,
    session: Option<&str>,
) -> String {
    let base = match kind {
        // MySQL 驱动会在执行语句前 `USE db`；连接本身会跨语句复用，
        // 因此 key 必须带上库名，否则 database 为 None 时会读到上一条语句留下的库。
        DatabaseKind::MySql => match database {
            Some(db) => format!("{profile_id}::mysql:{db}"),
            None => format!("{profile_id}::mysql:__no_db__"),
        },
        DatabaseKind::Postgres | DatabaseKind::MongoDb => match database {
            Some(db) => format!("{profile_id}::{db}"),
            None => format!("{profile_id}::__no_db__"),
        },
        DatabaseKind::Sqlite => match database {
            Some(db) => format!("{profile_id}::sqlite:{db}"),
            None => format!("{profile_id}::sqlite:__no_db__"),
        },
    };
    let session = if kind == DatabaseKind::MongoDb { None } else { session };
    match session {
        Some(session) => format!("{base}::session:{session}"),
        None => base,
    }
}

type ConnHandle = Arc<AsyncMutex<ConnectionHandle>>;

/// 池中一条连接：句柄 + 最近一次确认可用的时间戳（毫秒）。
/// 使用墙钟而非 `Instant`，因为 macOS/Linux 的单调时钟在系统休眠期间不推进，
/// 睡一夜后算出的空闲时长会偏小，正好漏掉需要验活的场景。
struct PooledConn {
    handle: ConnHandle,
    verified_at_ms: AtomicU64,
}

impl PooledConn {
    fn new(handle: ConnHandle) -> Self {
        Self { handle, verified_at_ms: AtomicU64::new(now_ms()) }
    }

    /// 已确认可用的最后时刻，验活成功后调用
    fn touch(&self) {
        self.verified_at_ms.store(now_ms(), Ordering::Relaxed);
    }

    fn idle_ms(&self) -> u64 {
        now_ms().saturating_sub(self.verified_at_ms.load(Ordering::Relaxed))
    }
}

pub struct ConnectionPool {
    entries: Arc<std::sync::Mutex<HashMap<String, Vec<Arc<PooledConn>>>>>,
    pub postgres: PostgresDriver,
    pub mysql: MySqlDriver,
    pub mongodb: MongoDbDriver,
    pub sqlite: SqliteDriver,
    keepalive_secs: u64,
}

impl ConnectionPool {
    pub fn new(keepalive_secs: u64) -> Self {
        Self {
            entries: Arc::new(std::sync::Mutex::new(HashMap::new())),
            postgres: PostgresDriver,
            mysql: MySqlDriver,
            mongodb: MongoDbDriver,
            sqlite: SqliteDriver,
            keepalive_secs,
        }
    }

    fn provider(&self, kind: DatabaseKind) -> &dyn ConnectionProvider {
        match kind {
            DatabaseKind::Postgres => &self.postgres,
            DatabaseKind::MySql => &self.mysql,
            DatabaseKind::MongoDb => &self.mongodb,
            DatabaseKind::Sqlite => &self.sqlite,
        }
    }

    /// 带 3 秒超时的 ping，避免 TCP 超时等待过长
    async fn timed_ping(&self, handle: &mut ConnectionHandle) -> bool {
        let provider: &dyn ConnectionProvider = if handle.is_postgres() {
            &self.postgres
        } else if handle.is_mongodb() {
            &self.mongodb
        } else if handle.is_sqlite() {
            &self.sqlite
        } else {
            &self.mysql
        };
        matches!(
            timeout(Duration::from_secs(PING_TIMEOUT_SECS), provider.ping(handle)).await,
            Ok(Ok(()))
        )
    }

    /// 获取一个健康的连接。优先复用空闲连接，池未满则新建，池满则排队等待。
    pub async fn acquire(
        &self,
        profile: &ConnectionProfile,
        password: &str,
        database: Option<&str>,
        session: Option<&str>,
    ) -> AppResult<Arc<AsyncMutex<ConnectionHandle>>> {
        // PostgreSQL / MongoDB 连接绑定到固定数据库，忽略调用方传入的 database 参数，
        // 始终使用连接配置中的 default_database。Hologres 等代理下 pg_database
        // 列出的逻辑库不能单独作为 dbname 连接，必须连配置的默认库；MongoDB 同理，
        // 建连接时只用表单填的「验证数据库」。
        let effective_db = if matches!(profile.kind, DatabaseKind::Postgres | DatabaseKind::MongoDb) {
            profile.default_database.as_deref()
        } else {
            database
        };
        let key = pool_key(&profile.id, profile.kind, effective_db, session);
        // 会话连接必须唯一：同一标签页的语句要串行复用同一条连接，
        // 否则事务/会话变量会被拆到两条连接上。
        let max_per_key = if session.is_some() && profile.kind != DatabaseKind::MongoDb {
            1
        } else {
            POOL_MAX_PER_KEY
        };

        let mut backoff_ms = 50u64;
        // 池满等待的整体截止时间：超过后直接报错，而不是无限重试。
        let deadline = tokio::time::Instant::now() + Duration::from_secs(ACQUIRE_TIMEOUT_SECS);
        loop {
            if tokio::time::Instant::now() >= deadline {
                tracing::warn!(key = %key, "等待空闲连接超时");
                return Err(AppError::connection(i18n::tr!(
                    "等待空闲连接超时（30 秒），请检查是否有长时间未完成的查询"
                )));
            }
            // 复用空闲连接。频繁使用的连接不做逐次 ping；只有久未确认的连接才先验活，
            // 避免写进休眠/换网后已失效的 socket 导致查询永久挂起。
            let snapshot = self.snapshot(&key);
            let mut dropped_dead = false;
            for entry in &snapshot {
                let Ok(mut guard) = entry.handle.try_lock() else { continue };
                if entry.idle_ms() > IDLE_REVERIFY_MS && !self.timed_ping(&mut guard).await {
                    drop(guard);
                    tracing::info!(key = %key, "空闲连接已失效，丢弃后重建");
                    self.remove(&key, entry);
                    dropped_dead = true;
                    continue;
                }
                entry.touch();
                drop(guard);
                tracing::debug!(key = %key, "连接池命中，复用空闲连接");
                return Ok(entry.handle.clone());
            }
            // 刚丢弃过死连接，重新取快照，避免用过期计数误判池已满
            if dropped_dead {
                continue;
            }

            // 池已满，等待连接释放
            let size = self.len(&key);
            if size >= max_per_key {
                tracing::debug!(key = %key, pool_size = size, "连接池已满，等待空闲连接");
                sleep(Duration::from_millis(backoff_ms)).await;
                backoff_ms = (backoff_ms * 2).min(5000);
                continue;
            }

            // 建新连接
            tracing::info!(key = %key, host = %profile.host, port = profile.port, "连接池新建连接");
            let new = self.provider(profile.kind).connect(profile, password, effective_db).await?;
            let entry = Arc::new(PooledConn::new(Arc::new(AsyncMutex::new(new))));
            self.push(&key, entry.clone());
            return Ok(entry.handle.clone());
        }
    }

    // ── 内部操作 ──

    fn snapshot(&self, key: &str) -> Vec<Arc<PooledConn>> {
        self.entries
            .lock()
            .unwrap()
            .get(key)
            .cloned()
            .unwrap_or_default()
    }

    fn len(&self, key: &str) -> usize {
        self.entries.lock().unwrap().get(key).map_or(0, |v| v.len())
    }

    fn push(&self, key: &str, entry: Arc<PooledConn>) {
        self.entries
            .lock()
            .unwrap()
            .entry(key.to_string())
            .or_default()
            .push(entry);
    }

    fn remove(&self, key: &str, target: &Arc<PooledConn>) {
        let mut map = self.entries.lock().unwrap();
        if let Some(vec) = map.get_mut(key) {
            vec.retain(|e| !Arc::ptr_eq(e, target));
        }
    }

    fn clear_key(&self, key: &str) {
        self.entries.lock().unwrap().remove(key);
    }

    /// 驱逐某一个具体连接（重试/取消时只影响当前会话，不误伤其它标签页）。
    pub fn evict_handle(&self, handle: &ConnHandle) {
        let mut map = self.entries.lock().unwrap();
        let mut removed = 0usize;
        map.retain(|_, entries| {
            let before = entries.len();
            entries.retain(|entry| !Arc::ptr_eq(&entry.handle, handle));
            removed += before - entries.len();
            !entries.is_empty()
        });
        if removed > 0 {
            tracing::info!(removed, "驱逐单条连接");
        }
    }

    /// 驱逐某个标签页会话的所有连接（关闭标签页/切换连接时调用）。
    pub fn evict_session(&self, session: &str) {
        let suffix = format!("::session:{session}");
        let mut map = self.entries.lock().unwrap();
        let count: usize = map.values().map(|entries| entries.len()).sum();
        map.retain(|key, _| !key.ends_with(&suffix));
        let remaining: usize = map.values().map(|entries| entries.len()).sum();
        if count > remaining {
            tracing::info!(session, removed = count - remaining, "驱逐标签页会话连接");
        }
    }

    /// 当前池中仍持有连接的标签页会话 id（用于在连接被驱逐后清理会话状态标记）。
    pub fn live_sessions(&self) -> Vec<String> {
        self.entries
            .lock()
            .unwrap()
            .keys()
            .filter_map(|key| key.rsplit_once("::session:").map(|(_, session)| session.to_string()))
            .collect()
    }

    /// 驱逐某 connection 的所有缓存。
    ///
    /// 只匹配该 connection_id 本身或 `connection_id::` 前缀，避免 `conn-1`
    /// 误删 `conn-10` 的缓存；空 id 直接返回，防止清空整个池。
    pub fn evict(&self, connection_id: &str) {
        if connection_id.is_empty() {
            return;
        }
        let prefix = format!("{connection_id}::");
        let mut map = self.entries.lock().unwrap();
        let count: usize = map.values().map(|v| v.len()).sum();
        map.retain(|k, _| k != connection_id && !k.starts_with(&prefix));
        let remaining: usize = map.values().map(|v| v.len()).sum();
        let removed = count - remaining;
        if removed > 0 {
            tracing::info!(connection_id, removed, "驱逐连接缓存");
        }
    }

    pub fn disconnect_all(&self) {
        self.entries.lock().unwrap().clear();
    }

    /// 预热连接池：建立一个新连接并放入池中，供后续并发操作复用。
    pub async fn prewarm(
        &self,
        profile: &ConnectionProfile,
        password: &str,
        database: Option<&str>,
    ) -> AppResult<()> {
        let effective_db = if matches!(profile.kind, DatabaseKind::Postgres | DatabaseKind::MongoDb) {
            profile.default_database.as_deref()
        } else {
            database
        };
        let key = pool_key(&profile.id, profile.kind, effective_db, None);
        if self.len(&key) >= 2 {
            return Ok(());
        }
        tracing::info!(key = %key, "预热连接池");
        let conn = self.provider(profile.kind).connect(profile, password, effective_db).await?;
        self.push(&key, Arc::new(PooledConn::new(Arc::new(AsyncMutex::new(conn)))));
        Ok(())
    }

    pub fn start_keepalive(self: &Arc<Self>) {
        if tokio::runtime::Handle::try_current().is_ok() {
            let pool = Arc::downgrade(self);
            let interval = self.keepalive_secs;
            tokio::spawn(async move {
                loop {
                    sleep(std::time::Duration::from_secs(interval)).await;
                    let Some(pool) = pool.upgrade() else { break };
                    pool.keepalive_pass().await;
                }
            });
        }
    }

    async fn keepalive_pass(&self) {
        let snapshot: Vec<_> = {
            self.entries
                .lock()
                .unwrap()
                .iter()
                .flat_map(|(k, v)| v.iter().map(|e| (k.clone(), e.clone())))
                .collect()
        };
        for (key, entry) in snapshot {
            // 正在被查询占用的连接 try_lock 会失败，跳过；这类连接由 acquire 的验活兜底
            if let Ok(mut guard) = entry.handle.try_lock() {
                if self.timed_ping(&mut guard).await {
                    entry.touch();
                    continue;
                }
                drop(guard);
                tracing::info!(key = %key, "keepalive ping 失败，清理死连接");
                self.remove(&key, &entry);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn session_keys_are_isolated_from_shared_connections() {
        let shared = pool_key("conn-1", DatabaseKind::MySql, Some("db"), None);
        let tab_a = pool_key("conn-1", DatabaseKind::MySql, Some("db"), Some("query-a"));
        let tab_b = pool_key("conn-1", DatabaseKind::MySql, Some("db"), Some("query-b"));
        assert_ne!(shared, tab_a);
        assert_ne!(tab_a, tab_b);
        assert!(tab_a.ends_with("::session:query-a"));
    }

    #[test]
    fn mongodb_ignores_session_to_reuse_client() {
        let shared = pool_key("conn-1", DatabaseKind::MongoDb, Some("db"), None);
        let session = pool_key("conn-1", DatabaseKind::MongoDb, Some("db"), Some("query-a"));
        assert_eq!(shared, session);
    }

    /// MySQL 每条语句前会 `USE db`，池 key 必须带库名，否则会复用上一条语句的库。
    #[test]
    fn mysql_pool_key_includes_database() {
        let db1 = pool_key("conn-1", DatabaseKind::MySql, Some("db1"), None);
        let db2 = pool_key("conn-1", DatabaseKind::MySql, Some("db2"), None);
        let no_db = pool_key("conn-1", DatabaseKind::MySql, None, None);
        assert_eq!(db1, "conn-1::mysql:db1");
        assert_eq!(no_db, "conn-1::mysql:__no_db__");
        assert_ne!(db1, db2, "不同库必须使用不同的池 key");
        assert_ne!(db1, no_db, "有库与无库必须隔离");

        // 会话后缀仍追加在库名之后
        let session = pool_key("conn-1", DatabaseKind::MySql, Some("db1"), Some("tab-a"));
        assert_eq!(session, "conn-1::mysql:db1::session:tab-a");
    }

    /// evict 必须按 `connection_id` / `connection_id::` 边界匹配，不能误删前缀相同的连接。
    #[test]
    fn evict_matches_exact_connection_prefix_only() {
        let pool = ConnectionPool::new(60);
        {
            let mut map = pool.entries.lock().unwrap();
            for key in [
                "conn-1",
                "conn-1::mysql:db",
                "conn-1::mysql:db::session:tab-a",
                "conn-10::mysql:db",
                "conn-10::mysql:db::session:tab-a",
            ] {
                map.insert(key.to_string(), Vec::new());
            }
        }

        pool.evict("conn-1");

        let keys: Vec<String> = pool.entries.lock().unwrap().keys().cloned().collect();
        assert!(!keys.iter().any(|k| k == "conn-1" || k.starts_with("conn-1::")));
        assert!(
            keys.iter().filter(|k| k.starts_with("conn-10::")).count() == 2,
            "前缀相同的其它连接不能被误删: {keys:?}"
        );
    }

    /// 空 id 不得清空整个池。
    #[test]
    fn evict_empty_id_keeps_all_entries() {
        let pool = ConnectionPool::new(60);
        {
            let mut map = pool.entries.lock().unwrap();
            map.insert("conn-1::mysql:db".to_string(), Vec::new());
            map.insert("conn-2::mysql:db".to_string(), Vec::new());
        }

        pool.evict("");

        assert_eq!(pool.entries.lock().unwrap().len(), 2);
    }

    fn sqlite_profile(path: &str) -> ConnectionProfile {
        ConnectionProfile::from_input(
            "pool-test".into(),
            core_domain::ConnectionProfileInput {
                name: "pool-test".into(),
                kind: DatabaseKind::Sqlite,
                file_path: Some(path.to_string()),
                ..Default::default()
            },
        )
    }

    #[tokio::test]
    async fn sessions_use_distinct_connections_and_reuse_within_session() {
        let path = std::env::temp_dir().join(format!("freedb-pool-{}.sqlite3", std::process::id()));
        let profile = sqlite_profile(path.to_str().unwrap());
        let pool = ConnectionPool::new(60);

        let h1 = pool.acquire(&profile, "", None, Some("tab-a")).await.unwrap();
        let h1_again = pool.acquire(&profile, "", None, Some("tab-a")).await.unwrap();
        let h2 = pool.acquire(&profile, "", None, Some("tab-b")).await.unwrap();
        let shared = pool.acquire(&profile, "", None, None).await.unwrap();

        assert!(Arc::ptr_eq(&h1, &h1_again), "同一会话必须复用同一条连接");
        assert!(!Arc::ptr_eq(&h1, &h2), "不同标签页必须使用不同连接");
        assert!(!Arc::ptr_eq(&h1, &shared), "共享池连接与会话连接必须分开");

        drop((h1, h1_again, h2, shared));
        pool.evict_session("tab-a");
        let keys: Vec<String> = pool.entries.lock().unwrap().keys().cloned().collect();
        assert!(keys.iter().all(|key| !key.ends_with("::session:tab-a")));
        assert!(keys.iter().any(|key| key.ends_with("::session:tab-b")));

        pool.disconnect_all();
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn evict_session_only_targets_its_own_keys() {
        let pool = ConnectionPool::new(60);
        // 只验证 key 匹配规则：不真正建立连接
        let keys = [
            pool_key("c", DatabaseKind::MySql, None, Some("query-a")),
            pool_key("c", DatabaseKind::MySql, None, Some("query-b")),
            pool_key("c", DatabaseKind::MySql, None, None),
        ];
        assert_eq!(keys.iter().filter(|k| k.ends_with("::session:query-a")).count(), 1);
        assert_eq!(keys.iter().filter(|k| k.ends_with("::session:query-b")).count(), 1);
        drop(pool);
    }
}
