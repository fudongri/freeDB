use async_trait::async_trait;
use core_domain::{
    AppError, AppResult, ColumnDefinition, ConnectionProfile, ExplorerNode, ExplorerNodeType,
    QueryCellValue, QueryExecution, QueryResult, SslMode, TableChangeSet, TableDefinition, TableRef,
};
use driver_api::{ConnectionHandle, ConnectionProvider, DatabaseDriver, SchemaSummary, prepare_transport};
use futures_util::TryStreamExt;
use i18n::tr;
use native_tls::TlsConnector;
use std::collections::{BTreeMap, HashMap};
use std::future::Future;
use std::pin::Pin;
use std::time::Instant;
use tokio_postgres::{Client, NoTls, SimpleQueryMessage};

type BoxFuture<T> = Pin<Box<dyn Future<Output = T> + Send>>;

/// 不使用默认 domain，而是保留原始数据库主机名做 TLS SNI/证书校验；
/// 这样 SSH 隧道或代理把 TCP 目标改成 127.0.0.1 时 verify-full 仍正确。
struct PgMakeTls {
    connector: TlsConnector,
    domain: String,
}

impl<S> tokio_postgres::tls::MakeTlsConnect<S> for PgMakeTls
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + 'static,
{
    type Stream = postgres_native_tls::TlsStream<S>;
    type TlsConnect = postgres_native_tls::TlsConnector;
    type Error = native_tls::Error;

    fn make_tls_connect(&mut self, _domain: &str) -> Result<Self::TlsConnect, Self::Error> {
        Ok(postgres_native_tls::TlsConnector::new(
            self.connector.clone(),
            &self.domain,
        ))
    }
}

fn pg_tls_connector(profile: &ConnectionProfile) -> AppResult<TlsConnector> {
    let mut builder = TlsConnector::builder();
    match profile.ssl_mode {
        SslMode::Disable => {
            return Err(AppError::connection(tr!("SSL 已禁用")));
        }
        SslMode::Prefer | SslMode::Require => {
            builder
                .danger_accept_invalid_certs(true)
                .danger_accept_invalid_hostnames(true);
        }
        SslMode::VerifyCa => {
            builder.danger_accept_invalid_hostnames(true);
        }
        SslMode::VerifyFull => {}
    }
    if let Some(ca) = profile.ssl_ca_cert.as_deref().filter(|value| !value.trim().is_empty()) {
        let bytes = std::fs::read(ca)
            .map_err(|error| AppError::connection(tr!("读取 CA 证书失败: {}", error)))?;
        let cert = native_tls::Certificate::from_pem(&bytes)
            .map_err(|error| AppError::connection(tr!("解析 CA 证书失败: {}", error)))?;
        builder.add_root_certificate(cert);
    }
    if let Some(identity) = load_pg_identity(profile)? {
        builder.identity(identity);
    }
    builder
        .build()
        .map_err(|error| AppError::connection(tr!("TLS 初始化失败: {}", error)))
}

fn load_pg_identity(profile: &ConnectionProfile) -> AppResult<Option<native_tls::Identity>> {
    let Some(cert_path) = profile.ssl_client_cert.as_deref().filter(|value| !value.trim().is_empty()) else {
        return Ok(None);
    };
    let Some(key_path) = profile.ssl_client_key.as_deref().filter(|value| !value.trim().is_empty()) else {
        return Err(AppError::connection(tr!(
            "PostgreSQL 客户端证书需要同时提供 PEM 证书和私钥路径"
        )));
    };
    let cert_pem = std::fs::read(cert_path)
        .map_err(|error| AppError::connection(tr!("读取 TLS 客户端证书失败: {}", error)))?;
    let key_pem = std::fs::read(key_path)
        .map_err(|error| AppError::connection(tr!("读取 TLS 客户端私钥失败: {}", error)))?;
    if profile
        .ssl_client_key_password
        .as_deref()
        .is_some_and(|value| !value.is_empty())
    {
        return Err(AppError::connection(tr!(
            "当前 PostgreSQL TLS 实现不支持加密的客户端私钥，请使用未加密 PEM 私钥"
        )));
    }
    let identity = native_tls::Identity::from_pkcs8(&cert_pem, &key_pem)
        .map_err(|error| AppError::connection(tr!("加载客户端证书失败: {}", error)))?;
    Ok(Some(identity))
}

fn pg_config(
    profile: &ConnectionProfile,
    password: &str,
    database: &str,
    host: &str,
    port: u16,
) -> tokio_postgres::Config {
    let mut config = tokio_postgres::Config::new();
    config.host(host);
    config.port(port);
    config.user(&profile.username);
    config.password(password);
    config.dbname(database);
    config.application_name("freedb");
    config
}

