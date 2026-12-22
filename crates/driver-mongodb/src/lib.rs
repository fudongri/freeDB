use async_trait::async_trait;
use core_domain::{
    AppError, AppResult, ColumnDefinition, ConnectionProfile, ExplorerNode, ExplorerNodeType,
    QueryCellValue, QueryExecution, QueryResult, SslMode, TableChangeSet, TableDefinition, TableRef,
};
use driver_api::{ConnectionHandle, ConnectionProvider, DatabaseDriver, prepare_transport};
use futures::stream::TryStreamExt;
use i18n::tr;
use mongodb::bson::{doc, Bson, Document};
use mongodb::options::{ClientOptions, FindOptions, ListCollectionsOptions, ReadPreference, SelectionCriteria, ServerAddress, Tls, TlsOptions};
use mongodb::{Client, IndexModel};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::time::Instant;

#[derive(Clone, Default)]
pub struct MongoDbDriver;

#[async_trait]
impl ConnectionProvider for MongoDbDriver {
    async fn connect(
        &self,
        profile: &ConnectionProfile,
        password: &str,
        database: Option<&str>,
    ) -> AppResult<ConnectionHandle> {
        let transport = prepare_transport(profile).await?;
        let tunneled = transport.host != profile.host;
        let auth_db = profile
            .mongo_auth_source
            .as_deref()
            .filter(|value| !value.is_empty())
            .or(profile.default_database.as_deref())
            .unwrap_or("admin");
        let uri = if let Some(ref custom_uri) = profile.connection_uri {
            custom_uri.clone()
        } else {
            let base = if password.is_empty() {
                format!("mongodb://{}:{}/", transport.host, transport.port)
            } else {
                format!(
                    "mongodb://{}:{}@{}:{}/",
                    urlencoding::encode(&profile.username),
                    urlencoding::encode(password),
                    transport.host,
                    transport.port,
                )
            };
            let mut params = vec![format!("authSource={auth_db}")];
            if let Some(ref rs) = profile.replica_set {
                if !rs.is_empty() {
                    params.push(format!("replicaSet={}", rs));
                }
            }
            format!("{}?{}", base, params.join("&"))
        };
        let mut options = ClientOptions::parse(&uri)
            .await
            .map_err(map_mongo_error)?;
        if tunneled {
            // 自定义 URI 里的 hosts 可能是 SRV/多节点；隧道只转发到配置里的目标主机。
            options.hosts = vec![ServerAddress::Tcp {
                host: transport.host.clone(),
                port: Some(transport.port),
            }];
        }
        if let Some(source) = profile
            .mongo_auth_source
            .as_deref()
            .filter(|value| !value.is_empty())
        {
            if let Some(credential) = options.credential.as_mut() {
                credential.source = Some(source.to_string());
            }
        }
        options.direct_connection = Some(profile.direct_connection);
        if let Some(preference) = profile
            .mongo_read_preference
            .as_deref()
            .and_then(parse_read_preference)
        {
            options.selection_criteria = Some(SelectionCriteria::ReadPreference(preference));
        }
        let tls_ca = profile.ssl_ca_cert.as_deref().filter(|value| !value.trim().is_empty()).map(std::path::PathBuf::from);
        let tls_cert = profile.ssl_client_cert.as_deref().filter(|value| !value.trim().is_empty()).map(std::path::PathBuf::from);
        match profile.ssl_mode {
            SslMode::Disable => options.tls = Some(Tls::Disabled),
            SslMode::Prefer => {}
            SslMode::Require => {
                let mut tls = TlsOptions::default();
                tls.allow_invalid_certificates = Some(true);
                tls.ca_file_path = tls_ca;
                tls.cert_key_file_path = tls_cert;
                options.tls = Some(Tls::Enabled(tls));
            }
            SslMode::VerifyCa | SslMode::VerifyFull => {
                if tunneled {
                    return Err(AppError::connection(tr!(
                        "MongoDB 经 SSH/代理连接时无法覆盖 TLS 主机名校验，请关闭隧道/代理或把 TLS 模式设为“必须”"
                    )));
                }
                let mut tls = TlsOptions::default();
                tls.allow_invalid_certificates = Some(false);
                tls.ca_file_path = tls_ca;
                tls.cert_key_file_path = tls_cert;
                options.tls = Some(Tls::Enabled(tls));
            }
        }
        let client = Client::with_options(options).map_err(map_mongo_error)?;
        Ok(ConnectionHandle::MongoDb {
            client,
            database: database
                .map(|s| s.to_string())
                .or_else(|| profile.default_database.clone()),
            transport: transport.guard,
        })
    }

    async fn ping(&self, handle: &mut ConnectionHandle) -> AppResult<()> {
        let (client, db_name) = mongo_client_db(handle)?;
        let db = client.database(&db_name);
        db.run_command(doc! { "ping": 1 })
            .await
            .map_err(map_mongo_error)?;
        Ok(())
    }
}

