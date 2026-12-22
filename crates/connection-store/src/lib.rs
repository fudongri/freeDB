use anyhow::{anyhow, Context, Result};
use chrono::{DateTime, Utc};
use core_domain::{ConnectionProfile, DatabaseKind, ProxyConfig, SshTunnelConfig, SslMode, UiStateValue};
use parking_lot::Mutex;
use rusqlite::{params, Connection, OptionalExtension};
use std::{fs, path::PathBuf, sync::Arc};

#[derive(Clone)]
pub struct ConnectionStore {
    connection: Arc<Mutex<Connection>>,
}

impl ConnectionStore {
    pub fn new() -> Result<Self> {
        let path = database_path()?;
        let connection = Connection::open(&path)?;
        // 库里存着连接配置（旧版本还可能含明文 URI），只允许当前用户读写。
        restrict_db_permissions(&path);
        configure_connection(&connection)?;
        install_sql_trace(&connection);
        let store = Self {
            connection: Arc::new(Mutex::new(connection)),
        };
        store.init()?;
        Ok(store)
    }

    /// 返回共享的 SQLite 连接，供其他持久化模块复用
    pub fn shared_conn(&self) -> Arc<Mutex<Connection>> {
        self.connection.clone()
    }

    pub fn list_connections(&self) -> Result<Vec<ConnectionProfile>> {
        let connection = self.connection.lock();
        let mut statement = connection.prepare(
            "SELECT id, name, kind, group_name, host, port, username, default_database,
                    ssl_mode, sort_order, last_used_at, created_at, updated_at,
                    direct_connection, replica_set, connection_uri, file_path,
                    ssh_tunnel_json, proxy_json, ssl_ca_cert, ssl_client_cert,
                    ssl_client_key, mongo_auth_source, mongo_read_preference
             FROM connection_profiles
             ORDER BY sort_order ASC, name ASC",
        )?;
        let rows = statement.query_map([], map_profile)?;

        rows.collect::<std::result::Result<Vec<_>, _>>()
            .context("failed to list connections")
    }