#[derive(Clone, Default)]
pub struct PostgresDriver;

#[async_trait]
impl ConnectionProvider for PostgresDriver {
    async fn connect(
        &self,
        profile: &ConnectionProfile,
        password: &str,
        _database: Option<&str>,
    ) -> AppResult<ConnectionHandle> {
        let db = profile.default_database.as_deref().unwrap_or("postgres");
        let transport = prepare_transport(profile).await?;
        // 逐字段构造连接配置：密码/用户名里出现空格、单引号或 `=` 时，
        // 手工拼接的连接串会连错主机甚至被注入额外参数。
        let config = pg_config(profile, password, db, &transport.host, transport.port);
        let (client, connection) = match profile.ssl_mode {
            SslMode::Disable => {
                let (c, conn) = config.connect(NoTls).await.map_err(map_pg_error)?;
                let h: BoxFuture<()> = Box::pin(async move { let _ = conn.await; });
                (c, tokio::spawn(h))
            }
            SslMode::Prefer => {
                let tls = pg_tls_connector(profile)?;
                let make = PgMakeTls {
                    connector: tls,
                    domain: profile.host.clone(),
                };
                match config.connect(make).await {
                    Ok((c, conn)) => {
                        let h: BoxFuture<()> = Box::pin(async move { let _ = conn.await; });
                        (c, tokio::spawn(h))
                    }
                    Err(e) => {
                        let msg = e.to_string().to_ascii_lowercase();
                        if msg.contains("tls") || msg.contains("ssl") {
                            let (c, conn) = config.connect(NoTls).await.map_err(map_pg_error)?;
                            let h: BoxFuture<()> = Box::pin(async move { let _ = conn.await; });
                            (c, tokio::spawn(h))
                        } else {
                            return Err(map_pg_error(e));
                        }
                    }
                }
            }
            SslMode::Require | SslMode::VerifyCa | SslMode::VerifyFull => {
                let tls = pg_tls_connector(profile)?;
                let make = PgMakeTls {
                    connector: tls,
                    domain: profile.host.clone(),
                };
                let (c, conn) = config.connect(make).await.map_err(map_pg_error)?;
                let h: BoxFuture<()> = Box::pin(async move { let _ = conn.await; });
                (c, tokio::spawn(h))
            }
        };
        Ok(ConnectionHandle::Postgres {
            client,
            connection,
            database: db.to_string(),
            transport: transport.guard,
        })
    }

    async fn ping(&self, handle: &mut ConnectionHandle) -> AppResult<()> {
        match handle {
            ConnectionHandle::Postgres { client, .. } => {
                client
                    .simple_query("SELECT 1")
                    .await
                    .map_err(map_pg_error)?;
                Ok(())
            }
            _ => Err(AppError::Validation(tr!("连接句柄类型不匹配（需要 PostgreSQL）").to_string())),
        }
    }
}

#[async_trait]
impl DatabaseDriver for PostgresDriver {
    async fn test_connection(
        &self,
        profile: &ConnectionProfile,
        password: &str,
    ) -> AppResult<()> {
        let mut handle = self.connect(profile, password, None).await?;
        self.ping(&mut handle).await
    }

    async fn list_roots(
        &self,
        handle: &mut ConnectionHandle,
        connection_id: &str,
    ) -> AppResult<Vec<ExplorerNode>> {
        let client = pg_client(handle)?;
        let rows = client
            .query(
                "SELECT datname FROM pg_database WHERE datistemplate = false ORDER BY datname",
                &[],
            )
            .await
            .map_err(map_pg_error)?;
        Ok(rows
            .into_iter()
            .map(|row| {
                let db: String = row.get(0);
                ExplorerNode {
                    id: format!("pg-db:{connection_id}:{db}"),
                    connection_id: connection_id.to_string(),
                    name: db.clone(),
                    node_type: ExplorerNodeType::Database,
                    parent_id: None,
                    database: Some(db),
                    schema: None,
                    expandable: true,
                    loaded: false,
                }
            })
            .collect())
    }