#[async_trait]
impl DatabaseDriver for MongoDbDriver {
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
        let (client, _) = mongo_client_db(handle)?;
        let mut names = client
            .list_database_names()
            .await
            .map_err(map_mongo_error)?;
        names.sort();
        Ok(names
            .into_iter()
            .map(|db| ExplorerNode {
                id: format!("mongo-db:{connection_id}:{db}"),
                connection_id: connection_id.to_string(),
                name: db.clone(),
                node_type: ExplorerNodeType::Database,
                parent_id: None,
                database: Some(db),
                schema: None,
                expandable: true,
                loaded: false,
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
        let db_name = parent
            .database
            .as_ref()
            .ok_or_else(|| AppError::Validation(tr!("缺少数据库").to_string()))?;
        let (client, _) = mongo_client_db(handle)?;
        let db = client.database(db_name);
        // 用 list_collections() 代替 list_collection_names()，以区分集合和视图
        let mut specs: Vec<_> = db
            .list_collections()
            .await
            .map_err(map_mongo_error)?
            .try_collect()
            .await
            .map_err(map_mongo_error)?;
        specs.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(specs
            .into_iter()
            .map(|spec| {
                let node_type = match spec.collection_type {
                    mongodb::results::CollectionType::View => ExplorerNodeType::View,
                    _ => ExplorerNodeType::Table,
                };
                ExplorerNode {
                    id: format!("mongo-coll:{connection_id}:{db_name}:{}", spec.name),
                    connection_id: connection_id.to_string(),
                    name: spec.name,
                    node_type,
                    parent_id: Some(parent.id.clone()),
                    database: Some(db_name.clone()),
                    schema: None,
                    expandable: false,
                    loaded: true,
                }
            })
            .collect())
    }

    async fn load_table_definition(
        &self,
        handle: &mut ConnectionHandle,
        table: &TableRef,
    ) -> AppResult<TableDefinition> {
        let t0 = std::time::Instant::now();
        let db_name = table
            .database
            .as_deref()
            .unwrap_or("test");
        let (client, _) = mongo_client_db(handle)?;
        let db = client.database(db_name);
        let coll = db.collection::<Document>(&table.table);

        // 用 find().limit(5) 代替 $sample，避免大集合全表扫描
        let mut find_opts = mongodb::options::FindOptions::default();
        find_opts.limit = Some(5);
        let t_sample = std::time::Instant::now();
        let mut cursor = coll
            .find(doc! {})
            .with_options(find_opts)
            .await
            .map_err(map_mongo_error)?;

        let mut fields = Vec::new();
        let mut fields_set = HashSet::new();
        while let Some(doc) = cursor.try_next().await.map_err(map_mongo_error)? {
            collect_document_fields(&doc, None, &mut fields, &mut fields_set);
        }
        tracing::info!("[MongoDB] 字段采样耗时: {}ms ({}个字段)", t_sample.elapsed().as_millis(), fields.len());

        // 对类型为 null 的字段做批量查询，减少数据库往返
        let t_null = std::time::Instant::now();
        let null_fields: Vec<&str> = fields.iter()
            .filter(|f| f.data_type == "null")
            .map(|f| f.name.as_str())
            .collect();
        if !null_fields.is_empty() {
            let or_clauses: Vec<Document> = null_fields.iter()
                .map(|name| doc! { *name: { "$ne": null } })
                .collect();
            let filter = doc! { "$or": or_clauses };
            let mut opts = mongodb::options::FindOptions::default();
            opts.limit = Some(5);
            if let Ok(mut c) = coll.find(filter).with_options(opts).await {
                while let Ok(Some(doc)) = c.try_next().await {
                    for field in fields.iter_mut() {
                        if field.data_type == "null" {
                            if let Some(val) = lookup_bson_path(&doc, &field.name) {
                                let t = bson_type_name(val);
                                if t != "null" {
                                    field.data_type = t;
                                }
                            }
                        }
                    }
                }
            }
        }
        tracing::info!("[MongoDB] null字段查询耗时: {}ms", t_null.elapsed().as_millis());

        // 加载索引并生成 MongoDB 格式的 createIndex 命令
        let t_idx = std::time::Instant::now();
        let mut all_lines = vec![format!("db.createCollection(\"{}\")", table.table)];
        match coll.list_indexes().await {
            Ok(mut idx_cursor) => {
                while let Some(idx) = idx_cursor.try_next().await.map_err(map_mongo_error)? {
                    let keys = idx.keys;
                    let opts = idx.options;
                    let name = opts.as_ref().and_then(|o| o.name.as_deref()).unwrap_or("").to_string();
                    let unique = opts.as_ref().and_then(|o| o.unique).unwrap_or(false);
                    if name == "_id_" {
                        continue;
                    }
                    let keys_doc: String = keys
                        .iter()
                        .map(|(k, v)| match v.as_i32() {
                            Some(d) => format!("\"{k}\": {d}"),
                            None => match v.as_str() {
                                Some(s) => format!("\"{k}\": \"{s}\""),
                                None => format!("\"{k}\": 1"),
                            },
                        })
                        .collect::<Vec<_>>()
                        .join(", ");
                    if unique {
                        all_lines.push(format!("db.{}.createIndex({{{keys_doc}}}, {{unique: true, name: \"{name}\"}})", table.table));
                    } else {
                        all_lines.push(format!("db.{}.createIndex({{{keys_doc}}}, {{name: \"{name}\"}})", table.table));
                    }
                }
            }
            Err(_) => {}
        }
        tracing::info!("[MongoDB] 索引加载耗时: {}ms", t_idx.elapsed().as_millis());

        tracing::info!("[MongoDB] load_table_definition 总耗时: {}ms", t0.elapsed().as_millis());
        Ok(TableDefinition {
            columns: fields,
            create_sql: Some(all_lines.join(";\n")),
            table_comment: None,
            engine: None,
            charset: None,
        })
    }

    async fn preview_table(
        &self,
        handle: &mut ConnectionHandle,
        table: &TableRef,
        limit: u32,
    ) -> AppResult<QueryResult> {
        let db_name = table.database.as_deref().unwrap_or("test");
        let (client, _) = mongo_client_db(handle)?;
        let db = client.database(db_name);
        let coll = db.collection::<Document>(&table.table);

        let start = Instant::now();
        let opts = FindOptions::builder()
            .limit(Some(limit as i64))
            .batch_size(Some(limit.max(1024)))
            .build();
        let mut cursor = coll
            .find(doc! {})
            .with_options(opts)
            .await
            .map_err(map_mongo_error)?;

        let (columns, rows, mongo_types, _) = collect_cursor(&mut cursor, None).await?;

        Ok(QueryResult {
            columns,
            rows,
            affected_rows: None,
            elapsed_ms: start.elapsed().as_millis(),
            message: None,
            mongo_types,
            switched_database: None,
            result_sets: Vec::new(),
        })
    }

    async fn execute_sql(
        &self,
        handle: &mut ConnectionHandle,
        execution: QueryExecution,
    ) -> AppResult<QueryResult> {
        let (client, cur_db) = mongo_client_db(handle)?;
        let db_name = execution.database.as_deref().unwrap_or(&cur_db);
        let sql = execution.sql.trim();
        // `use <db>` 必须由执行层写回会话/标签页，否则用户以为切了库、
        // 后续 deleteMany/updateMany 仍会打到原库。
        let switched_database = parse_use_target(sql);
        let start = Instant::now();

        let result = execute_mongo_command(client, db_name, sql).await?;
        let elapsed = start.elapsed().as_millis();
        tracing::info!("[MongoDB] execute_sql 总耗时: {}ms ({}行)", elapsed, result.1.len());

        Ok(QueryResult {
            columns: result.0,
            rows: result.1,
            affected_rows: result.2,
            elapsed_ms: elapsed,
            message: result.3,
            mongo_types: result.4,
            switched_database,
            result_sets: Vec::new(),
        })
    }

    async fn apply_table_changes(
        &self,
        _handle: &mut ConnectionHandle,
        _changes: TableChangeSet,
    ) -> AppResult<QueryResult> {
        Err(AppError::Unsupported(
            tr!("MongoDB 表格编辑将在后续迭代中补全").to_string(),
        ))
    }

    async fn create_database(
        &self,
        _handle: &mut ConnectionHandle,
        _name: &str,
        _charset: Option<&str>,
        _collation: Option<&str>,
    ) -> AppResult<()> {
        Err(AppError::Unsupported(
            tr!("MongoDB 会在创建集合时自动创建数据库，无法单独创建空数据库").to_string(),
        ))
    }

    async fn rename_database(
        &self,
        _handle: &mut ConnectionHandle,
        _old_name: &str,
        _new_name: &str,
    ) -> AppResult<()> {
        Err(AppError::Unsupported(
            tr!("MongoDB 不支持重命名数据库").to_string(),
        ))
    }

    async fn drop_database(
        &self,
        handle: &mut ConnectionHandle,
        name: &str,
    ) -> AppResult<()> {
        let (client, _) = mongo_client_db(handle)?;
        client
            .database(name)
            .drop()
            .await
            .map_err(map_mongo_error)?;
        Ok(())
    }

    async fn create_schema(
        &self,
        _handle: &mut ConnectionHandle,
        _database: &str,
        _name: &str,
    ) -> AppResult<()> {
        Err(AppError::Unsupported(
            tr!("MongoDB 不支持 Schema").to_string(),
        ))
    }

    async fn rename_schema(
        &self,
        _handle: &mut ConnectionHandle,
        _database: &str,
        _old_name: &str,
        _new_name: &str,
    ) -> AppResult<()> {
        Err(AppError::Unsupported(
            tr!("MongoDB 不支持 Schema").to_string(),
        ))
    }

    async fn drop_schema(
        &self,
        _handle: &mut ConnectionHandle,
        _database: &str,
        _name: &str,
    ) -> AppResult<()> {
        Err(AppError::Unsupported(
            tr!("MongoDB 不支持 Schema").to_string(),
        ))
    }

    async fn rename_table(
        &self,
        handle: &mut ConnectionHandle,
        database: &str,
        _schema: Option<&str>,
        old_name: &str,
        new_name: &str,
    ) -> AppResult<()> {
        let (client, _) = mongo_client_db(handle)?;
        let admin_db = client.database("admin");
        admin_db.run_command(doc! {
            "renameCollection": format!("{}.{}", database, old_name),
            "to": format!("{}.{}", database, new_name)
        })
        .await
        .map_err(map_mongo_error)?;
        Ok(())
    }

    async fn dump_table_all_data(
        &self,
        handle: &mut ConnectionHandle,
        table: &TableRef,
    ) -> AppResult<QueryResult> {
        let db_name = table.database.as_deref().unwrap_or("test");
        let (client, _) = mongo_client_db(handle)?;
        let db = client.database(db_name);
        let coll = db.collection::<Document>(&table.table);

        let start = Instant::now();
        let mut cursor = coll.find(doc! {}).await.map_err(map_mongo_error)?;

        let (columns, rows, mongo_types, _) = collect_cursor(&mut cursor, None).await?;

        Ok(QueryResult {
            columns,
            rows,
            affected_rows: None,
            elapsed_ms: start.elapsed().as_millis(),
            message: None,
            mongo_types,
            switched_database: None,
            result_sets: Vec::new(),
        })
    }

    async fn load_tables_summary(
        &self,
        handle: &mut ConnectionHandle,
        database: &str,
        _schema: Option<&str>,
    ) -> AppResult<Vec<driver_api::TableSummary>> {
        let (client, _) = mongo_client_db(handle)?;
        let client = client.clone(); // cheap — 内部是 Arc
        let db = client.database(database);

        // 用 listCollections 一条命令获取集合列表（秒返回，不获取统计信息）
        let mut specs: Vec<_> = db.list_collections().await.map_err(map_mongo_error)?
            .try_collect().await.map_err(map_mongo_error)?;
        specs.sort_by(|a, b| a.name.cmp(&b.name));
        let mut summaries = Vec::new();
        for spec in specs {
            let table_type = match spec.collection_type {
                mongodb::results::CollectionType::View => "VIEW",
                _ => "COLLECTION",
            }.into();
            summaries.push(driver_api::TableSummary {
                name: spec.name,
                table_type,
                row_count: None,
                total_size: None,
                data_size: None,
                index_size: None,
                engine: None,
                collation: None,
                primary_keys: vec!["_id".into()],
                comment: None,
                create_time: None,
            });
        }
        Ok(summaries)
    }

    async fn load_collection_stats(
        &self,
        handle: &mut ConnectionHandle,
        database: &str,
        collection: &str,
    ) -> AppResult<Option<(Option<i64>, Option<i64>, Option<i64>, Option<i64>)>> {
        let (client, _) = mongo_client_db(handle)?;
        let client = client.clone();
        let db = client.database(database);
        let stats = db.run_command(doc! { "collStats": collection }).await.map_err(map_mongo_error)?;

        fn to_i64(doc: &Document, key: &str) -> Option<i64> {
            match doc.get(key)? {
                Bson::Int32(v) => Some(*v as i64),
                Bson::Int64(v) => Some(*v),
                Bson::Double(v) => Some(*v as i64),
                _ => None,
            }
        }

        let count = to_i64(&stats, "count");
        let size = to_i64(&stats, "size");
        let storage = to_i64(&stats, "storageSize");
        let idx_size = to_i64(&stats, "totalIndexSize");
        let data_size = size.or(storage);
        let total = match (data_size, idx_size) {
            (Some(s), Some(i)) => Some(s + i),
            (s, i) => s.or(i),
        };
        Ok(Some((count, data_size, idx_size, total)))
    }
}

fn collect_document_fields(
    doc: &Document,
    prefix: Option<&str>,
    fields: &mut Vec<ColumnDefinition>,
    fields_set: &mut HashSet<String>,
) {
    for (key, value) in doc {
        let path = match prefix {
            Some(prefix) if !prefix.is_empty() => format!("{prefix}.{key}"),
            _ => key.clone(),
        };
        if fields_set.insert(path.clone()) {
            fields.push(ColumnDefinition {
                name: path.clone(),
                data_type: bson_type_name(value),
                nullable: true,
                primary_key: path == "_id",
                unique: path == "_id",
                auto_increment: false,
                on_update_current_timestamp: false,
                default_value: None,
                comment: None,
            });
        }
        match value {
            Bson::Document(nested) => collect_document_fields(nested, Some(&path), fields, fields_set),
            Bson::Array(items) => {
                for item in items {
                    if let Bson::Document(nested) = item {
                        collect_document_fields(nested, Some(&path), fields, fields_set);
                    }
                }
            }
            _ => {}
        }
    }
}

fn lookup_bson_path<'a>(doc: &'a Document, path: &str) -> Option<&'a Bson> {
    fn descend<'a>(value: &'a Bson, segments: &[&str]) -> Option<&'a Bson> {
        if segments.is_empty() {
            return Some(value);
        }
        let (head, tail) = segments.split_first()?;
        match value {
            Bson::Document(document) => descend(document.get(*head)?, tail),
            Bson::Array(items) => items.iter().find_map(|item| match item {
                Bson::Document(document) => descend(document.get(*head)?, tail),
                _ => None,
            }),
            _ => None,
        }
    }

    let mut segments = path.split('.');
    let first = segments.next()?;
    let first_value = doc.get(first)?;
    let rest: Vec<_> = segments.collect();
    descend(first_value, &rest)
}

// ── Mongo Shell 命令解析与执行 ──