    pub fn save_connection(&self, profile: &ConnectionProfile) -> Result<()> {
        let connection = self.connection.lock();
        let ssh_json = serde_json::to_string(&profile.ssh_tunnel).unwrap_or_else(|_| "null".into());
        let proxy_json = serde_json::to_string(&profile.proxy).unwrap_or_else(|_| "null".into());
        let max_order: i64 = connection
            .query_row(
                "SELECT COALESCE(MAX(sort_order), -1) FROM connection_profiles",
                [],
                |row| row.get(0),
            )
            .unwrap_or(-1);
        let sort_order = max_order + 1;
        connection.execute(
            "INSERT INTO connection_profiles (
                id, name, kind, group_name, host, port, username, default_database,
                ssl_mode, sort_order, last_used_at, created_at, updated_at,
                direct_connection, replica_set, connection_uri, file_path,
                ssh_tunnel_json, proxy_json, ssl_ca_cert, ssl_client_cert,
                ssl_client_key, mongo_auth_source, mongo_read_preference
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22, ?23, ?24)",
            params![
                profile.id,
                profile.name,
                profile.kind.as_str(),
                profile.group_name,
                profile.host,
                i64::from(profile.port),
                profile.username,
                profile.default_database,
                profile.ssl_mode.as_str(),
                sort_order,
                profile.last_used_at.map(|item| item.to_rfc3339()),
                profile.created_at.to_rfc3339(),
                profile.updated_at.to_rfc3339(),
                profile.direct_connection,
                profile.replica_set,
                profile.connection_uri,
                profile.file_path,
                ssh_json,
                proxy_json,
                profile.ssl_ca_cert,
                profile.ssl_client_cert,
                profile.ssl_client_key,
                profile.mongo_auth_source,
                profile.mongo_read_preference,
            ],
        )?;
        Ok(())
    }

    pub fn update_connection(&self, profile: &ConnectionProfile) -> Result<()> {
        let connection = self.connection.lock();
        let ssh_json = serde_json::to_string(&profile.ssh_tunnel).unwrap_or_else(|_| "null".into());
        let proxy_json = serde_json::to_string(&profile.proxy).unwrap_or_else(|_| "null".into());
        connection.execute(
            "UPDATE connection_profiles
             SET name = ?2, kind = ?3, group_name = ?4, host = ?5, port = ?6,
                 username = ?7, default_database = ?8, ssl_mode = ?9,
                 last_used_at = ?10, updated_at = ?11,
                 direct_connection = ?12, replica_set = ?13, connection_uri = ?14,
                 file_path = ?15, ssh_tunnel_json = ?16, proxy_json = ?17,
                 ssl_ca_cert = ?18, ssl_client_cert = ?19, ssl_client_key = ?20,
                 mongo_auth_source = ?21, mongo_read_preference = ?22
             WHERE id = ?1",
            params![
                profile.id,
                profile.name,
                profile.kind.as_str(),
                profile.group_name,
                profile.host,
                i64::from(profile.port),
                profile.username,
                profile.default_database,
                profile.ssl_mode.as_str(),
                profile.last_used_at.map(|item| item.to_rfc3339()),
                profile.updated_at.to_rfc3339(),
                profile.direct_connection,
                profile.replica_set,
                profile.connection_uri,
                profile.file_path,
                ssh_json,
                proxy_json,
                profile.ssl_ca_cert,
                profile.ssl_client_cert,
                profile.ssl_client_key,
                profile.mongo_auth_source,
                profile.mongo_read_preference,
            ],
        )?;
        Ok(())
    }

    pub fn delete_connection(&self, connection_id: &str) -> Result<()> {
        let connection = self.connection.lock();
        connection.execute(
            "DELETE FROM connection_profiles WHERE id = ?1",
            params![connection_id],
        )?;
        Ok(())
    }

    pub fn get_connection(&self, connection_id: &str) -> Result<Option<ConnectionProfile>> {
        let connection = self.connection.lock();
        connection
            .query_row(
                "SELECT id, name, kind, group_name, host, port, username, default_database,
                        ssl_mode, sort_order, last_used_at, created_at, updated_at,
                        direct_connection, replica_set, connection_uri, file_path,
                        ssh_tunnel_json, proxy_json, ssl_ca_cert, ssl_client_cert,
                        ssl_client_key, mongo_auth_source, mongo_read_preference
                 FROM connection_profiles WHERE id = ?1",
                params![connection_id],
                map_profile,
            )
            .optional()
            .context("failed to query connection")
    }

    pub fn set_last_used_at(&self, connection_id: &str, used_at: DateTime<Utc>) -> Result<()> {
        let connection = self.connection.lock();
        connection.execute(
            "UPDATE connection_profiles SET last_used_at = ?2, updated_at = ?3 WHERE id = ?1",
            params![connection_id, used_at.to_rfc3339(), Utc::now().to_rfc3339()],
        )?;
        Ok(())
    }

    pub fn save_ui_state(&self, value: UiStateValue) -> Result<()> {
        let connection = self.connection.lock();
        connection.execute(
            "INSERT INTO ui_state (id, key, value, updated_at)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
            params![
                format!("ui-{}", value.key),
                value.key,
                value.value,
                Utc::now().to_rfc3339(),
            ],
        )?;
        Ok(())
    }

    pub fn load_ui_state(&self, key: &str) -> Result<Option<String>> {
        let connection = self.connection.lock();
        connection
            .query_row("SELECT value FROM ui_state WHERE key = ?1", params![key], |row| {
                row.get::<_, String>(0)
            })
            .optional()
            .context("failed to load ui state")
    }

    fn init(&self) -> Result<()> {
        let connection = self.connection.lock();
        connection.execute_batch(
            "CREATE TABLE IF NOT EXISTS connection_profiles (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                kind TEXT NOT NULL CHECK (kind IN ('mysql', 'postgres', 'mongodb')),
                group_name TEXT,
                host TEXT NOT NULL,
                port INTEGER NOT NULL,
                username TEXT NOT NULL,
                default_database TEXT,
                connect_timeout_secs INTEGER NOT NULL DEFAULT 5,
                ssl_mode TEXT NOT NULL DEFAULT 'prefer',
                sort_order INTEGER NOT NULL DEFAULT 0,
                last_used_at TEXT,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL,
                direct_connection INTEGER NOT NULL DEFAULT 0,
                ssh_tunnel_json TEXT NOT NULL DEFAULT 'null',
                proxy_json TEXT NOT NULL DEFAULT 'null',
                ssl_ca_cert TEXT,
                ssl_client_cert TEXT,
                ssl_client_key TEXT,
                mongo_auth_source TEXT,
                mongo_read_preference TEXT
            );
            CREATE TABLE IF NOT EXISTS ui_state (
                id TEXT PRIMARY KEY,
                key TEXT NOT NULL UNIQUE,
                value TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );",
        )?;
        // 迁移：老库补列。只忽略「列已存在」，其它错误（磁盘满、库损坏）必须上抛，
        // 否则后续 SQL 会因缺列失败且难以定位。
        add_column_if_missing(
            &connection,
            "connection_profiles",
            "sort_order",
            "ALTER TABLE connection_profiles ADD COLUMN sort_order INTEGER NOT NULL DEFAULT 0",
        )?;
        add_column_if_missing(
            &connection,
            "connection_profiles",
            "direct_connection",
            "ALTER TABLE connection_profiles ADD COLUMN direct_connection INTEGER NOT NULL DEFAULT 0",
        )?;
        add_column_if_missing(
            &connection,
            "connection_profiles",
            "replica_set",
            "ALTER TABLE connection_profiles ADD COLUMN replica_set TEXT",
        )?;
        add_column_if_missing(
            &connection,
            "connection_profiles",
            "connection_uri",
            "ALTER TABLE connection_profiles ADD COLUMN connection_uri TEXT",
        )?;
        add_column_if_missing(
            &connection,
            "connection_profiles",
            "file_path",
            "ALTER TABLE connection_profiles ADD COLUMN file_path TEXT",
        )?;
        // 迁移：更新 kind CHECK 约束以包含 'mongodb' 与 'sqlite'，并补齐全部列（避免重建丢列）。
        // 重建必须放在事务里：任何一步失败都回滚，不能留下「旧表已删、新表未改名」的半成品。
        let needs_check_migration = connection
            .query_row(
                "SELECT sql FROM sqlite_master WHERE type='table' AND name='connection_profiles'",
                [],
                |row| row.get::<_, String>(0),
            )
            .unwrap_or_default();
        if !needs_check_migration.contains("'mongodb'") || !needs_check_migration.contains("'sqlite'") {
            let tx = connection.unchecked_transaction()?;
            let before: i64 =
                tx.query_row("SELECT COUNT(*) FROM connection_profiles", [], |row| row.get(0))?;
            tx.execute_batch(
                "DROP TABLE IF EXISTS _connection_profiles_new;
                 CREATE TABLE _connection_profiles_new (
                     id TEXT PRIMARY KEY, name TEXT NOT NULL,
                     kind TEXT NOT NULL CHECK (kind IN ('mysql', 'postgres', 'mongodb', 'sqlite')),
                     group_name TEXT, host TEXT NOT NULL, port INTEGER NOT NULL,
                     username TEXT NOT NULL, default_database TEXT,
                     connect_timeout_secs INTEGER NOT NULL DEFAULT 5,
                     ssl_mode TEXT NOT NULL DEFAULT 'prefer',
                     ssh_tunnel_json TEXT NOT NULL DEFAULT 'null',
                     sort_order INTEGER NOT NULL DEFAULT 0,
                     last_used_at TEXT, created_at TEXT NOT NULL, updated_at TEXT NOT NULL,
                     direct_connection INTEGER NOT NULL DEFAULT 0,
                     replica_set TEXT, connection_uri TEXT, file_path TEXT
                 );
                 INSERT INTO _connection_profiles_new
                     (id, name, kind, group_name, host, port, username, default_database,
                      connect_timeout_secs, ssl_mode, sort_order,
                      last_used_at, created_at, updated_at,
                      direct_connection, replica_set, connection_uri, file_path)
                 SELECT id, name, kind, group_name, host, port, username, default_database,
                        connect_timeout_secs, ssl_mode, sort_order,
                        last_used_at, created_at, updated_at,
                        direct_connection, replica_set, connection_uri, file_path
                 FROM connection_profiles;",
            )?;
            let after: i64 = tx.query_row(
                "SELECT COUNT(*) FROM _connection_profiles_new",
                [],
                |row| row.get(0),
            )?;
            if before != after {
                return Err(anyhow!(
                    "连接表迁移行数不一致: 迁移前 {before} 行，迁移后 {after} 行"
                ));
            }
            tx.execute_batch(
                "DROP TABLE connection_profiles;
                 ALTER TABLE _connection_profiles_new RENAME TO connection_profiles;",
            )?;
            tx.commit()?;
        }
        // 新增的网络/TLS 配置列统一在重建后补齐，兼容所有旧库。
        add_column_if_missing(
            &connection,
            "connection_profiles",
            "ssh_tunnel_json",
            "ALTER TABLE connection_profiles ADD COLUMN ssh_tunnel_json TEXT NOT NULL DEFAULT 'null'",
        )?;
        add_column_if_missing(
            &connection,
            "connection_profiles",
            "proxy_json",
            "ALTER TABLE connection_profiles ADD COLUMN proxy_json TEXT NOT NULL DEFAULT 'null'",
        )?;
        for (column, ddl) in [
            ("ssl_ca_cert", "ALTER TABLE connection_profiles ADD COLUMN ssl_ca_cert TEXT"),
            ("ssl_client_cert", "ALTER TABLE connection_profiles ADD COLUMN ssl_client_cert TEXT"),
            ("ssl_client_key", "ALTER TABLE connection_profiles ADD COLUMN ssl_client_key TEXT"),
            ("mongo_auth_source", "ALTER TABLE connection_profiles ADD COLUMN mongo_auth_source TEXT"),
            ("mongo_read_preference", "ALTER TABLE connection_profiles ADD COLUMN mongo_read_preference TEXT"),
        ] {
            add_column_if_missing(&connection, "connection_profiles", column, ddl)?;
        }
        Ok(())
    }

    pub fn update_sort_orders(&self, orders: &[(String, i64)]) -> Result<()> {
        let connection = self.connection.lock();
        for (id, order) in orders {
            connection.execute(
                "UPDATE connection_profiles SET sort_order = ?2, updated_at = ?3 WHERE id = ?1",
                params![id, order, Utc::now().to_rfc3339()],
            )?;
        }
        Ok(())
    }
}

