use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use thiserror::Error;
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DatabaseKind {
    MySql,
    Postgres,
    MongoDb,
    Sqlite,
}

impl DatabaseKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::MySql => "mysql",
            Self::Postgres => "postgres",
            Self::MongoDb => "mongodb",
            Self::Sqlite => "sqlite",
        }
    }

    pub fn default_charset(self) -> &'static str {
        match self {
            Self::MySql => "utf8mb4",
            Self::Postgres => "UTF8",
            Self::MongoDb => "",
            Self::Sqlite => "",
        }
    }

    pub fn default_collation(self) -> &'static str {
        match self {
            Self::MySql => "utf8mb4_unicode_ci",
            Self::Postgres => "",
            Self::MongoDb => "",
            Self::Sqlite => "",
        }
    }

    pub fn from_db_value(value: &str) -> Result<Self, AppError> {
        match value {
            "mysql" => Ok(Self::MySql),
            "postgres" => Ok(Self::Postgres),
            "mongodb" => Ok(Self::MongoDb),
            "sqlite" => Ok(Self::Sqlite),
            _ => Err(AppError::Validation(format!("unsupported database kind: {value}"))),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SslMode {
    Disable,
    Prefer,
    Require,
    VerifyCa,
    VerifyFull,
}

impl SslMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Disable => "disable",
            Self::Prefer => "prefer",
            Self::Require => "require",
            Self::VerifyCa => "verify-ca",
            Self::VerifyFull => "verify-full",
        }
    }

    pub fn from_db_value(value: &str) -> Result<Self, AppError> {
        match value {
            "disable" => Ok(Self::Disable),
            "prefer" => Ok(Self::Prefer),
            "require" => Ok(Self::Require),
            "verify-ca" => Ok(Self::VerifyCa),
            "verify-full" => Ok(Self::VerifyFull),
            _ => Err(AppError::Validation(format!("unsupported ssl mode: {value}"))),
        }
    }
}

/// SSH 隧道认证方式。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SshAuthMethod {
    Password,
    PrivateKey,
    Agent,
}

impl Default for SshAuthMethod {
    fn default() -> Self {
        Self::Password
    }
}

impl SshAuthMethod {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Password => "password",
            Self::PrivateKey => "private_key",
            Self::Agent => "agent",
        }
    }

    pub fn from_db_value(value: &str) -> Result<Self, AppError> {
        match value {
            "password" => Ok(Self::Password),
            "private_key" => Ok(Self::PrivateKey),
            "agent" => Ok(Self::Agent),
            _ => Err(AppError::Validation(format!("unsupported ssh auth method: {value}"))),
        }
    }
}

/// SSH 隧道配置。密码/私钥口令不落在这里，分别存安全存储。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct SshTunnelConfig {
    pub enabled: bool,
    pub host: String,
    pub port: u16,
    pub username: String,
    pub auth_method: SshAuthMethod,
    pub private_key_path: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ProxyType {
    Socks5,
    Http,
}

impl Default for ProxyType {
    fn default() -> Self {
        Self::Socks5
    }
}

impl ProxyType {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Socks5 => "socks5",
            Self::Http => "http",
        }
    }

    pub fn from_db_value(value: &str) -> Result<Self, AppError> {
        match value {
            "socks5" => Ok(Self::Socks5),
            "http" => Ok(Self::Http),
            _ => Err(AppError::Validation(format!("unsupported proxy type: {value}"))),
        }
    }
}