async fn execute_mongo_command(
    client: &Client,
    db_name: &str,
    input: &str,
) -> AppResult<(Vec<String>, Vec<BTreeMap<String, QueryCellValue>>, Option<u64>, Option<String>, HashMap<(usize, String), MongoValue>)> {
    let _t_cmd = std::time::Instant::now();
    let input = strip_comments(input);
    let lower = input.to_lowercase();

    // show dbs
    if lower == "show dbs" || lower == "show databases" {
        let names = client
            .list_database_names()
            .await
            .map_err(map_mongo_error)?;
        let columns = vec!["name".to_string()];
        let rows: Vec<_> = names
            .into_iter()
            .map(|name| {
                let mut m = BTreeMap::new();
                m.insert("name".to_string(), QueryCellValue::Text(name));
                m
            })
            .collect();
        return Ok((columns, rows, None, None, HashMap::new()));
    }

    // show collections / show tables
    if lower == "show collections" || lower == "show tables" {
        let db = client.database(db_name);
        let names = db
            .list_collection_names()
            .await
            .map_err(map_mongo_error)?;
        let columns = vec!["name".to_string()];
        let rows: Vec<_> = names
            .into_iter()
            .map(|name| {
                let mut m = BTreeMap::new();
                m.insert("name".to_string(), QueryCellValue::Text(name));
                m
            })
            .collect();
        return Ok((columns, rows, None, None, HashMap::new()));
    }

    // use <database>
    if lower.starts_with("use ") {
        let target = input[4..].trim();
        // 不返回结果，仅提示
        return Ok((
            Vec::new(),
            Vec::new(),
            None,
            Some(tr!("已切换到数据库: {}").replace("{}", target)),
            HashMap::new(),
        ));
    }

    // db.<collection>.<method>(...)
    if let Some(parsed) = parse_db_command(&input) {
        // 链式方法只对 find/findOne 生效；其它命令上静默忽略会悄悄改变查询语义。
        // find 支持全部；findOne 只支持 project/maxTimeMS（limit/skip/sort 无意义）；
        // 其它命令一律拒绝，而不是静默忽略。
        let unsupported_chain = match parsed.method.as_str() {
            "find" => false,
            "findOne" => {
                parsed.limit.is_some() || parsed.skip.is_some() || parsed.sort.is_some()
            }
            _ => {
                parsed.limit.is_some()
                    || parsed.skip.is_some()
                    || parsed.sort.is_some()
                    || parsed.projection.is_some()
                    || parsed.max_time_ms.is_some()
            }
        };
        if unsupported_chain {
            return Err(AppError::Validation(
                tr!("该命令不支持 .limit()/.skip()/.sort()/.project()/.maxTimeMS() 链式调用")
                    .to_string(),
            ));
        }
        let db = client.database(db_name);
        let coll = db.collection::<Document>(&parsed.collection);

        // EXPLAIN: 将命令包装为 { explain: { <cmd> } }
        if parsed.explain {
            let cmd_doc = match parsed.method.as_str() {
                "find" => {
                    let (filter, projection) = parse_find_args(&parsed.args)?;
                    let mut doc = doc! { "find": &parsed.collection, "filter": filter };
                    if let Some(proj) = projection { doc.insert("projection", proj); }
                    if let Some(ref proj) = parsed.projection { doc.insert("projection", proj.clone()); }
                    if let Some(limit) = parsed.limit { doc.insert("limit", limit); }
                    if let Some(skip) = parsed.skip { doc.insert("skip", skip as i64); }
                    if let Some(ref sort) = parsed.sort { doc.insert("sort", sort.clone()); }
                    if let Some(ms) = parsed.max_time_ms { doc.insert("maxTimeMS", ms as i64); }
                    doc
                }
                "aggregate" => {
                    let pipeline = parse_pipeline(&parsed.args)?;
                    doc! { "aggregate": &parsed.collection, "pipeline": pipeline, "cursor": {} }
                }
                other => return Err(AppError::Query(tr!("EXPLAIN 不支持的方法: {}").replace("{}", other))),
            };
            let explain_doc = db.run_command(doc! { "explain": cmd_doc }).await.map_err(map_mongo_error)?;
            let json = serde_json::to_string_pretty(&explain_doc).unwrap_or_else(|_| format!("{:?}", explain_doc));
            let columns = vec!["executionPlan".to_string()];
            let mut row = BTreeMap::new();
            row.insert("executionPlan".to_string(), QueryCellValue::Text(json));
            return Ok((columns, vec![row], None, None, HashMap::new()));
        }

        return match parsed.method.as_str() {
            "find" => {
                let (filter, projection) = parse_find_args(&parsed.args)?;
                let mut opts = mongodb::options::FindOptions::default();
                opts.projection = parsed.projection.clone().or(projection);
                opts.limit = parsed.limit;
                opts.skip = parsed.skip;
                opts.sort = parsed.sort.clone();
                opts.max_time = parsed.max_time_ms.map(std::time::Duration::from_millis);
                let t0 = std::time::Instant::now();
                let mut cursor = coll
                    .find(filter)
                    .with_options(opts)
                    .await
                    .map_err(map_mongo_error)?;
                tracing::info!("[MongoDB] find 执行耗时: {}ms", t0.elapsed().as_millis());
                let (columns, rows, mongo_types, _truncated) =
                    collect_cursor(&mut cursor, None).await?;
                let msg = Some(
                    tr!("查询完成，返回 {} 条记录").replace("{}", &rows.len().to_string()),
                );
                Ok((columns, rows, None, msg, mongo_types))
            }
            "findOne" => {
                let (filter, projection) = parse_find_args(&parsed.args)?;
                let mut opts = mongodb::options::FindOneOptions::default();
                opts.projection = parsed.projection.clone().or(projection);
                opts.max_time = parsed.max_time_ms.map(std::time::Duration::from_millis);
                let result = coll
                    .find_one(filter)
                    .with_options(opts)
                    .await
                    .map_err(map_mongo_error)?;
                match result {
                    Some(doc) => {
                        let mut columns = Vec::new();
                        let mut row = BTreeMap::new();
                        for (key, value) in &doc {
                            columns.push(key.clone());
                            row.insert(key.clone(), bson_to_cell(Some(value)));
                        }
                        Ok((columns, vec![row], None, None, HashMap::new()))
                    }
                    None => Ok((Vec::new(), Vec::new(), None, Some("null".to_string()), HashMap::new())),
                }
            }
            "aggregate" => {
                let pipeline = parse_pipeline(&parsed.args)?;
                let t0 = std::time::Instant::now();
                let mut cursor = coll
                    .aggregate(pipeline)
                    .await
                    .map_err(map_mongo_error)?;
                tracing::info!("[MongoDB] aggregate 执行耗时: {}ms", t0.elapsed().as_millis());
                let (columns, rows, mongo_types, _truncated) =
                    collect_cursor(&mut cursor, None).await?;
                let msg = Some(
                    tr!("查询完成，返回 {} 条记录").replace("{}", &rows.len().to_string()),
                );
                Ok((columns, rows, None, msg, mongo_types))
            }
            "count" | "countDocuments" => {
                let filter = parse_single_doc(&parsed.args)?;
                let count = coll
                    .count_documents(filter)
                    .await
                    .map_err(map_mongo_error)?;
                let columns = vec!["count".to_string()];
                let mut row = BTreeMap::new();
                row.insert(
                    "count".to_string(),
                    QueryCellValue::Text(count.to_string()),
                );
                Ok((columns, vec![row], None, None, HashMap::new()))
            }
            "distinct" => {
                // distinct("field", filter)
                let field = parse_string_arg(&parsed.args)
                    .ok_or_else(|| AppError::Validation(tr!("distinct 需要指定字段名").to_string()))?;
                let filter = parse_second_doc_arg(&parsed.args)?;
                let result = coll
                    .distinct(field, filter)
                    .await
                    .map_err(map_mongo_error)?;
                let columns = vec!["value".to_string()];
                let rows: Vec<_> = result
                    .into_iter()
                    .map(|b| {
                        let mut m = BTreeMap::new();
                        m.insert("value".to_string(), bson_to_cell(Some(&b)));
                        m
                    })
                    .collect();
                Ok((columns, rows, None, None, HashMap::new()))
            }
            "drop" => {
                coll.drop().await.map_err(map_mongo_error)?;
                Ok((
                    Vec::new(),
                    Vec::new(),
                    None,
                    Some(tr!("已删除集合: {}").replace("{}", &parsed.collection)),
                    HashMap::new(),
                ))
            }
            "insertOne" => {
                if parsed.args.trim().is_empty() {
                    return Err(AppError::Validation(
                        tr!("insertOne 需要一个文档参数").into(),
                    ));
                }
                let doc = parse_single_doc(&parsed.args)?;
                let result = coll
                    .insert_one(doc)
                    .await
                    .map_err(map_mongo_error)?;
                Ok((
                    Vec::new(),
                    Vec::new(),
                    Some(1),
                    Some(tr!("已插入 1 条记录，_id: {}").replace("{}", &result.inserted_id.to_string())),
                    HashMap::new(),
                ))
            }
            "insertMany" => {
                let trimmed = parsed.args.trim();
                let inner = trimmed
                    .strip_prefix('[')
                    .and_then(|s| s.strip_suffix(']'))
                    .unwrap_or(trimmed);
                let parts = split_top_level_args(inner);
                let mut docs = Vec::new();
                for part in parts {
                    docs.push(parse_jsonish_doc(part)?);
                }
                let count = docs.len();
                let result = coll
                    .insert_many(docs)
                    .await
                    .map_err(map_mongo_error)?;
                Ok((
                    Vec::new(),
                    Vec::new(),
                    Some(result.inserted_ids.len() as u64),
                    Some(tr!("已插入 {} 条记录").replace("{}", &count.to_string())),
                    HashMap::new(),
                ))
            }
            "deleteOne" => {
                let filter = parse_single_doc_required(&parsed.args, "deleteOne")?;
                let result = coll
                    .delete_one(filter)
                    .await
                    .map_err(map_mongo_error)?;
                Ok((
                    Vec::new(),
                    Vec::new(),
                    Some(result.deleted_count),
                    Some(tr!("已删除 {} 条记录").replace("{}", &result.deleted_count.to_string())),
                    HashMap::new(),
                ))
            }
            "deleteMany" => {
                let filter = parse_single_doc_required(&parsed.args, "deleteMany")?;
                let result = coll
                    .delete_many(filter)
                    .await
                    .map_err(map_mongo_error)?;
                Ok((
                    Vec::new(),
                    Vec::new(),
                    Some(result.deleted_count),
                    Some(tr!("已删除 {} 条记录").replace("{}", &result.deleted_count.to_string())),
                    HashMap::new(),
                ))
            }
            "updateOne" => {
                let parts: Vec<_> = split_top_level_args(&parsed.args);
                if parts.len() < 2 {
                    return Err(AppError::Validation(tr!("updateOne 需要 filter 和 update 两个参数").into()));
                }
                let filter = parse_single_doc_required(parts[0], "updateOne")?;
                let update = parse_jsonish_doc(parts[1])?;
                let result = coll
                    .update_one(filter, update)
                    .await
                    .map_err(map_mongo_error)?;
                Ok((
                    Vec::new(),
                    Vec::new(),
                    Some(result.modified_count),
                    Some(tr!("已更新 {} 条记录").replace("{}", &result.modified_count.to_string())),
                    HashMap::new(),
                ))
            }
            "updateMany" => {
                let parts: Vec<_> = split_top_level_args(&parsed.args);
                if parts.len() < 2 {
                    return Err(AppError::Validation(tr!("updateMany 需要 filter 和 update 两个参数").into()));
                }
                let filter = parse_single_doc_required(parts[0], "updateMany")?;
                let update = parse_jsonish_doc(parts[1])?;
                let result = coll
                    .update_many(filter, update)
                    .await
                    .map_err(map_mongo_error)?;
                Ok((
                    Vec::new(),
                    Vec::new(),
                    Some(result.modified_count),
                    Some(tr!("已更新 {} 条记录").replace("{}", &result.modified_count.to_string())),
                    HashMap::new(),
                ))
            }
            "createCollection" => {
                let db = client.database(db_name);
                db.create_collection(&parsed.collection)
                    .await
                    .map_err(map_mongo_error)?;
                Ok((
                    Vec::new(),
                    Vec::new(),
                    None,
                    Some(tr!("已创建集合: {}").replace("{}", &parsed.collection)),
                    HashMap::new(),
                ))
            }
            "dropIndex" => {
                let name = parse_string_arg(&parsed.args)
                    .ok_or_else(|| AppError::Validation(tr!("dropIndex 需要一个索引名称参数").into()))?;
                coll.drop_index(name)
                    .await
                    .map_err(map_mongo_error)?;
                Ok((
                    Vec::new(),
                    Vec::new(),
                    None,
                    Some(tr!("已删除索引: {}").replace("{}", &parsed.args)),
                    HashMap::new(),
                ))
            }
            "dropIndexes" => {
                coll.drop_indexes()
                    .await
                    .map_err(map_mongo_error)?;
                Ok((
                    Vec::new(),
                    Vec::new(),
                    None,
                    Some(tr!("已删除集合 {} 的所有索引").replace("{}", &parsed.collection)),
                    HashMap::new(),
                ))
            }
            "createIndex" => {
                let parts: Vec<_> = split_top_level_args(&parsed.args);
                let Some(first) = parts.first() else {
                    return Err(AppError::Validation(
                        tr!("createIndex 需要索引键参数").to_string(),
                    ));
                };
                let keys = parse_jsonish_doc(first)?;
                let mut model_doc = doc! { "key": keys };
                if parts.len() >= 2 {
                    let opts = parse_jsonish_doc(parts[1])?;
                    for (k, v) in opts { model_doc.insert(k, v); }
                }
                let model: IndexModel = mongodb::bson::from_document(model_doc)
                    .map_err(|e| AppError::Query(e.to_string()))?;
                coll.create_index(model)
                    .await
                    .map_err(map_mongo_error)?;
                Ok((
                    Vec::new(),
                    Vec::new(),
                    None,
                    Some(tr!("已创建索引").to_string()),
                    HashMap::new(),
                ))
            }
            "createIndexes" => {
                let trimmed = parsed.args.trim();
                let inner = trimmed
                    .strip_prefix('[')
                    .and_then(|s| s.strip_suffix(']'))
                    .unwrap_or(trimmed);
                let parts = split_top_level_args(inner);
                let mut indexes = Vec::new();
                for part in parts {
                    let doc = parse_jsonish_doc(part)?;
                    let model: IndexModel = mongodb::bson::from_document(doc)
                        .map_err(|e| AppError::Query(e.to_string()))?;
                    indexes.push(model);
                }
                let count = indexes.len();
                coll.create_indexes(indexes)
                    .await
                    .map_err(map_mongo_error)?;
                Ok((
                    Vec::new(),
                    Vec::new(),
                    None,
                    Some(tr!("已创建 {} 个索引").replace("{}", &count.to_string())),
                    HashMap::new(),
                ))
            }
            "listIndexes" => {
                let mut cursor = coll.list_indexes()
                    .await
                    .map_err(map_mongo_error)?;
                let columns = vec!["name".to_string(), "keys".to_string(), "options".to_string()];
                let mut rows = Vec::new();
                while cursor.advance().await.map_err(map_mongo_error)? {
                    let doc = cursor.current();
                    let name = doc.get_str("name").unwrap_or("").to_string();
                    let keys = doc.get_document("key").ok()
                        .and_then(|k| Document::try_from(k).ok())
                        .map(|k| serde_json::to_string(&k).unwrap_or_default())
                        .unwrap_or_default();
                    let mut opts_str = String::new();
                    if let Ok(unique) = doc.get_bool("unique") {
                        opts_str = format!("unique: {}", unique);
                    }
                    let mut row = BTreeMap::new();
                    row.insert("name".to_string(), QueryCellValue::Text(name));
                    row.insert("keys".to_string(), QueryCellValue::Text(keys));
                    row.insert("options".to_string(), QueryCellValue::Text(opts_str));
                    rows.push(row);
                }
                Ok((columns, rows, None, None, HashMap::new()))
            }
            "replaceOne" => {
                let parts: Vec<_> = split_top_level_args(&parsed.args);
                if parts.is_empty() {
                    return Err(AppError::Validation(tr!("replaceOne 需要 filter 参数").into()));
                }
                let filter = parse_single_doc_required(parts[0], "replaceOne")?;
                let replacement = if parts.len() >= 2 {
                    parse_jsonish_doc(parts[1])?
                } else {
                    return Err(AppError::Validation(tr!("replaceOne 需要 replacement 参数").into()));
                };
                let result = coll
                    .replace_one(filter, &replacement)
                    .await
                    .map_err(map_mongo_error)?;
                Ok((
                    Vec::new(),
                    Vec::new(),
                    Some(result.modified_count),
                    Some(tr!("已替换 {} 条记录").replace("{}", &result.modified_count.to_string())),
                    HashMap::new(),
                ))
            }
            "findOneAndUpdate" => {
                let parts: Vec<_> = split_top_level_args(&parsed.args);
                if parts.len() < 2 {
                    return Err(AppError::Validation(tr!("findOneAndUpdate 需要 filter 和 update 两个参数").into()));
                }
                let filter = parse_jsonish_doc(parts[0])?;
                let update = parse_jsonish_doc(parts[1])?;
                let result = coll
                    .find_one_and_update(filter, update)
                    .await
                    .map_err(map_mongo_error)?;
                match result {
                    Some(doc) => {
                        let mut columns = Vec::new();
                        let mut row = BTreeMap::new();
                        for (key, value) in &doc {
                            columns.push(key.clone());
                            row.insert(key.clone(), bson_to_cell(Some(value)));
                        }
                        Ok((columns, vec![row], None, None, HashMap::new()))
                    }
                    None => Ok((Vec::new(), Vec::new(), None, Some("null".to_string()), HashMap::new())),
                }
            }
            "findOneAndDelete" => {
                let filter = parse_single_doc(&parsed.args)?;
                let result = coll
                    .find_one_and_delete(filter)
                    .await
                    .map_err(map_mongo_error)?;
                match result {
                    Some(doc) => {
                        let mut columns = Vec::new();
                        let mut row = BTreeMap::new();
                        for (key, value) in &doc {
                            columns.push(key.clone());
                            row.insert(key.clone(), bson_to_cell(Some(value)));
                        }
                        Ok((columns, vec![row], None, None, HashMap::new()))
                    }
                    None => Ok((Vec::new(), Vec::new(), None, Some("null".to_string()), HashMap::new())),
                }
            }
            "findOneAndReplace" => {
                let parts: Vec<_> = split_top_level_args(&parsed.args);
                if parts.len() < 2 {
                    return Err(AppError::Validation(tr!("findOneAndReplace 需要 filter 和 replacement 两个参数").into()));
                }
                let filter = parse_jsonish_doc(parts[0])?;
                let replacement = parse_jsonish_doc(parts[1])?;
                let result = coll
                    .find_one_and_replace(filter, &replacement)
                    .await
                    .map_err(map_mongo_error)?;
                match result {
                    Some(doc) => {
                        let mut columns = Vec::new();
                        let mut row = BTreeMap::new();
                        for (key, value) in &doc {
                            columns.push(key.clone());
                            row.insert(key.clone(), bson_to_cell(Some(value)));
                        }
                        Ok((columns, vec![row], None, None, HashMap::new()))
                    }
                    None => Ok((Vec::new(), Vec::new(), None, Some("null".to_string()), HashMap::new())),
                }
            }
            "estimatedDocumentCount" => {
                let count = coll
                    .estimated_document_count()
                    .await
                    .map_err(map_mongo_error)?;
                let columns = vec!["count".to_string()];
                let mut row = BTreeMap::new();
                row.insert("count".to_string(), QueryCellValue::Text(count.to_string()));
                Ok((columns, vec![row], None, None, HashMap::new()))
            }
            "renameCollection" => {
                let new_name = parse_string_arg(&parsed.args)
                    .ok_or_else(|| AppError::Validation(tr!("renameCollection 需要新集合名称").into()))?;
                let from_ns = format!("{}.{}", db_name, parsed.collection);
                let to_ns = format!("{}.{}", db_name, new_name);
                db.run_command(doc! {
                    "renameCollection": from_ns,
                    "to": to_ns
                })
                    .await
                    .map_err(map_mongo_error)?;
                Ok((
                    Vec::new(),
                    Vec::new(),
                    None,
                    Some(tr!("已将集合重命名为: {}").replace("{}", &format!("{} → {}", parsed.collection, new_name))),
                    HashMap::new(),
                ))
            }
            "collStats" | "stats" => {
                let result = db
                    .run_command(doc! { "collStats": &parsed.collection })
                    .await
                    .map_err(map_mongo_error)?;
                let json = serde_json::to_string_pretty(&result).unwrap_or_else(|_| format!("{:?}", result));
                let columns = vec!["stats".to_string()];
                let mut row = BTreeMap::new();
                row.insert("stats".to_string(), QueryCellValue::Text(json));
                Ok((columns, vec![row], None, None, HashMap::new()))
            }
            _ => Err(AppError::Query(tr!(
                "不支持的链式方法: {}",
                parsed.method
            ))),
        };
    }

    // db.createCollection("name") — 不遵循 db.<coll>.<method>() 模式
    let lower_trimmed = input.trim();
    if lower_trimmed.starts_with("db.createCollection(") {
        let inner = &lower_trimmed["db.createCollection(".len()..];
        let name_part = inner.trim_start().trim_end_matches(')').trim();
        let name = name_part.trim_matches(|c| c == '"' || c == '\'');
        if name.is_empty() {
            return Err(AppError::Validation(tr!("createCollection 需要集合名称").into()));
        }
        let db = client.database(db_name);
        db.create_collection(name)
            .await
            .map_err(map_mongo_error)?;
        return Ok((
            Vec::new(),
            Vec::new(),
            None,
            Some(tr!("已创建集合: {}").replace("{}", name)),
            HashMap::new(),
        ));
    }

    Err(AppError::Query(tr!(
        "无法解析 MongoDB 命令。支持的语法: show dbs, show collections, db.<collection>.find(), db.<collection>.aggregate([])"
    )
    .to_string()))
}