/// 统一配置共享同一个 freedb.sqlite3 的连接。
///
/// 多个 store 各自持有一条连接；没有 WAL 时读会阻塞写、写会阻塞读，且并发写入
/// 会直接得到 `database is locked`。`busy_timeout` 让 SQLite 在锁竞争中重试等待。
pub fn configure_connection(connection: &Connection) -> rusqlite::Result<()> {
    connection.busy_timeout(std::time::Duration::from_secs(5))?;
    connection.execute_batch(
        "PRAGMA journal_mode = WAL;
         PRAGMA synchronous = NORMAL;",
    )?;
    Ok(())
}

/// 返回主数据库路径，供 SecureStore 复用
pub fn database_path() -> Result<PathBuf> {
    let primary_dir = primary_data_dir()?;
    let target_path = primary_dir.join("freedb.sqlite3");
    // 旧库迁移是尽力而为：迁移失败（旧库损坏、被占用）只记录告警，
    // 不能让用户连应用都启动不了。
    if let Err(error) = migrate_legacy_database_if_needed(&target_path) {
        tracing::warn!(error = %error, "迁移旧版数据库失败，已跳过");
    }
    Ok(target_path)
}

/// 判断数据库里是否已有任何用户数据。
///
/// 迁移旧库时不能只看连接数：用户可能删光了连接，但历史、收藏、UI 状态仍在。
fn database_has_user_data(path: &PathBuf) -> Result<bool> {
    let connection = Connection::open(path)?;
    let mut statement =
        connection.prepare("SELECT name FROM sqlite_master WHERE type='table'")?;
    let tables: Vec<String> = statement
        .query_map([], |row| row.get(0))?
        .filter_map(|row| row.ok())
        .collect();
    // 表名是固定常量，不存在注入风险
    for table in ["connection_profiles", "saved_queries", "query_history", "ui_state", "metadata_cache"] {
        if !tables.iter().any(|name| name == table) {
            continue;
        }
        let count: i64 =
            connection.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| row.get(0))?;
        if count > 0 {
            return Ok(true);
        }
    }
    Ok(false)
}