    async fn list_children(
        &self,
        handle: &mut ConnectionHandle,
        connection_id: &str,
        parent: &ExplorerNode,
    ) -> AppResult<Vec<ExplorerNode>> {
        if matches!(parent.node_type, ExplorerNodeType::Connection) {
            return self.list_roots(handle, connection_id).await;
        }
        match parent.node_type {
            ExplorerNodeType::Database => {
                let db = parent
                    .database
                    .clone()
                    .ok_or_else(|| AppError::Validation(tr!("缺少数据库").to_string()))?;
                ensure_database(handle, Some(&db))?;
                let client = pg_client(handle)?;
                let rows = client
                    .query(
                        "SELECT schema_name FROM information_schema.schemata WHERE schema_name NOT IN ('information_schema', 'pg_catalog') ORDER BY schema_name",
                        &[],
                    )
                    .await
                    .map_err(map_pg_error)?;
                Ok(rows
                    .into_iter()
                    .map(|row| {
                        let schema: String = row.get(0);
                        ExplorerNode {
                            id: format!("pg-schema:{connection_id}:{db}:{schema}"),
                            connection_id: connection_id.to_string(),
                            name: schema.clone(),
                            node_type: ExplorerNodeType::Schema,
                            parent_id: Some(parent.id.clone()),
                            database: Some(db.clone()),
                            schema: Some(schema),
                            expandable: true,
                            loaded: false,
                        }
                    })
                    .collect())
            }
            ExplorerNodeType::Schema => {
                let db = parent
                    .database
                    .clone()
                    .ok_or_else(|| AppError::Validation(tr!("缺少数据库").to_string()))?;
                let schema = parent
                    .schema
                    .clone()
                    .ok_or_else(|| AppError::Validation(tr!("缺少 schema").to_string()))?;
                let client = pg_client(handle)?;
                let rows = client
                    .query(
                        "SELECT table_name, table_type FROM information_schema.tables WHERE table_schema = $1 ORDER BY table_name",
                        &[&schema],
                    )
                    .await
                    .map_err(map_pg_error)?;
                let mut nodes: Vec<ExplorerNode> = rows
                    .into_iter()
                    .map(|row| {
                        let name: String = row.get(0);
                        let kind: String = row.get(1);
                        let is_view = kind.eq_ignore_ascii_case("VIEW");
                        ExplorerNode {
                            id: format!("pg-table:{connection_id}:{db}:{schema}:{name}"),
                            connection_id: connection_id.to_string(),
                            name: name.clone(),
                            node_type: if is_view {
                                ExplorerNodeType::View
                            } else {
                                ExplorerNodeType::Table
                            },
                            parent_id: Some(parent.id.clone()),
                            database: Some(db.clone()),
                            schema: Some(schema.clone()),
                            expandable: false,
                            loaded: true,
                        }
                    })
                    .collect();
                // 查询存储过程和函数
                let routine_rows = client
                    .query(
                        "SELECT routine_name, routine_type FROM information_schema.routines WHERE routine_schema = $1 ORDER BY routine_name",
                        &[&schema],
                    )
                    .await
                    .map_err(map_pg_error)?;
                for row in routine_rows {
                    let name: String = row.get(0);
                    let kind: String = row.get(1);
                    let is_proc = kind.eq_ignore_ascii_case("PROCEDURE");
                    nodes.push(ExplorerNode {
                        id: format!("pg-routine:{connection_id}:{db}:{schema}:{name}:{kind}"),
                        connection_id: connection_id.to_string(),
                        name,
                        node_type: if is_proc {
                            ExplorerNodeType::Procedure
                        } else {
                            ExplorerNodeType::Function
                        },
                        parent_id: Some(parent.id.clone()),
                        database: Some(db.clone()),
                        schema: Some(schema.clone()),
                        expandable: false,
                        loaded: true,
                    });
                }
                Ok(nodes)
            }
            _ => Ok(Vec::new()),
        }
    }