/// SOCKS5 / HTTP CONNECT 代理配置。密码不落在这里，存安全存储。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ProxyConfig {
    pub enabled: bool,
    pub proxy_type: ProxyType,
    pub host: String,
    pub port: u16,
    pub username: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConnectionProfileInput {
    pub name: String,
    pub kind: DatabaseKind,
    pub group_name: Option<String>,
    pub host: String,
    pub port: u16,
    pub username: String,
    pub password: Option<String>,
    pub default_database: Option<String>,
    pub save_password: bool,
    pub ssl_mode: SslMode,
    pub direct_connection: bool,
    pub replica_set: Option<String>,
    pub connection_uri: Option<String>,
    pub file_path: Option<String>,
    /// SSH 隧道 / 代理 / TLS 配置
    #[serde(default)]
    pub ssh_tunnel: Option<SshTunnelConfig>,
    #[serde(default)]
    pub proxy: Option<ProxyConfig>,
    #[serde(default)]
    pub ssl_ca_cert: Option<String>,
    #[serde(default)]
    pub ssl_client_cert: Option<String>,
    #[serde(default)]
    pub ssl_client_key: Option<String>,
    #[serde(default)]
    pub mongo_auth_source: Option<String>,
    #[serde(default)]
    pub mongo_read_preference: Option<String>,
    /// 以下口令只在内存/表单中出现，持久化时写入安全存储
    #[serde(skip)]
    pub ssh_password: Option<String>,
    #[serde(skip)]
    pub ssh_passphrase: Option<String>,
    #[serde(skip)]
    pub proxy_password: Option<String>,
    #[serde(skip)]
    pub ssl_client_key_password: Option<String>,
}