/// 数据库文件只允许当前用户读写（0600）。库内含连接配置，
/// 旧版本还可能残留内嵌口令的明文字段。
fn restrict_db_permissions(path: &std::path::Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Err(error) = fs::set_permissions(path, fs::Permissions::from_mode(0o600)) {
            tracing::warn!(path = %path.display(), error = %error, "设置数据库文件权限失败");
        }
    }
    #[cfg(not(unix))]
    {
        let _ = path;
    }
}

/// 原子替换数据库文件：先复制到临时文件并落盘，再替换目标。
/// 替换失败时恢复备份，避免留下半个库。
///
/// WAL 处理：旧库可能还有未 checkpoint 的数据，只复制主文件会丢最近的写入。
/// 先尽量 checkpoint；失败时连 `-wal`/`-shm` 一起复制。替换前也要把旧目标的
/// sidecar 一起挪到备份名下，否则新库会继承旧 WAL 导致损坏。
fn copy_database_atomically(source: &PathBuf, target: &PathBuf) -> Result<()> {
    let temp_path = target.with_extension("sqlite3.tmp");
    let backup_path = target.with_extension("sqlite3.bak");

    let checkpoint_ok = Connection::open(source)
        .and_then(|conn| conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);"))
        .is_ok();

    fs::copy(source, &temp_path)
        .with_context(|| format!("复制旧数据库到 {} 失败", temp_path.display()))?;
    if !checkpoint_ok {
        copy_sidecars(source, &temp_path)?;
    }
    fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(&temp_path)?
        .sync_all()
        .context("旧数据库副本落盘失败")?;
    restrict_db_permissions(&temp_path);

    if target.exists() {
        let _ = fs::remove_file(&backup_path);
        // 备份目标的 WAL/SHM，避免新库启动时套用旧日志
        move_sidecars(target, &backup_path);
        fs::rename(target, &backup_path).context("备份当前数据库失败，已放弃迁移")?;
    }
    match fs::rename(&temp_path, target) {
        Ok(()) => {
            restrict_db_permissions(target);
            move_sidecars(&temp_path, target);
            Ok(())
        }
        Err(error) => {
            if backup_path.exists() {
                let _ = fs::rename(&backup_path, target);
                move_sidecars(&backup_path, target);
            }
            let _ = fs::remove_file(&temp_path);
            remove_sidecars(&temp_path);
            Err(error).context("替换数据库文件失败，已恢复原库")
        }
    }
}