    async fn load_table_definition(
        &self,
        handle: &mut ConnectionHandle,
        table: &TableRef,
    ) -> AppResult<TableDefinition> {
        ensure_database(handle, table.database.as_deref())?;
        let schema = table.schema.clone().unwrap_or_else(|| "public".into());
        let client = pg_client(handle)?;
        // 加载表注释
        let table_comment = client
            .query_one(
                "SELECT obj_description(('\"' || $1 || '\".\"' || $2 || '\"')::regclass, 'pg_class')",
                &[&schema, &table.table],
            )
            .await
            .ok()
            .and_then(|row| row.get::<_, Option<String>>(0))
            .filter(|s| !s.is_empty());
        let rows = client
            .query(
                "SELECT c.column_name, c.data_type, c.is_nullable,
                        EXISTS (SELECT 1 FROM information_schema.table_constraints tc JOIN information_schema.key_column_usage kcu ON tc.constraint_name = kcu.constraint_name AND tc.table_schema = kcu.table_schema WHERE tc.table_schema = c.table_schema AND tc.table_name = c.table_name AND tc.constraint_type = 'PRIMARY KEY' AND kcu.column_name = c.column_name) AS is_primary,
                        EXISTS (SELECT 1 FROM information_schema.table_constraints tc JOIN information_schema.key_column_usage kcu ON tc.constraint_name = kcu.constraint_name AND tc.table_schema = kcu.table_schema WHERE tc.table_schema = c.table_schema AND tc.table_name = c.table_name AND tc.constraint_type = 'UNIQUE' AND kcu.column_name = c.column_name) AS is_unique,
                        c.column_default,
                        col_description((c.table_schema||'.'||c.table_name)::regclass::oid, c.ordinal_position::int) AS col_comment
                 FROM information_schema.columns c WHERE c.table_schema = $1 AND c.table_name = $2 ORDER BY c.ordinal_position",
                &[&schema, &table.table],
            )
            .await
            .map_err(map_pg_error)?;
        // 表不存在时 information_schema.columns 返回空，仍会走到这里。
        // 校验表存在性，避免把用户 SQL 里随意输入的表名缓存进智能提示。
        if rows.is_empty() {
            let exists = client
                .query_opt(
                    "SELECT 1 FROM information_schema.tables WHERE table_schema = $1 AND table_name = $2",
                    &[&schema, &table.table],
                )
                .await
                .map_err(map_pg_error)?;
            if exists.is_none() {
                return Err(AppError::NotFound(format!("table {} not found", table.table)));
            }
        }
        let columns = rows
            .into_iter()
            .map(|row| {
                let default_val: Option<String> =
                    row.try_get::<_, String>(5).ok().filter(|v| !v.is_empty());
                let is_auto = default_val
                    .as_deref()
                    .map(|d| d.starts_with("nextval("))
                    .unwrap_or(false);
                ColumnDefinition {
                    name: row.get(0),
                    data_type: row.get(1),
                    nullable: row.get::<_, String>(2).eq_ignore_ascii_case("YES"),
                    primary_key: row.get(3),
                    unique: row.get(4),
                    auto_increment: is_auto,
                    on_update_current_timestamp: false,
                    default_value: default_val,
                    comment: row.try_get::<_, String>(6).ok().filter(|v| !v.is_empty()),
                }
            })
            .collect::<Vec<_>>();
        let create_sql = if table.is_view {
            client
                .query_one(
                    "SELECT pg_get_viewdef($1::regclass, true)",
                    &[&format!("{schema}.{}", table.table)],
                )
                .await
                .ok()
                .map(|row| row.get::<_, String>(0))
        } else {
            let table_name = &table.table;
            let cols = columns.clone();
            let mut lines = Vec::new();
            let mut pk_cols = Vec::new();
            for col in &cols {
                let mut parts = vec![format!("    {} {}", quote_pg(&col.name), col.data_type)];
                if !col.nullable {
                    parts.push("NOT NULL".into());
                }
                if let Some(ref def) = col.default_value {
                    parts.push(format!("DEFAULT {}", def));
                }
                lines.push(parts.join(" "));
                if col.primary_key {
                    pk_cols.push(quote_pg(&col.name));
                }
            }
            if !pk_cols.is_empty() {
                lines.push(format!("    PRIMARY KEY ({})", pk_cols.join(", ")));
            }
            let mut ddl = format!(
                "CREATE TABLE {}.{} (\n{}\n);",
                quote_pg(&schema),
                quote_pg(table_name),
                lines.join(",\n")
            );
            for col in &cols {
                if let Some(ref comment) = col.comment {
                    ddl.push_str(&format!(
                        "\nCOMMENT ON COLUMN {}.{}.{} IS '{}';",
                        quote_pg(&schema),
                        quote_pg(table_name),
                        quote_pg(&col.name),
                        comment.replace('\'', "''")
                    ));
                }
            }
            // 查询索引（排除 PRIMARY KEY，已在 CREATE TABLE 中体现）
            if let Ok(idx_rows) = client
                .query(
                    "SELECT indexname, indexdef FROM pg_indexes WHERE schemaname = $1 AND tablename = $2 AND indexname NOT LIKE '%_pkey'",
                    &[&schema, &table.table],
                )
                .await
            {
                for row in &idx_rows {
                    let indexdef: String = row.get(1);
                    ddl.push_str(&format!("\n{};", indexdef));
                }
            }
            Some(ddl)
        };
        Ok(TableDefinition { columns, create_sql, table_comment, engine: None, charset: None })
    }