// ── Shell 命令解析 ──

struct DbCommand {
    collection: String,
    method: String,
    args: String,
    limit: Option<i64>,
    skip: Option<u64>,
    sort: Option<Document>,
    projection: Option<Document>,
    max_time_ms: Option<u64>,
    explain: bool,
}

fn parse_db_command(input: &str) -> Option<DbCommand> {
    let trimmed = input.trim();
    // 支持 db.users / db.getCollection('users') / db['users']
    if !trimmed.starts_with("db.") && !trimmed.starts_with("db[") {
        return None;
    }
    // "db" 之后保留 '.' 或 '['，交给 parse_collection_ref 区分三种写法
    let rest = &trimmed[2..];
    let (coll_name, after_collection) = parse_collection_ref(rest)?;
    let after_dot = after_collection.strip_prefix('.')?.trim_start();

    let paren_start = after_dot.find('(')?;
    let method = after_dot[..paren_start].trim().to_string();
    let args_start = paren_start + 1;
    let args = find_balanced_parens(&after_dot[args_start..])?;

    // 解析方法链 .limit(N) / .skip(N) / .sort({...}) / .project({...}) / .maxTimeMS(N) / .explain()
    let mut remaining = &after_dot[args_start + args.len() + 1..];
    let mut limit = None;
    let mut skip = None;
    let mut sort = None;
    let mut projection = None;
    let mut max_time_ms = None;
    let mut explain = false;
    while remaining.starts_with('.') {
        remaining = &remaining[1..];
        let chain_paren = remaining.find('(')?;
        let chain_method = remaining[..chain_paren].trim();
        let chain_args_start = chain_paren + 1;
        let chain_args = find_balanced_parens(&remaining[chain_args_start..])?;
        match chain_method {
            // 参数非法时整体解析失败（调用方报错），不能静默忽略导致语义变化
            "limit" => limit = Some(chain_args.trim().parse().ok()?),
            "skip" => skip = Some(chain_args.trim().parse().ok()?),
            "sort" => sort = Some(parse_jsonish_doc(chain_args.trim()).ok()?),
            "project" | "projection" => {
                projection = Some(parse_jsonish_doc(chain_args.trim()).ok()?);
            }
            "maxTimeMS" | "max_time_ms" => {
                max_time_ms = Some(chain_args.trim().parse().ok()?);
            }
            "explain" => explain = true,
            // shell 展示/终端辅助方法，不影响查询语义
            "pretty" | "toArray" => {}
            // 未知链式方法：不解析（调用方会报错），绝不静默忽略导致语义变化
            _ => return None,
        }
        remaining = &remaining[chain_args_start + chain_args.len() + 1..];
    }

    Some(DbCommand {
        collection: coll_name,
        method,
        args: args.to_string(),
        limit,
        skip,
        sort,
        projection,
        max_time_ms,
        explain,
    })
}