impl Default for ConnectionProfileInput {
    fn default() -> Self {
        Self {
            name: String::new(),
            kind: DatabaseKind::MySql,
            group_name: None,
            host: "127.0.0.1".into(),
            port: 3306,
            username: String::new(),
            password: None,
            default_database: None,
            save_password: true,
            ssl_mode: SslMode::Prefer,
            direct_connection: false,
            replica_set: None,
            connection_uri: None,
            file_path: None,
            ssh_tunnel: None,
            proxy: None,
            ssl_ca_cert: None,
            ssl_client_cert: None,
            ssl_client_key: None,
            mongo_auth_source: None,
            mongo_read_preference: None,
            ssh_password: None,
            ssh_passphrase: None,
            proxy_password: None,
            ssl_client_key_password: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConnectionProfile {
    pub id: String,
    pub name: String,
    pub kind: DatabaseKind,
    pub group_name: Option<String>,
    pub host: String,
    pub port: u16,
    pub username: String,
    pub default_database: Option<String>,
    pub password_saved: bool,
    pub ssl_mode: SslMode,
    pub sort_order: i64,
    pub last_used_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub direct_connection: bool,
    pub replica_set: Option<String>,
    pub connection_uri: Option<String>,
    pub file_path: Option<String>,
    #[serde(default)]
    pub ssh_tunnel: Option<SshTunnelConfig>,
    #[serde(default)]
    pub proxy: Option<ProxyConfig>,
    #[serde(default)]
    pub ssl_ca_cert: Option<String>,
    #[serde(default)]
    pub ssl_client_cert: Option<String>,
    #[serde(default)]
    pub ssl_client_key: Option<String>,
    #[serde(default)]
    pub mongo_auth_source: Option<String>,
    #[serde(default)]
    pub mongo_read_preference: Option<String>,
    /// 运行期从安全存储加载的口令，不写库、不导出
    #[serde(skip)]
    pub ssh_password: Option<String>,
    #[serde(skip)]
    pub ssh_passphrase: Option<String>,
    #[serde(skip)]
    pub proxy_password: Option<String>,
    #[serde(skip)]
    pub ssl_client_key_password: Option<String>,
}

impl ConnectionProfile {
    pub fn from_input(id: String, input: ConnectionProfileInput) -> Self {
        let now = Utc::now();
        Self {
            id,
            name: input.name,
            kind: input.kind,
            group_name: input.group_name,
            host: input.host,
            port: input.port,
            username: input.username,
            default_database: input.default_database,
            password_saved: input.save_password,
            ssl_mode: input.ssl_mode,
            sort_order: 0,
            last_used_at: None,
            created_at: now,
            updated_at: now,
            direct_connection: input.direct_connection,
            replica_set: input.replica_set,
            connection_uri: input.connection_uri,
            file_path: input.file_path,
            ssh_tunnel: input.ssh_tunnel,
            proxy: input.proxy,
            ssl_ca_cert: input.ssl_ca_cert,
            ssl_client_cert: input.ssl_client_cert,
            ssl_client_key: input.ssl_client_key,
            mongo_auth_source: input.mongo_auth_source,
            mongo_read_preference: input.mongo_read_preference,
            ssh_password: input.ssh_password,
            ssh_passphrase: input.ssh_passphrase,
            proxy_password: input.proxy_password,
            ssl_client_key_password: input.ssl_client_key_password,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ConnectionState {
    Disconnected,
    Connected,
    Failed,
    Reconnecting,
}

#[derive(Debug, Clone, Copy)]
pub struct RetryConfig {
    pub max_retries: u32,
    pub base_delay_ms: u64,
    pub max_delay_ms: u64,
    pub keepalive_interval_secs: u64,
}

impl Default for RetryConfig {
    fn default() -> Self {
        Self {
            max_retries: 3,
            base_delay_ms: 500,
            max_delay_ms: 5000,
            keepalive_interval_secs: 30,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ExplorerNodeType {
    Connection,
    Database,
    Schema,
    Table,
    View,
    Procedure,
    Function,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExplorerNode {
    pub id: String,
    pub connection_id: String,
    pub name: String,
    pub node_type: ExplorerNodeType,
    pub parent_id: Option<String>,
    pub database: Option<String>,
    pub schema: Option<String>,
    pub expandable: bool,
    pub loaded: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TableRef {
    pub connection_id: String,
    pub database: Option<String>,
    pub schema: Option<String>,
    pub table: String,
    pub is_view: bool,
}

impl TableRef {
    pub fn label(&self) -> String {
        match (&self.schema, &self.database) {
            (Some(schema), _) => format!("{schema}.{}", self.table),
            (None, Some(database)) => format!("{database}.{}", self.table),
            _ => self.table.clone(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RoutineRef {
    pub connection_id: String,
    pub database: Option<String>,
    pub schema: Option<String>,
    pub name: String,
    pub is_procedure: bool,
}

impl RoutineRef {
    pub fn label(&self) -> String {
        match (&self.schema, &self.database) {
            (Some(schema), _) => format!("{schema}.{}", self.name),
            (None, Some(database)) => format!("{database}.{}", self.name),
            _ => self.name.clone(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RoutineDefinition {
    pub create_sql: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ColumnDefinition {
    pub name: String,
    pub data_type: String,
    pub nullable: bool,
    pub primary_key: bool,
    pub unique: bool,
    pub auto_increment: bool,
    pub on_update_current_timestamp: bool,
    pub default_value: Option<String>,
    pub comment: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TableDefinition {
    pub columns: Vec<ColumnDefinition>,
    pub create_sql: Option<String>,
    pub table_comment: Option<String>,
    pub engine: Option<String>,
    pub charset: Option<String>,
}

/// SHOW PROCESSLIST 结果
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProcessInfo {
    pub id: u64,
    pub user: String,
    pub host: String,
    pub db: Option<String>,
    pub command: String,
    pub time_secs: u64,
    pub state: Option<String>,
    pub info: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QueryExecution {
    pub connection_id: String,
    pub database: Option<String>,
    pub sql: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum QueryCellValue {
    Null,
    Text(String),
    /// 二进制列（BLOB/BYTEA/GEOMETRY 等）的原始字节。
    ///
    /// 不能用 `String::from_utf8_lossy` 转成文本：那会把非 UTF-8 内容替换成
    /// U+FFFD，后续导出/复制出去的数据就永久损坏了。
    Bytes(Vec<u8>),
}

impl QueryCellValue {
    pub fn as_text(&self) -> Option<&str> {
        match self {
            Self::Null => None,
            Self::Text(value) => Some(value.as_str()),
            // 二进制列不是文本，编辑/作为文本使用的地方必须显式处理
            Self::Bytes(_) => None,
        }
    }

    pub fn display_text(&self) -> std::borrow::Cow<'_, str> {
        match self {
            Self::Null => std::borrow::Cow::Borrowed("(NULL)"),
            Self::Text(value) => std::borrow::Cow::Borrowed(value.as_str()),
            Self::Bytes(bytes) => std::borrow::Cow::Owned(format!("0x{}", hex::encode(bytes))),
        }
    }

    pub fn is_null(&self) -> bool {
        matches!(self, Self::Null)
    }

    pub fn is_empty_text(&self) -> bool {
        matches!(self, Self::Text(value) if value.is_empty())
    }

    /// 是否为二进制值（结果网格里应禁止直接编辑）
    pub fn is_binary(&self) -> bool {
        matches!(self, Self::Bytes(_))
    }

    pub fn binary_bytes(&self) -> Option<&[u8]> {
        match self {
            Self::Bytes(bytes) => Some(bytes),
            _ => None,
        }
    }
}

impl Default for QueryCellValue {
    fn default() -> Self {
        Self::Null
    }
}

impl From<String> for QueryCellValue {
    fn from(value: String) -> Self {
        Self::Text(value)
    }
}

impl From<&str> for QueryCellValue {
    fn from(value: &str) -> Self {
        Self::Text(value.to_string())
    }
}

/// MongoDB BSON 类型，用于在导出/复制时保留值的真实类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MongoValue {
    ObjectId,
    DateTime,
    Timestamp,
    Decimal128,
    Binary,
    RegularExpression,
}

/// 单个结果集。一条语句可能返回多个结果集（如 MySQL 存储过程），
/// 用 `QueryResult.result_sets` 携带全部结果集，展示层逐页展开。
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct QueryResultSet {
    pub columns: Vec<String>,
    pub rows: Vec<BTreeMap<String, QueryCellValue>>,
    #[serde(default)]
    pub mongo_types: std::collections::HashMap<(usize, String), MongoValue>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QueryResult {
    pub columns: Vec<String>,
    pub rows: Vec<BTreeMap<String, QueryCellValue>>,
    pub affected_rows: Option<u64>,
    pub elapsed_ms: u128,
    pub message: Option<String>,
    /// MongoDB 单元格的真实 BSON 类型，按 (行号, 列名) 索引。
    #[serde(default)]
    pub mongo_types: std::collections::HashMap<(usize, String), MongoValue>,
    /// Shell 里 `use <db>` 生效后的目标库。执行层据此更新后续语句与标签页的库，
    /// 不能只返回一句"已切换"却继续打到旧库。
    #[serde(default)]
    pub switched_database: Option<String>,
    /// 一条语句返回的多个结果集（按顺序），仅当结果集多于一个时填充。
    #[serde(default)]
    pub result_sets: Vec<QueryResultSet>,
}

impl QueryResult {
    pub fn empty(message: impl Into<String>) -> Self {
        Self {
            columns: Vec::new(),
            rows: Vec::new(),
            affected_rows: None,
            elapsed_ms: 0,
            message: Some(message.into()),
            mongo_types: std::collections::HashMap::new(),
            switched_database: None,
            result_sets: Vec::new(),
        }
    }
}

/// 让结果列名唯一：重名列依次追加 `_2`、`_3` 后缀。
///
/// `QueryResult.rows` 以列名为 key，JOIN 查询的 `SELECT u.id, o.id` 会让两列
/// 互相覆盖、只留下后一个值。驱动在构建结果前统一调用本函数，保证行数据不丢。
pub fn unique_column_names(columns: &[String]) -> Vec<String> {
    let mut used: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut result = Vec::with_capacity(columns.len());
    for name in columns {
        if used.insert(name.clone()) {
            result.push(name.clone());
            continue;
        }
        let mut suffix = 2;
        loop {
            let candidate = format!("{name}_{suffix}");
            if used.insert(candidate.clone()) {
                result.push(candidate);
                break;
            }
            suffix += 1;
        }
    }
    result
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QueryHistoryEntry {
    pub id: String,
    pub connection_id: String,
    pub sql_text: String,
    pub executed_at: DateTime<Utc>,
}

impl QueryHistoryEntry {
    pub fn new(connection_id: impl Into<String>, sql_text: impl Into<String>) -> Self {
        Self {
            id: Uuid::new_v4().to_string(),
            connection_id: connection_id.into(),
            sql_text: sql_text.into(),
            executed_at: Utc::now(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SavedQueryEntry {
    pub id: String,
    pub connection_id: String,
    pub database: Option<String>,
    pub title: String,
    pub sql_text: String,
    pub saved_at: DateTime<Utc>,
    pub sort_order: i32,
    pub connection_name: Option<String>,
}

impl SavedQueryEntry {
    pub fn new(
        connection_id: impl Into<String>,
        database: Option<String>,
        title: impl Into<String>,
        sql_text: impl Into<String>,
    ) -> Self {
        Self {
            id: Uuid::new_v4().to_string(),
            connection_id: connection_id.into(),
            database,
            title: title.into(),
            sql_text: sql_text.into(),
            saved_at: Utc::now(),
            sort_order: 0,
            connection_name: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PendingCellChange {
    pub row_index: usize,
    pub column: String,
    pub new_value: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TableChangeSet {
    pub table: TableRef,
    pub changes: Vec<PendingCellChange>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UiStateValue {
    pub key: String,
    pub value: String,
}

#[derive(Debug, Error)]
pub enum AppError {
    #[error("{}", i18n::tr!("校验错误: {}", .0))]
    Validation(String),
    #[error("{}", i18n::tr!("连接错误: {}", .message))]
    Connection { message: String, transient: bool },
    #[error("{}", i18n::tr!("查询错误: {}", .0))]
    Query(String),
    #[error("{}", i18n::tr!("存储错误: {}", .0))]
    Storage(String),
    #[error("{}", i18n::tr!("不支持的功能: {}", .0))]
    Unsupported(String),
    #[error("{}", i18n::tr!("未找到: {}", .0))]
    NotFound(String),
}

impl AppError {
    /// 判断错误是否为临时性错误（适合重试，如连接断开、超时）
    pub fn is_transient(&self) -> bool {
        match self {
            AppError::Connection { transient, .. } => *transient,
            _ => false,
        }
    }

    /// 不可重试的连接错误（配置错误、TLS 初始化等）
    pub fn connection(message: impl Into<String>) -> Self {
        Self::Connection { message: message.into(), transient: false }
    }

    /// 可重试的临时连接错误（连接断开、超时、IO 错误等）
    pub fn transient_connection(message: impl Into<String>) -> Self {
        Self::Connection { message: message.into(), transient: true }
    }

    pub fn clone_error(&self) -> Self {
        match self {
            Self::Validation(s) => Self::Validation(s.clone()),
            Self::Connection { message, transient } => Self::Connection { message: message.clone(), transient: *transient },
            Self::Query(s) => Self::Query(s.clone()),
            Self::Storage(s) => Self::Storage(s.clone()),
            Self::Unsupported(s) => Self::Unsupported(s.clone()),
            Self::NotFound(s) => Self::NotFound(s.clone()),
        }
    }
}

pub type AppResult<T> = Result<T, AppError>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unique_column_names_keeps_every_value() {
        let columns = vec![
            "id".to_string(),
            "name".to_string(),
            "id".to_string(),
            "id_2".to_string(),
        ];
        assert_eq!(
            unique_column_names(&columns),
            vec!["id", "name", "id_2", "id_2_2"]
        );
        assert_eq!(
            unique_column_names(&["a".to_string(), "a".to_string(), "a".to_string()]),
            vec!["a", "a_2", "a_3"]
        );
        assert!(unique_column_names(&[]).is_empty());
    }

    #[test]
    fn build_profile_from_input() {
        let profile = ConnectionProfile::from_input(
            "id-1".into(),
            ConnectionProfileInput {
                name: "local".into(),
                username: "root".into(),
                ..ConnectionProfileInput::default()
            },
        );

        assert_eq!(profile.name, "local");
        assert_eq!(profile.username, "root");
        assert!(profile.password_saved);
    }

    #[test]
    fn table_ref_label_prefers_schema() {
        let table = TableRef {
            connection_id: "c".into(),
            database: Some("db1".into()),
            schema: Some("public".into()),
            table: "users".into(),
            is_view: false,
        };

        assert_eq!(table.label(), "public.users");
    }
}