    async fn load_routine_definition(
        &self,
        handle: &mut ConnectionHandle,
        routine: &core_domain::RoutineRef,
    ) -> AppResult<core_domain::RoutineDefinition> {
        ensure_database(handle, routine.database.as_deref())?;
        let schema = routine.schema.clone().unwrap_or_else(|| "public".into());
        let client = pg_client(handle)?;
        let create_sql = client
            .query_opt(
                "SELECT pg_get_functiondef(p.oid) FROM pg_proc p JOIN pg_namespace n ON p.pronamespace = n.oid WHERE n.nspname = $1 AND p.proname = $2 LIMIT 1",
                &[&schema, &routine.name],
            )
            .await
            .map_err(map_pg_error)?
            .and_then(|row| row.get::<_, Option<String>>(0));
        Ok(core_domain::RoutineDefinition { create_sql })
    }

    async fn preview_table(
        &self,
        handle: &mut ConnectionHandle,
        table: &TableRef,
        limit: u32,
    ) -> AppResult<QueryResult> {
        ensure_database(handle, table.database.as_deref())?;
        let schema = table.schema.clone().unwrap_or_else(|| "public".into());
        let sql = format!(
            "SELECT * FROM {}.{} LIMIT {}",
            quote_pg(&schema),
            quote_pg(&table.table),
            limit
        );
        let client = pg_client(handle)?;
        simple_query(client, &sql).await
    }

    async fn execute_sql(
        &self,
        handle: &mut ConnectionHandle,
        execution: QueryExecution,
    ) -> AppResult<QueryResult> {
        ensure_database(handle, execution.database.as_deref())?;
        match handle {
            ConnectionHandle::Postgres { client, .. } => {
                simple_query(client, execution.sql.trim()).await
            }
            _ => Err(AppError::Validation(tr!("连接句柄类型不匹配（需要 PostgreSQL）").to_string())),
        }
    }

    async fn apply_table_changes(
        &self,
        _handle: &mut ConnectionHandle,
        _changes: TableChangeSet,
    ) -> AppResult<QueryResult> {
        Err(AppError::Unsupported(
            tr!("PostgreSQL 表格编辑将在后续迭代中补全").to_string(),
        ))
    }

    async fn create_database(
        &self,
        handle: &mut ConnectionHandle,
        name: &str,
        charset: Option<&str>,
        collation: Option<&str>,
    ) -> AppResult<()> {
        let client = pg_client(handle)?;
        let mut sql = format!("CREATE DATABASE {}", quote_pg(name));
        if let Some(cs) = charset {
            if !cs.is_empty() {
                sql.push_str(&format!(" ENCODING '{}'", cs));
            }
        }
        if let Some(col) = collation {
            if !col.is_empty() {
                sql.push_str(&format!(" LC_COLLATE '{}'", col));
            }
        }
        client.simple_query(&sql).await.map_err(map_pg_error)?;
        Ok(())
    }

    async fn rename_database(
        &self,
        handle: &mut ConnectionHandle,
        old_name: &str,
        new_name: &str,
    ) -> AppResult<()> {
        let client = pg_client(handle)?;
        client
            .simple_query(&format!(
                "ALTER DATABASE {} RENAME TO {}",
                quote_pg(old_name),
                quote_pg(new_name)
            ))
            .await
            .map_err(map_pg_error)?;
        Ok(())
    }

    async fn drop_database(
        &self,
        handle: &mut ConnectionHandle,
        name: &str,
    ) -> AppResult<()> {
        let client = pg_client(handle)?;
        client
            .simple_query(&format!(
                "SELECT pg_terminate_backend(pid) FROM pg_stat_activity WHERE datname = '{}' AND pid != pg_backend_pid()",
                name.replace('\'', "''")
            ))
            .await
            .map_err(map_pg_error)?;
        client
            .simple_query(&format!("DROP DATABASE IF EXISTS {}", quote_pg(name)))
            .await
            .map_err(map_pg_error)?;
        Ok(())
    }

    async fn create_schema(
        &self,
        handle: &mut ConnectionHandle,
        database: &str,
        name: &str,
    ) -> AppResult<()> {
        ensure_database(handle, Some(database))?;
        let client = pg_client(handle)?;
        client
            .simple_query(&format!(
                "CREATE SCHEMA IF NOT EXISTS {}",
                quote_pg(name)
            ))
            .await
            .map_err(map_pg_error)?;
        Ok(())
    }