fn sidecar_path(path: &std::path::Path, suffix: &str) -> PathBuf {
    PathBuf::from(format!("{}{suffix}", path.display()))
}

fn copy_sidecars(from: &PathBuf, to: &PathBuf) -> Result<()> {
    for suffix in ["-wal", "-shm"] {
        let source = sidecar_path(from, suffix);
        if !source.exists() {
            continue;
        }
        let destination = sidecar_path(to, suffix);
        fs::copy(&source, &destination)
            .with_context(|| format!("复制 {} 失败", source.display()))?;
        restrict_db_permissions(&destination);
    }
    Ok(())
}

fn move_sidecars(from: &std::path::Path, to: &std::path::Path) {
    for suffix in ["-wal", "-shm"] {
        let source = sidecar_path(from, suffix);
        if source.exists() {
            let _ = fs::rename(&source, sidecar_path(to, suffix));
        }
    }
}

fn remove_sidecars(path: &std::path::Path) {
    for suffix in ["-wal", "-shm"] {
        let _ = fs::remove_file(sidecar_path(path, suffix));
    }
}

fn migrate_legacy_database_if_needed(target_path: &PathBuf) -> Result<()> {
    // 目标库已有任何用户数据就绝不迁移，避免覆盖用户的连接/历史/收藏。
    if target_path.exists() && database_has_user_data(target_path)? {
        return Ok(());
    }

    for legacy_dir in legacy_data_dirs(target_path) {
        let legacy_path = legacy_dir.join("freedb.sqlite3");
        if legacy_path == *target_path || !legacy_path.exists() {
            continue;
        }
        if current_connection_count(&legacy_path)? == 0 {
            continue;
        }

        copy_database_atomically(&legacy_path, target_path)?;
        tracing::info!(
            from = %legacy_path.display(),
            to = %target_path.display(),
            "已迁移旧版数据库"
        );
        return Ok(());
    }

    Ok(())
}