/// 解析集合引用，返回（集合名，剩余以 `.method(...)` 开头的部分）。
fn parse_collection_ref(rest: &str) -> Option<(String, &str)> {
    // db['users'] / db["users"]
    if let Some(after) = rest.strip_prefix('[') {
        let (name, used) = parse_quoted_collection_name(after)?;
        let after_quote = after[used..].strip_prefix(']')?;
        return Some((name, after_quote.trim_start()));
    }
    let body = rest.strip_prefix('.')?;
    // db.getCollection('users')
    const GET_COLLECTION: &str = "getCollection";
    // get：集合名以中文开头时 [..13] 会切在字符中间 panic
    if body
        .get(..GET_COLLECTION.len())
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case(GET_COLLECTION))
    {
        let after_call = body[GET_COLLECTION.len()..].trim_start();
        let open = after_call.strip_prefix('(')?;
        let (name, used) = parse_quoted_collection_name(open)?;
        let after_quote = open[used..].strip_prefix(')')?;
        return Some((name, after_quote.trim_start()));
    }
    let dot = body.find('.')?;
    let name = body[..dot].trim();
    if name.is_empty() {
        return None;
    }
    Some((name.to_string(), &body[dot..]))
}

/// 解析 'name' / "name"，返回（名称，消耗的字节数）。
fn parse_quoted_collection_name(input: &str) -> Option<(String, usize)> {
    let mut chars = input.char_indices();
    let (_, quote) = chars.next()?;
    if quote != '\'' && quote != '"' {
        return None;
    }
    let mut name = String::new();
    let mut escaped = false;
    let mut end = None;
    for (index, ch) in chars {
        if escaped {
            name.push(ch);
            escaped = false;
            continue;
        }
        match ch {
            '\\' => escaped = true,
            c if c == quote => {
                end = Some(index + c.len_utf8());
                break;
            }
            c => name.push(c),
        }
    }
    let end = end?;
    if name.is_empty() {
        return None;
    }
    Some((name, end))
}

fn find_balanced_parens(s: &str) -> Option<&str> {
    let bytes = s.as_bytes();
    let len = bytes.len();
    let mut depth = 0i32;
    let mut i = 0;
    while i < len {
        match bytes[i] {
            b'"' | b'\'' => {
                let q = bytes[i];
                i += 1;
                while i < len {
                    if bytes[i] == b'\\' && i + 1 < len {
                        i += 2;
                    } else if bytes[i] == q {
                        i += 1;
                        break;
                    } else {
                        i += 1;
                    }
                }
                continue;
            }
            b'(' => depth += 1,
            b')' => {
                if depth == 0 {
                    return Some(&s[..i]);
                }
                depth -= 1;
            }
            _ => {}
        }
        i += 1;
    }
    None
}

// ── 参数解析 ──

fn parse_find_args(args: &str) -> AppResult<(Document, Option<Document>)> {
    let trimmed = args.trim();
    if trimmed.is_empty() || trimmed == "{}" {
        return Ok((doc! {}, None));
    }

    let mut parts = split_top_level_args(trimmed);
    let filter = if !parts.is_empty() {
        parse_jsonish_doc(parts.remove(0))?
    } else {
        doc! {}
    };
    let projection = if !parts.is_empty() {
        Some(parse_jsonish_doc(parts.remove(0))?)
    } else {
        None
    };
    Ok((filter, projection))
}

fn parse_pipeline(args: &str) -> AppResult<Vec<Document>> {
    let trimmed = args.trim();
    if trimmed.is_empty() {
        return Ok(Vec::new());
    }
    // 应该是一个数组 [{...}, {...}]
    let trimmed = trimmed.trim_start_matches('[').trim_end_matches(']').trim();
    if trimmed.is_empty() {
        return Ok(Vec::new());
    }
    let parts = split_top_level_args(trimmed);
    let mut pipeline = Vec::new();
    for part in parts {
        pipeline.push(parse_jsonish_doc(part)?);
    }
    Ok(pipeline)
}

/// 解析第一个文档参数。
///
/// 必须区分「没有参数」（返回空文档，Mongo Shell 语义）和「参数解析失败」：
/// 后者一旦被当成空文档，`deleteMany` 会删除整个集合，因此这里返回错误。
fn parse_single_doc(args: &str) -> AppResult<Document> {
    let trimmed = args.trim();
    if trimmed.is_empty() {
        return Ok(doc! {});
    }
    // 取第一个参数
    let first = split_top_level_args(trimmed)
        .into_iter()
        .next()
        .ok_or_else(|| AppError::Validation(tr!("缺少文档参数").into()))?;
    parse_jsonish_doc(first).map_err(|e| AppError::Validation(tr!("参数解析失败: {}", e).into()))
}

/// 解析必需的文档参数。
///
/// 与 `parse_single_doc` 不同，参数缺失时直接报错：Mongo Shell 中
/// `deleteMany()` / `updateOne()` 漏写过滤器会抛 TypeError，
/// 一旦退化成空文档，`deleteMany({})` 会清空整个集合。
fn parse_single_doc_required(args: &str, op_name: &str) -> AppResult<Document> {
    if args.trim().is_empty() {
        return Err(AppError::Validation(
            tr!(
                "{} 需要过滤条件参数；如需匹配全部记录请显式传入 {}",
                op_name,
                "{}"
            )
            .into(),
        ));
    }
    parse_single_doc(args)
}

/// 解析第二个文档参数；没有第二个参数时返回空文档（如 distinct 的 filter）。
fn parse_second_doc_arg(args: &str) -> AppResult<Document> {
    let parts = split_top_level_args(args.trim());
    if parts.len() >= 2 {
        parse_jsonish_doc(parts[1])
            .map_err(|e| AppError::Validation(tr!("参数解析失败: {}", e).into()))
    } else {
        Ok(doc! {})
    }
}

fn parse_string_arg(args: &str) -> Option<String> {
    let trimmed = args.trim();
    if trimmed.is_empty() {
        return None;
    }
    let first = split_top_level_args(trimmed).into_iter().next()?;
    let first = first.trim();
    // 去掉引号
    if first.starts_with('"') && first.ends_with('"') {
        Some(first[1..first.len() - 1].to_string())
    } else if first.starts_with('\'') && first.ends_with('\'') {
        Some(first[1..first.len() - 1].to_string())
    } else {
        Some(first.to_string())
    }
}