    async fn rename_schema(
        &self,
        handle: &mut ConnectionHandle,
        database: &str,
        old_name: &str,
        new_name: &str,
    ) -> AppResult<()> {
        ensure_database(handle, Some(database))?;
        let client = pg_client(handle)?;
        client
            .simple_query(&format!(
                "ALTER SCHEMA {} RENAME TO {}",
                quote_pg(old_name),
                quote_pg(new_name)
            ))
            .await
            .map_err(map_pg_error)?;
        Ok(())
    }

    async fn drop_schema(
        &self,
        handle: &mut ConnectionHandle,
        database: &str,
        name: &str,
    ) -> AppResult<()> {
        ensure_database(handle, Some(database))?;
        let client = pg_client(handle)?;
        client
            .simple_query(&format!(
                "DROP SCHEMA IF EXISTS {} CASCADE",
                quote_pg(name)
            ))
            .await
            .map_err(map_pg_error)?;
        Ok(())
    }

    async fn rename_table(
        &self,
        handle: &mut ConnectionHandle,
        database: &str,
        schema: Option<&str>,
        old_name: &str,
        new_name: &str,
    ) -> AppResult<()> {
        ensure_database(handle, Some(database))?;
        let client = pg_client(handle)?;
        let qualified = match schema {
            Some(s) => format!(
                "ALTER TABLE {}.{} RENAME TO {}",
                quote_pg(s),
                quote_pg(old_name),
                quote_pg(new_name)
            ),
            None => format!(
                "ALTER TABLE {} RENAME TO {}",
                quote_pg(old_name),
                quote_pg(new_name)
            ),
        };
        client.simple_query(&qualified).await.map_err(map_pg_error)?;
        Ok(())
    }

    async fn dump_table_all_data(
        &self,
        handle: &mut ConnectionHandle,
        table: &core_domain::TableRef,
    ) -> AppResult<QueryResult> {
        ensure_database(handle, table.database.as_deref())?;
        let schema = table.schema.clone().unwrap_or_else(|| "public".into());
        let sql = format!(
            "SELECT * FROM {}.{}",
            quote_pg(&schema),
            quote_pg(&table.table)
        );
        let client = pg_client(handle)?;
        simple_query(client, &sql).await
    }

    async fn load_tables_summary(
        &self,
        handle: &mut ConnectionHandle,
        database: &str,
        schema: Option<&str>,
    ) -> AppResult<Vec<driver_api::TableSummary>> {
        ensure_database(handle, Some(database))?;
        let client = pg_client(handle)?;
        let schema_name = schema.unwrap_or("public");

        // 主查询：表信息 + 大小
        let sql = format!(
            "SELECT c.relname, \
                    CASE c.relkind WHEN 'r' THEN 'TABLE' WHEN 'v' THEN 'VIEW' WHEN 'm' THEN 'MATERIALIZED VIEW' END, \
                    COALESCE(s.n_live_tup, 0), \
                    pg_total_relation_size(c.oid), \
                    pg_relation_size(c.oid), \
                    pg_indexes_size(c.oid), \
                    obj_description(c.oid) \
             FROM pg_class c \
             JOIN pg_namespace n ON n.oid = c.relnamespace \
             LEFT JOIN pg_stat_user_tables s ON s.relid = c.oid \
             WHERE n.nspname = '{}' \
               AND c.relkind IN ('r','v','m') \
             ORDER BY c.relname",
            schema_name.replace('\'', "''"),
        );
        let pg_rows = client.simple_query(&sql).await.map_err(map_pg_error)?;
        let mut summaries = Vec::new();
        for msg in &pg_rows {
            if let SimpleQueryMessage::Row(row) = msg {
                let name = row.get(0).unwrap_or_default().to_string();
                let table_type = row.get(1).unwrap_or("TABLE").to_string();
                let row_count = row.get(2).and_then(|v| v.parse::<i64>().ok());
                let total_size = row.get(3).and_then(|v| v.parse::<i64>().ok());
                let data_size = row.get(4).and_then(|v| v.parse::<i64>().ok());
                let index_size = row.get(5).and_then(|v| v.parse::<i64>().ok());
                let comment = row.get(6).map(|s| s.to_string());
                summaries.push(driver_api::TableSummary {
                    name,
                    table_type,
                    row_count,
                    total_size,
                    data_size,
                    index_size,
                    engine: None,
                    collation: None,
                    primary_keys: Vec::new(),
                    comment,
                    create_time: None,
                });
            }
        }

        // 主键查询
        let pk_sql = format!(
            "SELECT tc.table_name, kcu.column_name \
             FROM information_schema.table_constraints tc \
             JOIN information_schema.key_column_usage kcu \
               ON tc.constraint_name = kcu.constraint_name AND tc.table_schema = kcu.table_schema \
             WHERE tc.constraint_type = 'PRIMARY KEY' AND tc.table_schema = '{}' \
             ORDER BY kcu.ordinal_position",
            schema_name.replace('\'', "''"),
        );
        let pk_rows = client.simple_query(&pk_sql).await.map_err(map_pg_error)?;
        let mut pk_map: std::collections::HashMap<String, Vec<String>> = std::collections::HashMap::new();
        for msg in &pk_rows {
            if let SimpleQueryMessage::Row(row) = msg {
                let tbl = row.get(0).unwrap_or_default().to_string();
                let col = row.get(1).unwrap_or_default().to_string();
                pk_map.entry(tbl).or_default().push(col);
            }
        }
        for s in &mut summaries {
            if let Some(pks) = pk_map.remove(&s.name) {
                s.primary_keys = pks;
            }
        }

        Ok(summaries)
    }