/// 仅当列不存在时执行 ALTER；列已存在视为成功，其它错误上抛。
fn add_column_if_missing(
    connection: &Connection,
    table: &str,
    column: &str,
    ddl: &str,
) -> Result<()> {
    let mut statement = connection.prepare(&format!("PRAGMA table_info({table})"))?;
    let exists = statement
        .query_map([], |row| row.get::<_, String>(1))?
        .filter_map(|row| row.ok())
        .any(|name| name == column);
    if !exists {
        connection.execute(ddl, [])?;
    }
    Ok(())
}

fn primary_data_dir() -> Result<PathBuf> {
    for dir in candidate_data_dirs() {
        if ensure_dir_writable(&dir).is_ok() {
            return Ok(dir);
        }
    }

    Err(anyhow!("unable to create application data directory"))
}

fn candidate_data_dirs() -> Vec<PathBuf> {
    [
        dirs::data_local_dir().map(|path| path.join("freedb")),
        std::env::current_dir().ok().map(|path| path.join(".freedb-data")),
        dirs::home_dir().map(|path| path.join(".freedb")),
    ]
    .into_iter()
    .flatten()
    .collect()
}

fn legacy_data_dirs(target_path: &PathBuf) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = candidate_data_dirs()
        .into_iter()
        .filter(|dir| dir.join("freedb.sqlite3") != *target_path)
        .collect();

    // 从旧 uudb 目录迁移
    let uudb_dirs: Vec<PathBuf> = [
        dirs::data_local_dir().map(|path| path.join("uudb")),
        std::env::current_dir().ok().map(|path| path.join(".uudb-data")),
        dirs::home_dir().map(|path| path.join(".uudb")),
    ]
    .into_iter()
    .flatten()
    .collect();
    dirs.extend(uudb_dirs);

    dirs
}

fn ensure_dir_writable(dir: &PathBuf) -> Result<()> {
    fs::create_dir_all(dir)?;
    let probe_path = dir.join(".write-test");
    fs::write(&probe_path, b"ok")?;
    fs::remove_file(probe_path)?;
    Ok(())
}

fn current_connection_count(path: &PathBuf) -> Result<i64> {
    if !path.exists() {
        return Ok(0);
    }

    let connection = Connection::open(path)?;
    let table_exists = connection
        .query_row(
            "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'connection_profiles' LIMIT 1",
            [],
            |row| row.get::<_, i64>(0),
        )
        .optional()?
        .is_some();

    if !table_exists {
        return Ok(0);
    }

    connection
        .query_row("SELECT COUNT(*) FROM connection_profiles", [], |row| row.get(0))
        .context("failed to count stored connections")
}

fn map_profile(row: &rusqlite::Row<'_>) -> rusqlite::Result<ConnectionProfile> {
    let kind = DatabaseKind::from_db_value(&row.get::<_, String>(2)?).map_err(to_sql_error)?;
    let ssl_mode = SslMode::from_db_value(&row.get::<_, String>(8)?).map_err(to_sql_error)?;
    let sort_order = row.get::<_, i64>(9)?;
    let last_used_at = row
        .get::<_, Option<String>>(10)?
        .map(|value| parse_datetime(&value))
        .transpose()
        .map_err(to_sql_error)?;
    let created_at = parse_datetime(&row.get::<_, String>(11)?).map_err(to_sql_error)?;
    let updated_at = parse_datetime(&row.get::<_, String>(12)?).map_err(to_sql_error)?;
    let direct_connection: i64 = row.get(13)?;
    let replica_set: Option<String> = row.get(14)?;
    let connection_uri: Option<String> = row.get(15)?;
    let file_path: Option<String> = row.get(16)?;
    let ssh_tunnel: Option<SshTunnelConfig> = row
        .get::<_, Option<String>>(17)?
        .and_then(|text| serde_json::from_str(&text).ok());
    let proxy: Option<ProxyConfig> = row
        .get::<_, Option<String>>(18)?
        .and_then(|text| serde_json::from_str(&text).ok());
    let ssl_ca_cert: Option<String> = row.get(19)?;
    let ssl_client_cert: Option<String> = row.get(20)?;
    let ssl_client_key: Option<String> = row.get(21)?;
    let mongo_auth_source: Option<String> = row.get(22)?;
    let mongo_read_preference: Option<String> = row.get(23)?;

    Ok(ConnectionProfile {
        id: row.get(0)?,
        name: row.get(1)?,
        kind,
        group_name: row.get(3)?,
        host: row.get(4)?,
        port: row.get::<_, u16>(5)?,
        username: row.get(6)?,
        default_database: row.get(7)?,
        password_saved: false,
        ssl_mode,
        sort_order,
        last_used_at,
        created_at,
        updated_at,
        direct_connection: direct_connection != 0,
        replica_set,
        connection_uri,
        file_path,
        ssh_tunnel,
        proxy,
        ssl_ca_cert,
        ssl_client_cert,
        ssl_client_key,
        mongo_auth_source,
        mongo_read_preference,
        ssh_password: None,
        ssh_passphrase: None,
        proxy_password: None,
        ssl_client_key_password: None,
    })
}