/// 按逗号分割顶层参数（括号/大括号/中括号内的逗号不分割）
fn split_top_level_args(s: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut start = 0;
    let mut depth = 0i32;
    let mut in_string = false;
    let mut string_char = b'\0';

    for (i, b) in s.bytes().enumerate() {
        if in_string {
            if b == string_char && s.as_bytes().get(i.wrapping_sub(1)) != Some(&b'\\') {
                in_string = false;
            }
            continue;
        }
        match b {
            b'"' | b'\'' => {
                in_string = true;
                string_char = b;
            }
            b'{' | b'[' | b'(' => depth += 1,
            b'}' | b']' | b')' => depth -= 1,
            b',' if depth == 0 => {
                parts.push(s[start..i].trim());
                start = i + 1;
            }
            _ => {}
        }
    }
    let last = s[start..].trim();
    if !last.is_empty() {
        parts.push(last);
    }
    parts
}

/// 解析 `use <db>`，返回目标库名。
fn parse_use_target(sql: &str) -> Option<String> {
    sql.get(..4)
        .filter(|prefix| prefix.eq_ignore_ascii_case("use "))
        .map(|_| sql[4..].trim().trim_end_matches(';').trim().to_string())
        .filter(|target| !target.is_empty())
}

/// 解析类 JSON（支持 Mongo Shell 语法：单引号、无引号键、尾逗号、ObjectId(...)、ISODate(...) 等）
fn parse_jsonish_doc(input: &str) -> AppResult<Document> {
    let preprocessed = preprocess_mongo_json(input);
    let value: serde_json::Value = serde_json::from_str(&preprocessed)
        .map_err(|e| AppError::Query(tr!("JSON 解析错误: {}").replace("{}", &e.to_string())))?;
    // 必须走扩展 JSON 转换：serde 的 to_bson 会把 {"$oid": ...} 当成普通子文档，
    // 导致 ObjectId/ISODate/NumberDecimal 字面量静默变成嵌套文档。
    match json_value_to_bson(value) {
        Bson::Document(doc) => Ok(doc),
        other => Ok(doc! { "_value": other }),
    }
}

/// 将 serde_json::Value 转换为 Bson，递归处理扩展 JSON 标记
fn json_value_to_bson(value: serde_json::Value) -> Bson {
    match value {
        serde_json::Value::Null => Bson::Null,
        serde_json::Value::Bool(b) => Bson::Boolean(b),
        serde_json::Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                Bson::Int64(i)
            } else if let Some(f) = n.as_f64() {
                Bson::Double(f)
            } else {
                Bson::String(n.to_string())
            }
        }
        serde_json::Value::String(s) => Bson::String(s),
        serde_json::Value::Array(arr) => Bson::Array(arr.into_iter().map(json_value_to_bson).collect()),
        serde_json::Value::Object(map) => {
            if map.len() == 1 {
                if let Some((key, val)) = map.iter().next() {
                    let key_str = key.as_str();
                    if let serde_json::Value::String(s) = val {
                        match key_str {
                            "$date" => {
                                // RFC 3339 / ISO 8601
                                if let Ok(dt) = chrono::DateTime::parse_from_rfc3339(s) {
                                    let sys: std::time::SystemTime = dt.with_timezone(&chrono::Utc).into();
                                    return Bson::DateTime(sys.into());
                                }
                                // 回退：尝试常见非 RFC3339 格式
                                for fmt in &[
                                    "%Y-%m-%d %H:%M:%S%.f",
                                    "%Y-%m-%d %H:%M:%S",
                                    "%Y-%m-%dT%H:%M:%S%.f",
                                    "%Y-%m-%dT%H:%M:%S",
                                    "%Y-%m-%d",
                                ] {
                                    if let Ok(ndt) = chrono::NaiveDateTime::parse_from_str(s, fmt) {
                                        let dt = chrono::DateTime::<chrono::Utc>::from_naive_utc_and_offset(ndt, chrono::Utc);
                                        let sys: std::time::SystemTime = dt.into();
                                        return Bson::DateTime(sys.into());
                                    }
                                    if let Ok(nd) = chrono::NaiveDate::parse_from_str(s, fmt) {
                                        let ndt = nd.and_hms_opt(0, 0, 0).unwrap();
                                        let dt = chrono::DateTime::<chrono::Utc>::from_naive_utc_and_offset(ndt, chrono::Utc);
                                        let sys: std::time::SystemTime = dt.into();
                                        return Bson::DateTime(sys.into());
                                    }
                                }
                            }
                            "$numberDecimal" => {
                                if let Ok(d) = s.parse::<mongodb::bson::Decimal128>() {
                                    return Bson::Decimal128(d);
                                }
                            }
                            "$oid" => {
                                if let Ok(oid) = mongodb::bson::oid::ObjectId::parse_str(s) {
                                    return Bson::ObjectId(oid);
                                }
                            }
                            _ => {}
                        }
                    }
                }
            }
            let mut doc = Document::new();
            for (k, v) in map {
                doc.insert(k, json_value_to_bson(v));
            }
            Bson::Document(doc)
        }
    }
}

/// 去除 // 行注释和 /* */ 块注释，保留字符串内的内容
fn strip_comments(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '"' || ch == '\'' {
            let q = ch;
            out.push(ch);
            while let Some(sc) = chars.next() {
                out.push(sc);
                if sc == '\\' {
                    if let Some(ec) = chars.next() { out.push(ec); }
                } else if sc == q {
                    break;
                }
            }
        } else if ch == '/' {
            match chars.peek() {
                Some('/') => {
                    chars.next();
                    while let Some(c) = chars.next() {
                        if c == '\n' { out.push('\n'); break; }
                    }
                }
                Some('*') => {
                    chars.next();
                    while let Some(c) = chars.next() {
                        if c == '*' && chars.peek() == Some(&'/') {
                            chars.next();
                            break;
                        }
                    }
                }
                _ => out.push(ch),
            }
        } else {
            out.push(ch);
        }
    }
    out
}

/// 将 Mongo Shell 风格的 JSON 预处理为标准 JSON
/// 将 MongoDB Shell 语法转换为 JSON
/// 单遍处理：字符串标准化 + 无引号键名加引号 + 函数调用转换 + 尾逗号
fn preprocess_mongo_json(input: &str) -> String {
    let mut out = String::with_capacity(input.len() + 16);
    let mut ci = input.char_indices().peekable();
    let mut in_string = false;

    while let Some((byte_pos, ch)) = ci.next() {
        let remaining = &input[byte_pos..];

        // 行注释
        if !in_string && remaining.starts_with("//") {
            while let Some((_, c)) = ci.next() {
                if c == '\n' { break; }
            }
            continue;
        }

        // 块注释
        if !in_string && remaining.starts_with("/*") {
            ci.next(); // skip second '*'
            while let Some((_, c)) = ci.next() {
                if c == '*' {
                    if let Some((_, '/')) = ci.peek() {
                        ci.next();
                        break;
                    }
                }
            }
            continue;
        }

        // 双引号字符串
        if ch == '"' {
            if in_string {
                out.push('"');
                in_string = false;
            } else {
                out.push('"');
                in_string = true;
                while let Some((_, sc)) = ci.next() {
                    if sc == '\\' {
                        out.push(sc);
                        if let Some((_, ec)) = ci.next() {
                            out.push(ec);
                        }
                    } else if sc == '"' {
                        out.push('"');
                        in_string = false;
                        break;
                    } else if sc == '\n' {
                        out.push_str("\\n");
                    } else if sc == '\r' {
                        out.push_str("\\r");
                    } else if sc == '\t' {
                        out.push_str("\\t");
                    } else {
                        out.push(sc);
                    }
                }
            }
            continue;
        }

        // 单引号字符串 → 双引号
        if !in_string && ch == '\'' {
            out.push('"');
            while let Some((_, sc)) = ci.next() {
                if sc == '\\' {
                    out.push(sc);
                    if let Some((_, ec)) = ci.next() {
                        out.push(ec);
                    }
                } else if sc == '\'' {
                    out.push('"');
                    break;
                } else if sc == '"' {
                    out.push('\\');
                    out.push('"');
                } else if sc == '\n' {
                    out.push_str("\\n");
                } else if sc == '\r' {
                    out.push_str("\\r");
                } else if sc == '\t' {
                    out.push_str("\\t");
                } else {
                    out.push(sc);
                }
            }
            continue;
        }

        if in_string {
            out.push(ch);
            continue;
        }

        // 函数调用转换（使用 remaining 匹配，然后消费迭代器）
        if remaining.starts_with("new Date(") {
            for _ in 0..8 { ci.next(); } // 跳过 "new Date" (已消费 'n' 共 9 字符)
            while let Some((_, c)) = ci.next() {
                if c == ')' { break; }
            }
            let now = chrono::Utc::now().to_rfc3339();
            out.push_str(&format!("{{\"$date\":\"{}\"}}", now));
            continue;
        }
        if remaining.starts_with("NumberDecimal(") {
            for _ in 0..13 { ci.next(); } // 跳过 "NumberDecimal" (已消费 'N' 共 14 字符)
            if let Some((val, consumed)) = extract_quoted_arg(remaining[14..].as_bytes()) {
                out.push_str(&format!("{{\"$numberDecimal\":\"{}\"}}", val));
                for _ in 0..consumed { ci.next(); }
            }
            while let Some((_, c)) = ci.next() {
                if c == ')' { break; }
            }
            continue;
        }
        if remaining.starts_with("ObjectId(") {
            for _ in 0..8 { ci.next(); } // 跳过 "bjectId(" (已消费 'O' 共 9 字符)
            if let Some((val, consumed)) = extract_quoted_arg(remaining[9..].as_bytes()) {
                out.push_str(&format!("{{\"$oid\":\"{}\"}}", val));
                for _ in 0..consumed { ci.next(); }
            }
            while let Some((_, c)) = ci.next() {
                if c == ')' { break; }
            }
            continue;
        }
        if remaining.starts_with("ISODate(") {
            for _ in 0..7 { ci.next(); } // 跳过 "SODate(" (已消费 'I' 共 8 字符)
            if let Some((val, consumed)) = extract_quoted_arg(remaining[8..].as_bytes()) {
                out.push_str(&format!("{{\"$date\":\"{}\"}}", val));
                for _ in 0..consumed { ci.next(); }
            }
            while let Some((_, c)) = ci.next() {
                if c == ')' { break; }
            }
            continue;
        }
        if remaining.starts_with("Date(") {
            for _ in 0..4 { ci.next(); } // 跳过 "Date" (已消费 'D' 共 5 字符)
            if let Some((val, consumed)) = extract_quoted_arg(remaining[5..].as_bytes()) {
                out.push_str(&format!("{{\"$date\":\"{}\"}}", val));
                for _ in 0..consumed { ci.next(); }
            }
            while let Some((_, c)) = ci.next() {
                if c == ')' { break; }
            }
            continue;
        }

        // { 和 [ 后的无引号键名检测
        if ch == '{' || ch == '[' {
            out.push(ch);
            // 跳过空白（含换行）
            while let Some(&(_, nc)) = ci.peek() {
                if nc == ' ' || nc == '\n' || nc == '\r' || nc == '\t' {
                    out.push(nc);
                    ci.next();
                } else {
                    break;
                }
            }
            // 检查是否是标识符开头 → 读取完整标识符 + 冒号判断
            try_read_unquoted_key(&input, &mut ci, &mut out);
            continue;
        }

        // 逗号处理
        if ch == ',' {
            let rest_after = input[byte_pos + 1..].trim_start();
            if rest_after.starts_with('}') || rest_after.starts_with(']') {
                continue; // 尾逗号，跳过
            }
            out.push(',');
            // 跳过空白
            while let Some(&(_, nc)) = ci.peek() {
                if nc == ' ' || nc == '\n' || nc == '\r' || nc == '\t' {
                    out.push(nc);
                    ci.next();
                } else {
                    break;
                }
            }
            // 尝试无引号键名
            try_read_unquoted_key(&input, &mut ci, &mut out);
            continue;
        }

        out.push(ch);
    }

    out
}