    async fn load_routines_summary(
        &self,
        handle: &mut ConnectionHandle,
        database: &str,
        schema: Option<&str>,
    ) -> AppResult<Vec<driver_api::TableSummary>> {
        ensure_database(handle, Some(database))?;
        let client = pg_client(handle)?;
        let schema_name = schema.unwrap_or("public");

        let sql = format!(
            "SELECT routine_name, routine_type \
             FROM information_schema.routines \
             WHERE routine_schema = '{}' \
             ORDER BY routine_name",
            schema_name.replace('\'', "''"),
        );
        let pg_rows = client.simple_query(&sql).await.map_err(map_pg_error)?;
        let mut summaries = Vec::new();
        for msg in &pg_rows {
            if let SimpleQueryMessage::Row(row) = msg {
                let name = row.get(0).unwrap_or_default().to_string();
                let routine_type = match row.get(1).unwrap_or("FUNCTION") {
                    "PROCEDURE" => "PROCEDURE",
                    _ => "FUNCTION",
                };
                summaries.push(driver_api::TableSummary {
                    name,
                    table_type: routine_type.to_string(),
                    row_count: None,
                    total_size: None,
                    data_size: None,
                    index_size: None,
                    engine: None,
                    collation: None,
                    primary_keys: Vec::new(),
                    comment: None,
                    create_time: None,
                });
            }
        }
        Ok(summaries)
    }

    async fn load_schemas_summary(
        &self,
        handle: &mut ConnectionHandle,
        database: &str,
    ) -> AppResult<Vec<SchemaSummary>> {
        ensure_database(handle, Some(database))?;
        let client = pg_client(handle)?;
        let rows = client
            .query(
                "SELECT n.nspname, pg_catalog.pg_get_userbyid(n.nspowner), \
                        COUNT(c.oid) \
                 FROM pg_catalog.pg_namespace n \
                 LEFT JOIN pg_catalog.pg_class c \
                   ON c.relnamespace = n.oid AND c.relkind IN ('r','v','m') \
                 WHERE n.nspname NOT IN ('information_schema', 'pg_catalog', 'pg_toast') \
                   AND n.nspname !~ '^pg_toast_' \
                   AND n.nspname !~ '^pg_temp_' \
                 GROUP BY n.nspname, n.nspowner \
                 ORDER BY n.nspname",
                &[],
            )
            .await
            .map_err(map_pg_error)?;
        Ok(rows
            .into_iter()
            .map(|row| {
                let name: String = row.get(0);
                let owner: Option<String> = row.get(1);
                let table_count: i64 = row.get(2);
                SchemaSummary { name, owner, table_count }
            })
            .collect())
    }
}

// ── helpers ──

/// PostgreSQL 连接绑定到固定数据库；调用方请求其他库时必须显式报错，
/// 否则语句会静默落到默认库的同名对象上（用户以为在操作另一个库）。
fn ensure_database(handle: &ConnectionHandle, requested: Option<&str>) -> AppResult<()> {
    // 空字符串与未指定等价，避免把空库名当成跨库请求。
    let Some(requested) = requested.filter(|database| !database.is_empty()) else {
        return Ok(());
    };
    let ConnectionHandle::Postgres { database, .. } = handle else {
        return Ok(());
    };
    if database_allows(database, Some(requested)) {
        return Ok(());
    }
    Err(AppError::Validation(tr!(
        "当前连接绑定数据库 {}，不能操作数据库 {}",
        database,
        requested
    )))
}

fn pg_client(handle: &ConnectionHandle) -> AppResult<&Client> {
    match handle {
        ConnectionHandle::Postgres { client, .. } => Ok(client),
        _ => Err(AppError::Validation(tr!("连接句柄类型不匹配（需要 PostgreSQL）").to_string())),
    }
}