fn parse_datetime(value: &str) -> std::result::Result<DateTime<Utc>, chrono::ParseError> {
    DateTime::parse_from_rfc3339(value).map(|value| value.with_timezone(&Utc))
}

fn to_sql_error(error: impl std::error::Error + Send + Sync + 'static) -> rusqlite::Error {
    rusqlite::Error::FromSqlConversionFailure(
        0,
        rusqlite::types::Type::Text,
        Box::new(error),
    )
}

// ---- freedb.sqlite3 全量 SQL 运行日志 ----

fn sqlite_trace_callback(event: rusqlite::trace::TraceEvent<'_>) {
    // 只记录语句首次执行的 SQL，不处理 Row（每行触发一次会刷屏）
    if let rusqlite::trace::TraceEvent::Stmt(_stmt, sql) = event {
        // 压平换行/制表符，保证日志窗口单行显示
        let flat = sql.replace(['\n', '\r', '\t'], " ");
        tracing::info!("[freedb.sqlite3] {}", flat);
    }
}

/// 为 freedb.sqlite3 连接注册 SQL 全量 trace，SQLite 执行层自动回调每条语句。
pub fn install_sql_trace(conn: &Connection) {
    use rusqlite::trace::TraceEventCodes;
    conn.trace_v2(
        TraceEventCodes::SQLITE_TRACE_STMT,
        Some(sqlite_trace_callback),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};
    use tracing_subscriber::layer::{Context, Layer};
    use tracing_subscriber::prelude::*;

    // 捕获 info 事件的测试订阅者
    #[derive(Clone)]
    struct CaptureLayer(Arc<Mutex<Vec<String>>>);
    impl<S> Layer<S> for CaptureLayer
    where
        S: tracing::Subscriber,
    {
        fn on_event(
            &self,
            event: &tracing::Event<'_>,
            _ctx: Context<'_, S>,
        ) {
            let mut visitor = CaptureVisitor(String::new());
            event.record(&mut visitor);
            if let Ok(mut buf) = self.0.lock() {
                buf.push(visitor.0);
            }
        }
    }

    struct CaptureVisitor(String);

    impl tracing::field::Visit for CaptureVisitor {
        fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
            if self.0.is_empty() {
                self.0 = format!("{}: {}", field.name(), value);
            } else {
                self.0.push_str(&format!(" {}: {}", field.name(), value));
            }
        }

        fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
            if self.0.is_empty() {
                self.0 = format!("{}: {:?}", field.name(), value);
            } else {
                self.0.push_str(&format!(" {}: {:?}", field.name(), value));
            }
        }
    }

    fn temp_db_dir(case: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "freedb-connection-store-{}-{case}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn configure_connection_enables_wal_and_busy_timeout() {
        let dir = temp_db_dir("wal");
        let path = dir.join("freedb.sqlite3");
        let conn = Connection::open(&path).unwrap();
        configure_connection(&conn).unwrap();
        let mode: String = conn.query_row("PRAGMA journal_mode", [], |row| row.get(0)).unwrap();
        let timeout: i64 = conn.query_row("PRAGMA busy_timeout", [], |row| row.get(0)).unwrap();
        assert_eq!(mode.to_ascii_lowercase(), "wal");
        assert_eq!(timeout, 5000);
        drop(conn);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn database_has_user_data_detects_deleted_connections_case() {
        let dir = temp_db_dir("user-data");
        let path = dir.join("freedb.sqlite3");
        {
            let conn = Connection::open(&path).unwrap();
            conn.execute_batch(
                "CREATE TABLE connection_profiles (id TEXT);
                 CREATE TABLE query_history (id TEXT);",
            )
            .unwrap();
            assert!(!database_has_user_data(&path).unwrap());
            // 连接被删光，但历史还在：此时迁移旧库会覆盖用户数据
            conn.execute("INSERT INTO query_history (id) VALUES ('h1')", []).unwrap();
        }
        assert!(database_has_user_data(&path).unwrap());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn copy_database_atomically_keeps_backup() {
        let dir = temp_db_dir("atomic-copy");
        let source = dir.join("legacy.sqlite3");
        let target = dir.join("freedb.sqlite3");
        fs::write(&source, b"legacy").unwrap();
        fs::write(&target, b"current").unwrap();

        copy_database_atomically(&source, &target).unwrap();

        assert_eq!(fs::read(&target).unwrap(), b"legacy");
        assert_eq!(
            fs::read(target.with_extension("sqlite3.bak")).unwrap(),
            b"current",
            "被替换的库应保留为备份"
        );
        assert!(!target.with_extension("sqlite3.tmp").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn install_sql_trace_records_all_statements() {
        let conn = Connection::open_in_memory().unwrap();
        install_sql_trace(&conn);

        let captured: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
        let subscriber = tracing_subscriber::registry().with(CaptureLayer(captured.clone()));

        tracing::subscriber::with_default(subscriber, || {
            conn.execute_batch("CREATE TABLE t (id INTEGER, name TEXT)").unwrap();
            conn.execute(
                "INSERT INTO t (id, name) VALUES (?1, ?2)",
                rusqlite::params![1, "hello"],
            )
            .unwrap();
            conn.query_row("SELECT name FROM t WHERE id = ?1", [1], |row| {
                row.get::<_, String>(0)
            })
            .unwrap();
        });

        let logs = captured.lock().unwrap();
        let joined: String = logs.join("\n");
        assert!(joined.contains("[freedb.sqlite3] CREATE TABLE t (id INTEGER, name TEXT)"), "应记录 DDL，实际:\n{joined}");
        assert!(joined.contains("[freedb.sqlite3] INSERT INTO t (id, name) VALUES (?1, ?2)"), "应记录 INSERT，实际:\n{joined}");
        assert!(joined.contains("[freedb.sqlite3] SELECT name FROM t WHERE id = ?1"), "应记录 SELECT（保留占位符形态），实际:\n{joined}");
    }

    /// 数据库文件必须只允许当前用户读写（旧装配默认 0644）。
    #[cfg(unix)]
    #[test]
    fn restrict_db_permissions_sets_owner_only() {
        use std::os::unix::fs::PermissionsExt;
        let path = std::env::temp_dir().join(format!(
            "freedb-perm-test-{}-{}.sqlite3",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|value| value.as_nanos())
                .unwrap_or_default()
        ));
        fs::write(&path, b"x").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
        restrict_db_permissions(&path);
        let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "数据库文件权限必须收紧为 0600");
        let _ = fs::remove_file(&path);
    }

    /// 替换数据库时，旧目标的 -wal 必须一起搬到备份名下；
    /// 否则新库启动会套用旧日志，属于静默数据损坏。
    #[test]
    fn copy_database_moves_stale_sidecars_with_backup() {
        let dir = temp_db_dir("atomic-wal");
        let source = dir.join("legacy.sqlite3");
        let target = dir.join("freedb.sqlite3");
        fs::write(&source, b"legacy").unwrap();
        fs::write(&target, b"current").unwrap();
        let target_wal = sidecar_path(&target, "-wal");
        fs::write(&target_wal, b"stale-wal").unwrap();

        copy_database_atomically(&source, &target).unwrap();

        assert_eq!(fs::read(&target).unwrap(), b"legacy");
        assert!(!target_wal.exists(), "新库不能继承旧库的 WAL");
        let backup_wal = sidecar_path(&target.with_extension("sqlite3.bak"), "-wal");
        assert_eq!(
            fs::read(&backup_wal).unwrap(),
            b"stale-wal",
            "旧 WAL 应随备份一起保留"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