/// 在 { , [ 后尝试读取无引号键名并加引号
/// 如果不是键名（没有后跟冒号），不消费任何字符
fn try_read_unquoted_key(input: &str, ci: &mut std::iter::Peekable<std::str::CharIndices<'_>>, out: &mut String) {
    if let Some(&(_, nc)) = ci.peek() {
        if nc.is_ascii_alphabetic() || nc == '_' || nc == '$' {
            let start_pos = ci.peek().map(|&(idx, _)| idx).unwrap_or(input.len());
            let rest = &input[start_pos..];
            let ident_len: usize = rest.chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '$')
                .map(|c| c.len_utf8())
                .sum();
            if ident_len > 0 {
                let ident = &rest[..ident_len];
                let after_ident = &rest[ident_len..];
                if after_ident.trim_start().starts_with(':') {
                    // 是键名，加引号
                    out.push('"');
                    out.push_str(ident);
                    out.push('"');
                    for _ in 0..ident_len { ci.next(); }
                }
                // 如果不是键名，不消费字符，让主循环逐字符处理
            }
        }
    }
}


/// 从字节序列中提取带引号的参数（支持单/双引号），返回 (值, 消耗的字节数含引号，不含外层括号)
fn extract_quoted_arg(bytes: &[u8]) -> Option<(String, usize)> {
    if bytes.is_empty() {
        return None;
    }
    let quote = if bytes[0] == b'"' || bytes[0] == b'\'' {
        bytes[0]
    } else {
        return None;
    };
    let mut i = 1;
    while i < bytes.len() {
        if bytes[i] == b'\\' {
            i += 2;
        } else if bytes[i] == quote {
            let val = String::from_utf8_lossy(&bytes[1..i]).to_string();
            let consumed = i + 1; // 引号内容 + 结束引号（不含外层括号）
            return Some((val, consumed));
        } else {
            i += 1;
        }
    }
    None
}

// ── 辅助函数 ──

fn parse_read_preference(value: &str) -> Option<ReadPreference> {
    match value.to_ascii_lowercase().as_str() {
        "primary" => Some(ReadPreference::Primary),
        "primarypreferred" | "primary_preferred" => Some(ReadPreference::PrimaryPreferred { options: None }),
        "secondary" => Some(ReadPreference::Secondary { options: None }),
        "secondarypreferred" | "secondary_preferred" => Some(ReadPreference::SecondaryPreferred { options: None }),
        "nearest" => Some(ReadPreference::Nearest { options: None }),
        _ => None,
    }
}

fn mongo_client_db(handle: &ConnectionHandle) -> AppResult<(&Client, String)> {
    match handle {
        ConnectionHandle::MongoDb { client, database, .. } => {
            let db = database.clone().unwrap_or_else(|| "test".to_string());
            Ok((client, db))
        }
        _ => Err(AppError::Validation(tr!("连接句柄类型不匹配（需要 MongoDB）").to_string())),
    }
}

use core_domain::MongoValue;

async fn collect_cursor(
    cursor: &mut mongodb::Cursor<Document>,
    max_rows: Option<usize>,
) -> AppResult<(
    Vec<String>,
    Vec<BTreeMap<String, QueryCellValue>>,
    HashMap<(usize, String), MongoValue>,
    bool,
)> {
    let t0 = std::time::Instant::now();
    let mut columns = Vec::new();
    let mut columns_set = HashSet::new();
    let mut rows = Vec::new();
    let mut mongo_types = HashMap::new();
    let mut t_fetch_total = 0u128;
    let mut t_convert_total = 0u128;
    let mut truncated = false;
    while cursor.advance().await.map_err(map_mongo_error)? {
        if let Some(max) = max_rows
            && rows.len() >= max
        {
            truncated = true;
            break;
        }
        let t_fetch = std::time::Instant::now();
        let doc = cursor.deserialize_current().map_err(map_mongo_error)?;
        t_fetch_total += t_fetch.elapsed().as_micros();

        let t_convert = std::time::Instant::now();
        let row_idx = rows.len();
        for key in doc.keys() {
            if columns_set.insert(key.clone()) {
                columns.push(key.clone());
            }
        }
        let mut row = BTreeMap::new();
        for col in &columns {
            let val = doc.get(col);
            let (cell, mtype) = bson_to_cell_and_type(val);
            if let Some(mv) = mtype {
                mongo_types.insert((row_idx, col.clone()), mv);
            }
            row.insert(col.clone(), cell);
        }
        t_convert_total += t_convert.elapsed().as_micros();
        rows.push(row);
    }
    tracing::info!("[MongoDB] collect_cursor {} 行总耗时: {}ms (网络fetch={}ms, BSON转换={}ms, {}列)", rows.len(), t0.elapsed().as_millis(), t_fetch_total / 1000, t_convert_total / 1000, columns.len());
    Ok((columns, rows, mongo_types, truncated))
}

/// 一次匹配同时返回显示值和 MongoDB 特殊类型，避免对同一值做两次模式匹配
fn bson_to_cell_and_type(value: Option<&Bson>) -> (QueryCellValue, Option<MongoValue>) {
    match value {
        None => (QueryCellValue::Null, None),
        Some(b) => match b {
            Bson::Null => (QueryCellValue::Null, None),
            Bson::Int32(v) => (v.to_string().into(), None),
            Bson::Int64(v) => (v.to_string().into(), None),
            Bson::Double(v) => (v.to_string().into(), None),
            Bson::String(v) => (v.clone().into(), None),
            Bson::Boolean(v) => (v.to_string().into(), None),
            Bson::ObjectId(oid) => (oid.to_hex().into(), Some(MongoValue::ObjectId)),
            Bson::DateTime(dt) => {
                let sys_time: std::time::SystemTime = (*dt).into();
                let chrono_dt: chrono::DateTime<chrono::Utc> = sys_time.into();
                (chrono_dt.to_rfc3339().into(), Some(MongoValue::DateTime))
            }
            Bson::Timestamp(ts) => (
                format!("Timestamp({}, {})", ts.time, ts.increment).into(),
                Some(MongoValue::Timestamp),
            ),
            Bson::Binary(bin) => (hex::encode(&bin.bytes).into(), Some(MongoValue::Binary)),
            Bson::Array(arr) => {
                let items: Vec<String> = arr.iter().map(|v| bson_to_cell_text(v)).collect();
                (format!("[{}]", items.join(", ")).into(), None)
            }
            Bson::Document(doc) => (
                serde_json::to_string(doc)
                    .unwrap_or_else(|_| "{...}".to_string())
                    .into(),
                None,
            ),
            Bson::RegularExpression(re) => (
                format!("/{}/{}", re.pattern, re.options).into(),
                Some(MongoValue::RegularExpression),
            ),
            Bson::JavaScriptCode(code) => (code.clone().into(), None),
            Bson::Undefined => ("undefined".into(), None),
            Bson::Decimal128(d) => (d.to_string().into(), Some(MongoValue::Decimal128)),
            Bson::MaxKey => ("MaxKey".into(), None),
            Bson::MinKey => ("MinKey".into(), None),
            Bson::Symbol(s) => (s.clone().into(), None),
            other => (format!("{:?}", other).into(), None),
        },
    }
}

fn bson_to_mongo_value(value: Option<&Bson>) -> Option<MongoValue> {
    bson_to_cell_and_type(value).1
}

fn bson_to_cell(value: Option<&Bson>) -> QueryCellValue {
    bson_to_cell_and_type(value).0
}

fn bson_to_cell_text(b: &Bson) -> String {
    match b {
        Bson::String(s) => format!("\"{}\"", s),
        Bson::Null => "null".to_string(),
        other => bson_to_cell(Some(other)).display_text().to_string(),
    }
}

fn bson_type_name(b: &Bson) -> String {
    match b {
        Bson::Null => "null",
        Bson::Int32(_) => "Int32",
        Bson::Int64(_) => "Int64",
        Bson::Double(_) => "Double",
        Bson::String(_) => "String",
        Bson::Boolean(_) => "Boolean",
        Bson::ObjectId(_) => "ObjectId",
        Bson::DateTime(_) => "Date",
        Bson::Timestamp(_) => "Timestamp",
        Bson::Binary(_) => "Binary",
        Bson::Array(_) => "Array",
        Bson::Document(_) => "Object",
        Bson::Decimal128(_) => "Decimal128",
        Bson::RegularExpression(_) => "Regex",
        Bson::JavaScriptCode(_) => "JavaScript",
        Bson::MaxKey => "MaxKey",
        Bson::MinKey => "MinKey",
        Bson::Symbol(_) => "Symbol",
        Bson::Undefined => "Undefined",
        _ => "Unknown",
    }
    .to_string()
}