async fn simple_query(client: &Client, sql: &str) -> AppResult<QueryResult> {
    let start = Instant::now();
    // 流式逐条消费结果，避免一次性分配整个结果集。
    let stream = client.simple_query_raw(sql).await.map_err(map_pg_error)?;
    // SimpleQueryStream 不是 Unpin，需要在栈上固定后才能调用 try_next。
    futures_util::pin_mut!(stream);
    let mut result_sets: Vec<core_domain::QueryResultSet> = Vec::new();
    let mut current_columns: Vec<String> = Vec::new();
    let mut current_rows: Vec<BTreeMap<String, QueryCellValue>> = Vec::new();
    let mut in_row_set = false;
    let mut affected_rows = None;
    let mut message = None;
    while let Some(item) = stream.try_next().await.map_err(map_pg_error)? {
        match item {
            SimpleQueryMessage::RowDescription(cols) => {
                if in_row_set {
                    result_sets.push(core_domain::QueryResultSet {
                        columns: std::mem::take(&mut current_columns),
                        rows: std::mem::take(&mut current_rows),
                        mongo_types: std::collections::HashMap::new(),
                    });
                }
                let raw: Vec<String> = cols.iter().map(|c| c.name().to_string()).collect();
                current_columns = core_domain::unique_column_names(&raw);
                current_rows.clear();
                in_row_set = true;
            }
            SimpleQueryMessage::Row(row) => {
                let mut mapped = BTreeMap::new();
                for (i, col) in current_columns.iter().enumerate() {
                    mapped.insert(col.clone(), pg_cell(row.get(i)));
                }
                current_rows.push(mapped);
            }
            SimpleQueryMessage::CommandComplete(n) => {
                if in_row_set {
                    result_sets.push(core_domain::QueryResultSet {
                        columns: std::mem::take(&mut current_columns),
                        rows: std::mem::take(&mut current_rows),
                        mongo_types: std::collections::HashMap::new(),
                    });
                    in_row_set = false;
                }
                affected_rows = Some(n);
                message = Some(tr!("语句执行成功").to_string());
            }
            _ => {}
        }
    }
    if in_row_set {
        result_sets.push(core_domain::QueryResultSet {
            columns: current_columns,
            rows: current_rows,
            mongo_types: std::collections::HashMap::new(),
        });
    }
    let multiple = result_sets.len() > 1;
    let (columns, rows, extra_sets) = if multiple {
        let last = result_sets.last().expect("result_sets is not empty");
        (last.columns.clone(), last.rows.clone(), result_sets)
    } else {
        let set = result_sets.pop().unwrap_or_default();
        (set.columns, set.rows, Vec::new())
    };
    Ok(QueryResult {
        columns,
        rows,
        affected_rows,
        elapsed_ms: start.elapsed().as_millis(),
        message,
        mongo_types: std::collections::HashMap::new(),
        switched_database: None,
        result_sets: extra_sets,
    })
}

fn pg_cell(value: Option<&str>) -> QueryCellValue {
    match value {
        Some(t) => QueryCellValue::Text(t.to_string()),
        None => QueryCellValue::Null,
    }
}

fn quote_pg(s: &str) -> String {
    format!("\"{}\"", s.replace('"', "\"\""))
}

fn map_pg_error(e: tokio_postgres::Error) -> AppError {
    if let Some(db_err) = e.as_db_error() {
        let mut msg = format!("{}: {}", db_err.severity(), db_err.message());
        if let Some(detail) = db_err.detail() {
            msg.push_str(&format!("\n{}: {}", tr!("详细"), detail));
        }
        if let Some(hint) = db_err.hint() {
            msg.push_str(&format!("\n{}: {}", tr!("提示"), hint));
        }
        if let Some(position) = db_err.position() {
            msg.push_str(&format!("\n{}: {:?}", tr!("位置"), position));
        }
        AppError::Query(msg)
    } else {
        AppError::transient_connection(e.to_string())
    }
}

/// 连接绑定的数据库是否允许服务请求的数据库。`None` 表示调用方未指定，
/// 沿用连接自身绑定的库。
fn database_allows(bound: &str, requested: Option<&str>) -> bool {
    requested.is_none_or(|requested| requested == bound)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn database_binding_allows_only_bound_database() {
        assert!(database_allows("app", None), "未指定数据库时应沿用绑定库");
        assert!(database_allows("app", Some("app")));
        assert!(!database_allows("app", Some("other")), "跨库请求必须被拒绝");
    }
}