fn map_mongo_error(e: mongodb::error::Error) -> AppError {
    use mongodb::error::ErrorKind;
    let err_str = e.to_string();
    match e.kind.as_ref() {
        ErrorKind::Io(_)
        | ErrorKind::ConnectionPoolCleared { .. }
        | ErrorKind::ServerSelection { .. }
        | ErrorKind::DnsResolve { .. } => AppError::transient_connection(err_str),
        _ => AppError::Query(err_str),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_strip_comments() {
        assert_eq!(strip_comments("// 注释\nshow dbs"), "\nshow dbs");
        assert_eq!(strip_comments("/* block */show dbs"), "show dbs");
        assert_eq!(strip_comments("db.a.find({//注释\n})"), "db.a.find({\n})");
        assert_eq!(strip_comments(r#"db.a.find({"x":"//not comment"})"#), r#"db.a.find({"x":"//not comment"})"#);
    }

    #[test]
    fn test_preprocess_number_decimal() {
        let input = r#"{balance: NumberDecimal("999.99")}"#;
        let result = preprocess_mongo_json(input);
        let v: serde_json::Value = serde_json::from_str(&result).expect(&format!("failed to parse: {result}"));
        assert_eq!(v["balance"]["$numberDecimal"], "999.99");
    }

    #[test]
    fn test_parse_single_doc_distinguishes_missing_and_invalid() {
        assert!(parse_single_doc("").is_ok());
        assert!(parse_single_doc("{}").is_ok());
        let doc = parse_single_doc("{name: 'x'}").expect("合法的 filter 应解析成功");
        assert_eq!(doc.get_str("name").unwrap(), "x");
        // 少括号 / 非法值必须报错；一旦退化成空过滤器，deleteMany 会清空整个集合
        assert!(parse_single_doc("{name: 'x'").is_err());
        assert!(parse_single_doc("{a: 1x}").is_err());
    }

    #[test]
    fn test_parse_single_doc_required_rejects_missing_filter() {
        let err = parse_single_doc_required("", "deleteMany").expect_err("缺少过滤器必须报错");
        match err {
            AppError::Validation(msg) => {
                assert!(msg.contains("deleteMany"), "错误信息应包含操作名: {msg}");
                assert!(msg.contains("{}"), "错误信息应提示显式传入空文档: {msg}");
            }
            other => panic!("应返回 Validation，实际: {other:?}"),
        }
        // 显式传入 {} 是合法用法（匹配全部记录），必须放行
        let doc = parse_single_doc_required("{}", "deleteMany").expect("显式空文档应允许");
        assert!(doc.is_empty(), "{{}} 应解析为空文档");
        // 参数解析失败仍保留原有错误
        assert!(parse_single_doc_required("{a: 1x}", "deleteMany").is_err());
    }

    #[tokio::test]
    async fn test_mutating_commands_require_arguments() {
        // 不依赖真实 MongoDB：参数校验在发起任何网络操作之前完成。
        let client = Client::with_uri_str("mongodb://127.0.0.1:27017")
            .await
            .expect("仅构造客户端，不应需要可用服务端");
        let cases = [
            "db.c.deleteOne()",
            "db.c.deleteMany()",
            "db.c.updateOne()",
            "db.c.updateMany()",
            "db.c.replaceOne()",
            "db.c.updateOne({name: 'x'})",
            "db.c.updateMany({name: 'x'})",
            "db.c.replaceOne({name: 'x'})",
            "db.c.createIndex()",
        ];
        for input in cases {
            let err = execute_mongo_command(&client, "test", input)
                .await
                .expect_err("缺少参数时必须报错");
            assert!(
                matches!(err, AppError::Validation(_)),
                "{input} 应返回 Validation，实际: {err:?}"
            );
        }
    }

    #[test]
    fn test_parse_second_doc_arg() {
        assert!(parse_second_doc_arg("'field'").is_ok());
        assert!(parse_second_doc_arg("'field', {a: 1}").is_ok());
        assert!(parse_second_doc_arg("'field', {a: 1").is_err());
    }

    #[test]
    fn test_preprocess_new_date() {
        let input = r#"{createdAt: new Date()}"#;
        let result = preprocess_mongo_json(input);
        let v: serde_json::Value = serde_json::from_str(&result).expect(&format!("failed to parse: {result}"));
        assert!(v["createdAt"]["$date"].is_string());
    }

    #[test]
    fn test_preprocess_full_document() {
        let input = r#"{name: "测试用户", age: 25, balance: NumberDecimal("999.99"), isActive: true, createdAt: new Date(), hobbies: ["coding", "reading"], address: {city: "北京", district: "海淀"}}"#;
        let result = preprocess_mongo_json(input);
        let v: serde_json::Value = serde_json::from_str(&result).expect("failed to parse JSON");
        assert_eq!(v["name"], "测试用户", "name mismatch");
        assert_eq!(v["age"], 25, "age mismatch");
        assert_eq!(v["balance"]["$numberDecimal"], "999.99");
        assert_eq!(v["isActive"], true, "isActive mismatch");
        assert!(v["createdAt"]["$date"].is_string(), "createdAt should have $date");
        assert_eq!(v["hobbies"][0], "coding", "hobbies[0] mismatch");
        assert_eq!(v["hobbies"][1], "reading", "hobbies[1] mismatch");
        assert_eq!(v["address"]["city"], "北京", "address.city mismatch");
        assert_eq!(v["address"]["district"], "海淀", "address.district mismatch");
    }

    #[test]
    fn test_preprocess_multiline_string() {
        let input = "{key: 'line1\nline2\ttab'}";
        let result = preprocess_mongo_json(input);
        let v: serde_json::Value = serde_json::from_str(&result).expect("failed to parse JSON");
        assert_eq!(v["key"], "line1\nline2\ttab");
    }

    #[test]
    fn test_collect_document_fields_flattens_nested_paths() {
        let doc = doc! {
            "profile": {
                "name": "alice",
                "stats": { "score": 42 }
            },
            "tags": [
                { "label": "vip" }
            ]
        };
        let mut fields = Vec::new();
        let mut seen = HashSet::new();
        collect_document_fields(&doc, None, &mut fields, &mut seen);
        let names: HashSet<_> = fields.into_iter().map(|f| f.name).collect();
        assert!(names.contains("profile"));
        assert!(names.contains("profile.name"));
        assert!(names.contains("profile.stats"));
        assert!(names.contains("profile.stats.score"));
        assert!(names.contains("tags"));
        assert!(names.contains("tags.label"));
    }

    /// 扩展 JSON 字面量必须落成真实 BSON 类型。
    /// 走 serde 的 to_bson 时它们会变成 {"$oid": ...} 这样的嵌套子文档：
    /// 过滤静默 0 行，写入则产生损坏结构。
    #[test]
    fn test_parse_jsonish_doc_keeps_extended_json_types() {
        let doc = parse_jsonish_doc(
            r#"{_id: ObjectId("65f0a1b2c3d4e5f60718293a"), at: ISODate("2024-01-02T03:04:05Z"), price: NumberDecimal("99.90")}"#,
        )
        .expect("应解析成功");
        assert!(matches!(doc.get("_id"), Some(Bson::ObjectId(_))), "ObjectId 必须保持为 ObjectId");
        assert!(matches!(doc.get("at"), Some(Bson::DateTime(_))), "ISODate 必须保持为 DateTime");
        assert!(matches!(doc.get("price"), Some(Bson::Decimal128(_))), "NumberDecimal 必须保持为 Decimal128");
    }

    /// 过滤条件里的 ObjectId 同样要转换，否则 find 会静默命中 0 条。
    #[test]
    fn test_parse_single_doc_filter_uses_object_id() {
        let doc = parse_single_doc(r#"{_id: ObjectId("65f0a1b2c3d4e5f60718293a")}"#)
            .expect("过滤器应解析成功");
        assert!(matches!(doc.get("_id"), Some(Bson::ObjectId(_))));
    }

    #[test]
    fn parse_use_target_extracts_database() {
        assert_eq!(parse_use_target("use shop"), Some("shop".to_string()));
        assert_eq!(parse_use_target("USE shop;"), Some("shop".to_string()));
        assert_eq!(parse_use_target("use"), None);
        assert_eq!(parse_use_target("use   "), None);
        assert_eq!(parse_use_target("db.users.find({})"), None);
    }

    #[test]
    fn parse_get_collection_and_bracket_forms() {
        assert_eq!(
            parse_db_command("db.getCollection('users').find({})").unwrap().collection,
            "users"
        );
        assert_eq!(
            parse_db_command("db[\"users\"].find({})").unwrap().collection,
            "users"
        );
        assert!(
            parse_db_command("db.getCollection(users).find({})").is_none(),
            "集合名必须是带引号的字符串"
        );
    }

    #[test]
    fn parse_chain_methods_and_reject_unknown() {
        let cmd = parse_db_command("db.users.find({}).project({name: 1}).limit(5)").unwrap();
        assert!(cmd.projection.is_some(), "project 链式调用必须被解析");
        assert_eq!(cmd.limit, Some(5));
        assert_eq!(
            parse_db_command("db.users.find({}).maxTimeMS(100)").unwrap().max_time_ms,
            Some(100)
        );
        assert!(
            parse_db_command("db.users.find({}).hint({a: 1})").is_none(),
            "未知链式方法必须报错，不能静默忽略"
        );
        assert!(
            parse_db_command("db.users.find({}).pretty()").is_some(),
            "pretty 是纯展示方法，应允许"
        );
    }

    #[tokio::test]
    async fn chain_methods_are_rejected_for_non_find_commands() {
        // 不依赖真实 MongoDB：参数校验在发起网络请求之前完成
        let client = Client::with_uri_str("mongodb://127.0.0.1:27017")
            .await
            .expect("仅构造客户端");
        let err = execute_mongo_command(&client, "test", "db.c.aggregate([]).limit(5)")
            .await
            .expect_err("aggregate 不支持 limit 链式调用");
        assert!(matches!(err, AppError::Validation(_)), "实际: {err:?}");
    }

    #[test]
    fn parse_multibyte_collection_name() {
        // 回归：getCollection 前缀检查曾用 body[..13]；
        // 集合名 5 个汉字（15 字节）时第 13 字节会落在字符中间直接 panic
        assert_eq!(
            parse_db_command("db.中文中文中.find({})").unwrap().collection,
            "中文中文中"
        );
        assert_eq!(
            parse_db_command("db.getCollection('中文集合').find({})").unwrap().collection,
            "中文集合"
        );
    }

    #[test]
    fn invalid_chain_arguments_are_rejected() {
        assert!(
            parse_db_command("db.c.find({}).limit(abc)").is_none(),
            "非法 limit 不能被静默忽略"
        );
        assert!(parse_db_command("db.c.find({}).sort(bad)").is_none());
    }
}
