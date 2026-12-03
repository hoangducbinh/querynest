// SQL Server over TDS. Credentials and sockets are scoped to a desktop session.
use futures_util::TryStreamExt;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use sqlparser::{
    ast::Statement,
    dialect::MsSqlDialect,
    parser::Parser,
    tokenizer::{Token, Tokenizer},
};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tiberius::{AuthMethod, Client, ColumnData, Config, EncryptionLevel, FromSql, QueryItem};
use tokio::{
    net::TcpStream,
    sync::{Mutex, Notify},
};
use tokio_util::compat::{Compat, TokioAsyncWriteCompatExt};
type MsClient = Client<Compat<TcpStream>>;
#[derive(Clone, Default)]
pub struct MsState {
    sessions: Arc<Mutex<HashMap<String, Arc<Session>>>>,
}
struct Session {
    config: Config,
    client: Mutex<Option<MsClient>>,
    read_only: bool,
    running: AtomicBool,
    stop_requested: AtomicBool,
    cancel: Notify,
    stop: Notify,
    attention: tiberius::CancelHandle,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MsConfig {
    #[serde(default = "sql_auth")]
    pub auth: String,
    pub host: String,
    pub port: u16,
    pub database: String,
    pub user: String,
    pub encrypt: bool,
    pub trust_certificate: bool,
    pub read_only: bool,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Failure {
    pub message: String,
    pub code: Option<u32>,
    pub line: Option<u32>,
    pub closed: bool,
    pub uncertain: bool,
    pub messages: Vec<String>,
    pub result_sets: Vec<ResultSet>,
}
impl Failure {
    fn message(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            code: None,
            line: None,
            closed: false,
            uncertain: false,
            messages: vec![],
            result_sets: vec![],
        }
    }
    fn closed(message: &str) -> Self {
        Self {
            closed: true,
            ..Self::message(message)
        }
    }
}
impl From<tiberius::error::Error> for Failure {
    fn from(e: tiberius::error::Error) -> Self {
        match e {
            tiberius::error::Error::Server(e) => Self {
                message: e.message().into(),
                code: Some(e.code()),
                line: Some(e.line()),
                closed: false,
                uncertain: false,
                messages: vec![],
                result_sets: vec![],
            },
            e => Self {
                closed: matches!(
                    &e,
                    tiberius::error::Error::Io { .. }
                        | tiberius::error::Error::Protocol(_)
                        | tiberius::error::Error::Tls(_)
                ),
                ..Self::message(e.to_string())
            },
        }
    }
}
struct Running<'a>(&'a AtomicBool, &'a AtomicBool);
impl Drop for Running<'_> {
    fn drop(&mut self) {
        self.1.store(false, Ordering::SeqCst);
        self.0.store(false, Ordering::SeqCst);
    }
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResultSet {
    pub columns: Vec<String>,
    pub column_types: Vec<String>,
    pub rows: Vec<Value>,
    pub affected_rows: u64,
    pub truncated: bool,
    pub messages: Vec<String>,
}
fn result_column_type(kind: tiberius::ColumnType) -> &'static str {
    use tiberius::ColumnType::*;
    match kind {
        Null => "null",
        Bit | Bitn => "bit",
        Int1 => "tinyint",
        Int2 => "smallint",
        Int4 => "int",
        Int8 => "bigint",
        Intn => "integer",
        Datetime4 => "smalldatetime",
        Float4 => "real",
        Float8 | Floatn => "float",
        Money => "money",
        Money4 => "smallmoney",
        Datetime | Datetimen => "datetime",
        Guid => "uniqueidentifier",
        Decimaln => "decimal",
        Numericn => "numeric",
        Daten => "date",
        Timen => "time",
        Datetime2 => "datetime2",
        DatetimeOffsetn => "datetimeoffset",
        BigVarBin => "varbinary",
        BigVarChar => "varchar",
        BigBinary => "binary",
        BigChar => "char",
        NVarchar => "nvarchar",
        NChar => "nchar",
        Xml => "xml",
        Udt => "udt",
        Text => "text",
        Image => "image",
        NText => "ntext",
        SSVariant => "sql_variant",
    }
}
fn sql_auth() -> String {
    "sql".into()
}
fn options(c: &MsConfig, password: String) -> Result<Config, Failure> {
    if c.host.trim().is_empty()
        || c.port == 0
        || c.database.trim().is_empty()
        || (c.auth != "windows" && c.user.trim().is_empty())
        || c.host.contains('\\')
    {
        return Err(Failure::message(
            "Host, TCP port, database and SQL login are required. For named instances, use the server host and its TCP port.",
        ));
    }
    let mut config = Config::new();
    config.host(c.host.trim());
    config.port(c.port);
    config.database(c.database.trim());
    match c.auth.as_str() {
        "sql" => {
            config.authentication(AuthMethod::sql_server(c.user.trim(), password));
        }
        "windows" => {
            #[cfg(windows)]
            {
                config.authentication(AuthMethod::Integrated);
            }
            #[cfg(not(windows))]
            {
                return Err(Failure::message(
                    "Windows authentication is available in the Windows desktop app. Use SQL Server login on macOS.",
                ));
            }
        }
        _ => return Err(Failure::message("Invalid SQL Server authentication mode.")),
    }
    config.application_name("Max Learning");
    config.encryption(if c.encrypt {
        EncryptionLevel::Required
    } else {
        EncryptionLevel::NotSupported
    });
    if c.trust_certificate {
        config.trust_cert();
    }
    Ok(config)
}
async fn open(config: Config) -> Result<MsClient, Failure> {
    let endpoint = config.get_addr();
    tokio::time::timeout(Duration::from_secs(12),async {
        let tcp=TcpStream::connect(&endpoint).await.map_err(|e| Failure::message(format!("Could not connect to SQL Server at {endpoint}: {e}. Check TCP/IP, port and firewall.")))?;
        tcp.set_nodelay(true).map_err(|e|Failure::message(e.to_string()))?;
        let mut client=Client::connect(config,tcp.compat_write()).await?;
        client.simple_query("SET LOCK_TIMEOUT 5000; SET QUOTED_IDENTIFIER ON;").await?.into_results().await?;
        Ok(client)
    }).await.map_err(|_|Failure::message(format!("SQL Server at {endpoint} did not respond within 12 seconds. Check TCP/IP, port, TLS and firewall.")))?
}
async fn session(state: &MsState, id: &str) -> Result<Arc<Session>, Failure> {
    state
        .sessions
        .lock()
        .await
        .get(id)
        .cloned()
        .ok_or_else(|| Failure::closed("Connection closed. Connect again to continue."))
}
fn unique_names(names: impl Iterator<Item = String>) -> Vec<String> {
    let mut used = HashSet::new();
    names
        .enumerate()
        .map(|(i, name)| {
            let base = if name.is_empty() {
                format!("Column {}", i + 1)
            } else {
                name
            };
            let mut name = base.clone();
            let mut n = 2;
            while !used.insert(name.clone()) {
                name = format!("{base} ({n})");
                n += 1;
            }
            name
        })
        .collect()
}
fn cell(data: ColumnData<'static>) -> Result<Value, Failure> {
    use ColumnData::*;
    Ok(match data {
        U8(v) => json!(v),
        I16(v) => json!(v),
        I32(v) => json!(v),
        I64(v) => v
            .map(|v| {
                if (-9_007_199_254_740_991..=9_007_199_254_740_991).contains(&v) {
                    json!(v)
                } else {
                    json!(v.to_string())
                }
            })
            .unwrap_or(Value::Null),
        F32(v) => json!(v),
        F64(v) => json!(v),
        Bit(v) => json!(v),
        String(v) => json!(v),
        Guid(v) => json!(v.map(|v| v.to_string())),
        Binary(v) => json!(v.map(|v| {
            let mut s = std::string::String::from("0x");
            for byte in v.iter() {
                use std::fmt::Write;
                let _ = write!(s, "{byte:02X}");
            }
            s
        })),
        Numeric(v) => json!(v.map(|v| v.to_string())),
        Xml(v) => json!(v.map(|v| v.to_string())),
        ref value @ Date(_) => json!(chrono::NaiveDate::from_sql(value)?.map(|v| v.to_string())),
        ref value @ Time(_) => json!(chrono::NaiveTime::from_sql(value)?.map(|v| v.to_string())),
        ref value @ (DateTime(_) | SmallDateTime(_) | DateTime2(_)) => {
            json!(chrono::NaiveDateTime::from_sql(value)?.map(|v| v.to_string()))
        }
        ref value @ DateTimeOffset(_) => {
            json!(chrono::DateTime::<chrono::FixedOffset>::from_sql(value)?.map(|v| v.to_rfc3339()))
        }
    })
}
async fn collect(
    client: &mut MsClient,
    sql: &str,
    limit: usize,
) -> Result<Vec<ResultSet>, Failure> {
    let observer = client.cancellation_handle();
    observer.take_messages();
    let mut sets: Vec<ResultSet> = vec![];
    let result: Result<(), Failure> = async {
        let mut stream = client.simple_query(sql).await?;
        while let Some(item) = stream.try_next().await? {
            match item {
                QueryItem::Metadata(metadata) => {
                    if sets.len() >= 50 {
                        return Err(Failure::closed(
                            "Too many result sets (maximum 50). Reconnect and narrow the batch.",
                        ));
                    }
                    sets.push(ResultSet {
                        columns: unique_names(
                            metadata.columns().iter().map(|c| c.name().to_owned()),
                        ),
                        column_types: metadata
                            .columns()
                            .iter()
                            .map(|c| result_column_type(c.column_type()).to_owned())
                            .collect(),
                        ..Default::default()
                    });
                }
                QueryItem::Row(row) => {
                    let set = sets
                        .last_mut()
                        .ok_or_else(|| Failure::message("Missing SQL Server result metadata."))?;
                    if set.rows.len() >= limit {
                        set.truncated = true;
                        continue;
                    }
                    let mut record = Map::new();
                    for (name, value) in set.columns.iter().zip(row) {
                        record.insert(name.clone(), cell(value)?);
                    }
                    set.rows.push(Value::Object(record));
                }
            }
        }
        Ok(())
    }
    .await;
    let messages = observer.take_messages();
    match result {
        Ok(()) => {
            if sets.is_empty() {
                sets.push(ResultSet::default());
            }
            sets[0].messages = messages;
            Ok(sets)
        }
        Err(mut error) => {
            error.messages = messages;
            error.result_sets = sets;
            Err(error)
        }
    }
}
// SQL Server has no per-transaction READ ONLY mode. This is a conservative query
// guard, not a permission boundary. Restricted SQL logins enforce access at the server.
fn query_only(sql: &str) -> Result<(), Failure> {
    let dialect = MsSqlDialect {};
    let statements=Parser::parse_sql(&dialect,sql).map_err(|e|Failure::message(format!("Query-only guard could not verify this T-SQL. Use a read-only SQL login or disable the guard to run it. {e}")))?;
    if statements.is_empty() || statements.iter().any(|s| !matches!(s, Statement::Query(_))) {
        return Err(Failure::message(
            "Query-only connection: only SELECT queries are allowed. Reconnect with the guard disabled to write.",
        ));
    }
    let tokens = Tokenizer::new(&dialect, sql)
        .tokenize()
        .map_err(|e| Failure::message(e.to_string()))?;
    let forbidden = [
        "INTO",
        "INSERT",
        "UPDATE",
        "DELETE",
        "MERGE",
        "EXEC",
        "EXECUTE",
        "OPENROWSET",
        "OPENQUERY",
        "OPENDATASOURCE",
        "NEXT",
    ];
    if tokens.iter().any(|t|matches!(t,Token::Word(w) if w.quote_style.is_none() && forbidden.contains(&w.value.to_uppercase().as_str()))) {return Err(Failure::message("Query-only guard blocked a write or external-access clause. Disable the guard only if you intend to execute it."));}
    Ok(())
}
async fn run(s: &Session, sql: &str, limit: usize) -> Result<Vec<ResultSet>, Failure> {
    if s.read_only {
        query_only(sql)?;
    }
    if s.running.swap(true, Ordering::SeqCst) {
        return Err(Failure::message(
            "Another query is running on this connection.",
        ));
    }
    let _running = Running(&s.running, &s.stop_requested);
    let mut guard = s.client.lock().await;
    let mut client = guard
        .take()
        .ok_or_else(|| Failure::closed("Connection closed. Reconnect to continue."))?;
    s.attention.arm();
    if s.stop_requested.swap(false, Ordering::SeqCst) {
        *guard = Some(client);
        return Err(Failure::message(
            "Query stopped. Connection kept open; remaining batches were skipped.",
        ));
    }
    let result = {
        // Keep the token decoder alive while ATTENTION is sent and acknowledged.
        // Dropping collect mid-token would leave the connection unsynchronized.
        let query = collect(&mut client, sql, limit);
        tokio::pin!(query);
        let deadline = tokio::time::sleep(Duration::from_secs(60));
        tokio::pin!(deadline);
        loop {
            tokio::select! {
                biased;
                _ = s.cancel.notified() => break Err(Failure::closed("Connection disconnected.")),
                _ = s.stop.notified() => {
                    if !s.attention.requested() { continue; }
                    let drained = tokio::time::timeout(Duration::from_secs(5), &mut query).await;
                    break if s.attention.acknowledged() && !matches!(&drained, Ok(Err(e)) if e.closed) {
                        Err(Failure::message("Query stopped. Connection kept open; remaining batches were skipped."))
                    } else {
                        Err(Failure::closed("Cancellation could not synchronize the SQL Server session. Reconnect to continue."))
                    };
                }
                result = &mut query => break if s.attention.requested() {
                    if s.attention.acknowledged() && !matches!(&result, Err(e) if e.closed) {
                        Err(Failure::message("Query stopped. Connection kept open; remaining batches were skipped."))
                    } else { Err(Failure::closed("SQL Server did not acknowledge cancellation. Reconnect to continue.")) }
                } else { result },
                _ = &mut deadline => {
                    s.attention.cancel();
                    let drained = tokio::time::timeout(Duration::from_secs(5), &mut query).await;
                    break if s.attention.acknowledged() && !matches!(&drained, Ok(Err(e)) if e.closed) {
                        Err(Failure::message("Query exceeded 60 seconds and was stopped. Connection kept open."))
                    } else { Err(Failure::closed("Query timed out and the session could not recover. Reconnect to continue.")) };
                }
            }
        }
    };
    if !matches!(&result,Err(e) if e.closed) {
        *guard = Some(client);
    }
    result
}
async fn catalog(client: &mut MsClient) -> Result<Value, Failure> {
    let rows=client.simple_query(r#"
SELECT o.object_id, s.name AS schema_name, o.name AS table_name, o.type AS kind,
 c.column_id, c.name AS column_name,
 ty.name + CASE WHEN ty.name IN ('varchar','char','varbinary','binary','nvarchar','nchar') THEN '(' + CASE WHEN c.max_length=-1 THEN 'max' ELSE CONVERT(varchar(10), CASE WHEN ty.name IN ('nvarchar','nchar') THEN c.max_length/2 ELSE c.max_length END) END + ')'
 WHEN ty.name IN ('numeric','decimal') THEN '('+CONVERT(varchar(10),c.precision)+','+CONVERT(varchar(10),c.scale)+')' ELSE '' END AS type_name,
 bt.name AS base_type, c.is_nullable, c.is_identity, c.is_computed, c.generated_always_type, c.default_object_id,
 CAST(CASE WHEN bt.name IN ('timestamp','rowversion') THEN 1 ELSE 0 END AS bit) AS version_column,
 CAST(CASE WHEN EXISTS(SELECT 1 FROM sys.indexes i JOIN sys.index_columns ic ON ic.object_id=i.object_id AND ic.index_id=i.index_id WHERE i.object_id=o.object_id AND i.is_primary_key=1 AND ic.column_id=c.column_id) THEN 1 ELSE 0 END AS bit) AS primary_key
FROM sys.objects o JOIN sys.schemas s ON s.schema_id=o.schema_id JOIN sys.columns c ON c.object_id=o.object_id JOIN sys.types ty ON ty.user_type_id=c.user_type_id JOIN sys.types bt ON bt.user_type_id=c.system_type_id
WHERE o.type IN ('U','V') AND c.is_hidden=0 AND o.is_ms_shipped=0 AND HAS_PERMS_BY_NAME(QUOTENAME(s.name)+'.'+QUOTENAME(o.name),'OBJECT','SELECT')=1
ORDER BY s.name,o.name,c.column_id;
"#).await?.into_first_result().await?;
    let mut tables = BTreeMap::<i32, Value>::new();
    for row in rows {
        let object: i32 = row
            .try_get("object_id")?
            .ok_or_else(|| Failure::message("Missing SQL Server object metadata."))?;
        let column: i32 = row
            .try_get("column_id")?
            .ok_or_else(|| Failure::message("Missing SQL Server object metadata."))?;
        let table=tables.entry(object).or_insert_with(||json!({"id":object.to_string(),"schema":row.get::<&str,_>("schema_name"),"name":row.get::<&str,_>("table_name"),"kind":row.get::<&str,_>("kind"),"columns":[]}));
        table["columns"].as_array_mut().unwrap().push(json!({"id":format!("{object}:{column}"),"name":row.get::<&str,_>("column_name"),"type":row.get::<&str,_>("type_name"),"nullable":row.get::<bool,_>("is_nullable"),"generated":row.get::<bool,_>("is_identity").unwrap_or(false)||row.get::<bool,_>("is_computed").unwrap_or(false)||row.get::<u8,_>("generated_always_type").unwrap_or(0)>0||row.get::<bool,_>("version_column").unwrap_or(false),"defaultValue":if row.get::<i32,_>("default_object_id").unwrap_or(0)>0 {"DEFAULT"} else {""},"readOnly":!ms_writable(row.get::<&str,_>("base_type").unwrap_or("")),"primaryKey":row.get::<bool,_>("primary_key")}));
    }
    let rows=client.simple_query("SELECT constraint_object_id,parent_object_id,referenced_object_id,parent_column_id,referenced_column_id FROM sys.foreign_key_columns ORDER BY constraint_object_id,constraint_column_id").await?.into_first_result().await?;
    let mut relations = BTreeMap::<i32, Value>::new();
    for row in rows {
        let id: i32 = row
            .try_get(0)?
            .ok_or_else(|| Failure::message("Missing SQL Server object metadata."))?;
        let source: i32 = row
            .try_get(1)?
            .ok_or_else(|| Failure::message("Missing SQL Server object metadata."))?;
        let target: i32 = row
            .try_get(2)?
            .ok_or_else(|| Failure::message("Missing SQL Server object metadata."))?;
        let sc: i32 = row
            .try_get(3)?
            .ok_or_else(|| Failure::message("Missing SQL Server object metadata."))?;
        let tc: i32 = row
            .try_get(4)?
            .ok_or_else(|| Failure::message("Missing SQL Server object metadata."))?;
        if !tables.contains_key(&source) || !tables.contains_key(&target) {
            continue;
        }
        let relation=relations.entry(id).or_insert_with(||json!({"id":format!("fk:{id}"),"sourceTable":source.to_string(),"targetTable":target.to_string(),"sourceColumns":[],"targetColumns":[]}));
        relation["sourceColumns"]
            .as_array_mut()
            .unwrap()
            .push(json!(format!("{source}:{sc}")));
        relation["targetColumns"]
            .as_array_mut()
            .unwrap()
            .push(json!(format!("{target}:{tc}")));
    }
    let mut functions = Vec::new();
    if let Ok(result) = client.simple_query("SELECT o.object_id, s.name AS schema_name, o.name AS name, CASE o.type WHEN 'P' THEN 'procedure' WHEN 'PC' THEN 'procedure' WHEN 'FN' THEN 'scalar_function' WHEN 'IF' THEN 'inline_table_function' WHEN 'TF' THEN 'table_function' ELSE 'function' END AS kind, OBJECT_DEFINITION(o.object_id) AS definition FROM sys.objects o JOIN sys.schemas s ON s.schema_id = o.schema_id WHERE o.type IN ('P', 'PC', 'FN', 'IF', 'TF') AND o.is_ms_shipped = 0 ORDER BY s.name, o.name").await {
        if let Ok(f_rows) = result.into_first_result().await {
            for row in f_rows {
                if let (Ok(Some(id)), Ok(Some(schema)), Ok(Some(name)), Ok(Some(kind))) = (
                    row.try_get::<i32, _>("object_id"),
                    row.try_get::<&str, _>("schema_name"),
                    row.try_get::<&str, _>("name"),
                    row.try_get::<&str, _>("kind"),
                ) {
                    let definition: Option<&str> = row.try_get("definition").unwrap_or(None);
                    functions.push(json!({
                        "id": id.to_string(),
                        "schema": schema,
                        "name": name,
                        "kind": kind,
                        "definition": definition
                    }));
                }
            }
        }
    }
    let mut schemas = Vec::new();
    if let Ok(result) = client.simple_query("SELECT name FROM sys.schemas WHERE name NOT IN ('guest', 'INFORMATION_SCHEMA', 'sys') AND name NOT LIKE 'db_%' ORDER BY name").await {
        if let Ok(s_rows) = result.into_first_result().await {
            for row in s_rows {
                if let Ok(Some(name)) = row.try_get::<&str, _>("name") {
                    schemas.push(name.to_string());
                }
            }
        }
    }
    Ok(
        json!({"schemas":schemas,"tables":tables.into_values().collect::<Vec<_>>(),"relationships":relations.into_values().collect::<Vec<_>>(),"functions":functions}),
    )
}
async fn metadata(config: Config) -> Result<(String, Value, MsClient), Failure> {
    let mut client = open(config).await?;
    let result = tokio::time::timeout(Duration::from_secs(15), async {
        let row = client
            .simple_query("SELECT CONVERT(varchar(128),SERVERPROPERTY('ProductVersion'))")
            .await?
            .into_row()
            .await?
            .ok_or_else(|| Failure::message("SQL Server returned no version."))?;
        let version = row.get::<&str, _>(0).unwrap_or("").to_string();
        let catalog = catalog(&mut client).await?;
        Ok::<_, Failure>((version, catalog))
    })
    .await
    .map_err(|_| Failure::message("SQL Server schema inspection timed out."))??;
    Ok((result.0, result.1, client))
}
pub async fn ms_test_connection(config: MsConfig, password: String) -> Result<Value, Failure> {
    let (version, _, _) = metadata(options(&config, password)?).await?;
    Ok(json!({"serverVersion":version}))
}
pub async fn ms_connect(
    state: &MsState,
    config: MsConfig,
    password: String,
) -> Result<Value, Failure> {
    let opts = options(&config, password)?;
    connect_options(state, opts, config.read_only).await
}
async fn connect_options(state: &MsState, opts: Config, read_only: bool) -> Result<Value, Failure> {
    let (version, catalog, client) = metadata(opts.clone()).await?;
    let id = uuid::Uuid::new_v4().to_string();
    state.sessions.lock().await.insert(
        id.clone(),
        Arc::new(Session {
            config: opts,
            attention: client.cancellation_handle(),
            stop: Notify::new(),
            client: Mutex::new(Some(client)),
            read_only,
            running: AtomicBool::new(false),
            stop_requested: AtomicBool::new(false),
            cancel: Notify::new(),
        }),
    );
    Ok(json!({"sessionId":id,"serverVersion":version,"catalog":catalog}))
}
pub async fn ms_databases(state: &MsState, session_id: String) -> Result<Vec<String>, Failure> {
    let s = session(state, &session_id).await?;
    // Discovery has its own socket so it never changes the editor's transaction or database.
    let mut client = open(s.config.clone()).await?;
    let rows = client.simple_query("SELECT name FROM sys.databases WHERE state = 0 AND HAS_DBACCESS(name) = 1 ORDER BY name").await?.into_first_result().await?;
    Ok(rows
        .iter()
        .filter_map(|row| row.get::<&str, _>(0).map(str::to_owned))
        .collect())
}
pub async fn ms_open_database(
    state: &MsState,
    session_id: String,
    database: String,
) -> Result<Value, Failure> {
    open_database(state, &session_id, &database).await
}
async fn open_database(
    state: &MsState,
    session_id: &str,
    database: &str,
) -> Result<Value, Failure> {
    if database.is_empty() || database.contains('\0') {
        return Err(Failure::message("Invalid database name."));
    }
    let s = session(state, session_id).await?;
    let mut opts = s.config.clone();
    opts.database(database);
    connect_options(state, opts, s.read_only).await
}
pub async fn ms_disconnect(state: &MsState, session_id: String) -> Result<(), Failure> {
    if let Some(s) = state.sessions.lock().await.remove(&session_id) {
        s.cancel.notify_one();
        s.client.lock().await.take();
    }
    Ok(())
}
pub async fn ms_cancel(state: &MsState, session_id: String) -> Result<(), Failure> {
    let s = session(state, &session_id).await?;
    if s.running.load(Ordering::SeqCst) {
        s.stop_requested.store(true, Ordering::SeqCst);
        if s.attention.cancel() {
            s.stop.notify_one();
        }
    }
    Ok(())
}
pub async fn ms_catalog(state: &MsState, session_id: String) -> Result<Value, Failure> {
    let s = session(state, &session_id).await?;
    let (_, catalog, _) = metadata(s.config.clone()).await?;
    Ok(catalog)
}
/// Native GPUI consumes typed sets directly, without a JSON round-trip or a duplicate first set.
pub async fn ms_query_sets(
    state: &MsState,
    session_id: String,
    sql: String,
) -> Result<Vec<ResultSet>, Failure> {
    let s = session(state, &session_id).await?;
    run(&s, &sql, usize::MAX).await
}
fn ms_writable(kind: &str) -> bool {
    let kind = kind.split('(').next().unwrap_or(kind);
    matches!(
        kind,
        "tinyint"
            | "smallint"
            | "int"
            | "bigint"
            | "real"
            | "float"
            | "decimal"
            | "numeric"
            | "money"
            | "smallmoney"
            | "bit"
            | "varchar"
            | "nvarchar"
            | "char"
            | "nchar"
            | "text"
            | "ntext"
            | "date"
            | "time"
            | "datetime"
            | "smalldatetime"
            | "datetime2"
            | "datetimeoffset"
            | "uniqueidentifier"
            | "binary"
            | "varbinary"
            | "image"
            | "xml"
    )
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn transport_errors_close_the_session() {
        let error = Failure::from(tiberius::error::Error::Io {
            kind: std::io::ErrorKind::ConnectionReset,
            message: "Connection reset".into(),
        });
        assert!(error.closed);
    }
    #[test]
    fn precision_and_nulls() {
        assert_eq!(
            cell(ColumnData::Numeric(Some(
                tiberius::numeric::Numeric::new_with_scale(123400, 4)
            )))
            .unwrap(),
            json!("12.3400")
        );
        assert_eq!(
            cell(ColumnData::I64(Some(9_007_199_254_740_993))).unwrap(),
            json!("9007199254740993")
        );
        assert_eq!(cell(ColumnData::I32(None)).unwrap(), Value::Null);
        assert_eq!(
            cell(ColumnData::Binary(Some(vec![0, 255].into()))).unwrap(),
            json!("0x00FF")
        );
        assert_eq!(
            unique_names(["id", "id", "id (2)"].into_iter().map(str::to_string)),
            vec!["id", "id (2)", "id (2) (2)"]
        );
    }
    #[test]
    fn readonly_blocks_write_batches() {
        for sql in [
            "SELECT 1; DELETE FROM users",
            "SELECT * INTO copy FROM users",
            "WITH c AS (SELECT 1 AS n) DELETE FROM users",
            "EXEC p",
            "BEGIN TRAN; SELECT 1",
            "SELECT NEXT VALUE FOR seq",
            "SELECT * FROM OPENQUERY(link,'DELETE FROM t')",
        ] {
            assert!(query_only(sql).is_err(), "{sql}");
        }
        for sql in [
            "SELECT TOP 10 * FROM dbo.users",
            "WITH c AS (SELECT 1 AS id) SELECT * FROM c",
            "SELECT 'DELETE INTO' AS [UPDATE] /* INSERT */",
            "SELECT 1; SELECT 2",
        ] {
            assert!(query_only(sql).is_ok(), "{sql}");
        }
    }
    #[tokio::test]
    #[ignore = "requires SQLSERVER_TEST_HOST and an available SQL Server; creates session-local temp data only"]
    async fn live_sqlserver_driver() {
        let config = MsConfig {
            auth: std::env::var("SQLSERVER_TEST_AUTH").unwrap_or_else(|_| "sql".into()),
            host: std::env::var("SQLSERVER_TEST_HOST").expect("Set SQLSERVER_TEST_HOST"),
            port: std::env::var("SQLSERVER_TEST_PORT")
                .unwrap_or_else(|_| "1433".into())
                .parse()
                .unwrap(),
            database: std::env::var("SQLSERVER_TEST_DATABASE").unwrap_or_else(|_| "master".into()),
            user: std::env::var("SQLSERVER_TEST_USER").unwrap_or_else(|_| "sa".into()),
            encrypt: true,
            trust_certificate: std::env::var("SQLSERVER_TEST_TRUST_CERT")
                .is_ok_and(|v| v == "true"),
            read_only: false,
        };
        let options = options(
            &config,
            std::env::var("SQLSERVER_TEST_PASSWORD").unwrap_or_default(),
        )
        .unwrap();
        let (version, catalog, client) = metadata(options.clone()).await.unwrap();
        assert!(!version.is_empty());
        assert!(catalog["tables"].is_array());
        let session = Arc::new(Session {
            config: options,
            attention: client.cancellation_handle(),
            stop: Notify::new(),
            client: Mutex::new(Some(client)),
            read_only: false,
            running: AtomicBool::new(false),
            stop_requested: AtomicBool::new(false),
            cancel: Notify::new(),
        });
        let printed = run(
            &session,
            "SET NOCOUNT OFF; PRINT N'Query output QA'; SELECT 1 AS a; SELECT 2 AS b;",
            1000,
        )
        .await
        .unwrap();
        assert_eq!(printed.len(), 2);
        assert!(printed[0].messages.iter().any(|m| m == "Query output QA"));
        assert!(
            printed[0]
                .messages
                .iter()
                .any(|m| m.contains("rows affected"))
        );
        let failure = run(
            &session,
            "SELECT 99 AS before_error; PRINT N'Before error QA'; RAISERROR('Expected QA error',16,1);",
            1000,
        )
        .await
        .unwrap_err();
        assert!(failure.messages.iter().any(|m| m == "Before error QA"));
        assert_eq!(failure.result_sets[0].rows[0]["before_error"], json!(99));
        let clean = run(&session, "SELECT 3 AS c", 1000).await.unwrap();
        assert!(
            !clean[0]
                .messages
                .iter()
                .any(|m| m.contains("Before error QA"))
        );
        let result=run(&session,"SELECT CONVERT(bigint,9007199254740993) AS id, CONVERT(decimal(20,4),12.3400) AS amount, CONVERT(nvarchar(40),N'Xin chào') AS name, NULL AS missing; SELECT 2 AS n;",1000).await.unwrap();
        assert_eq!(result.len(), 2);
        assert_eq!(result[0].rows[0]["id"], json!("9007199254740993"));
        assert_eq!(result[0].rows[0]["amount"], json!("12.3400"));
        assert_eq!(result[0].rows[0]["name"], json!("Xin chào"));
        assert_eq!(result[0].rows[0]["missing"], Value::Null);
        let result = run(
            &session,
            "DECLARE @n int=42; SELECT @n AS n; SELECT 1 AS empty WHERE 1=0;",
            1000,
        )
        .await
        .unwrap();
        assert_eq!(result[0].rows[0]["n"], json!(42));
        assert_eq!(result[1].columns, vec!["empty"]);
        run(&session,"CREATE TABLE #dbplayground_qa(id int PRIMARY KEY); INSERT INTO #dbplayground_qa VALUES(1); BEGIN TRANSACTION; INSERT INTO #dbplayground_qa VALUES(2); ROLLBACK;",1000).await.unwrap();
        let result = run(&session, "SELECT * FROM #dbplayground_qa ORDER BY id", 1000)
            .await
            .unwrap();
        assert_eq!(result[0].rows.len(), 1);
        let result=run(&session,"SELECT TOP (250) ROW_NUMBER() OVER (ORDER BY a.object_id) AS n FROM sys.all_objects a CROSS JOIN sys.all_objects b",100).await.unwrap();
        assert_eq!(result[0].rows.len(), 100);
        assert!(result[0].truncated);
        let error = run(
            &session,
            "SELECT * FROM __dbplayground_missing_table_qa",
            1000,
        )
        .await
        .unwrap_err();
        assert_eq!(error.code, Some(208));
        let mut observer = open(session.config.clone()).await.unwrap();
        let sid = run(&session, "SELECT @@SPID AS session_id", 1)
            .await
            .unwrap()[0]
            .rows[0]["session_id"]
            .as_i64()
            .unwrap() as i32;
        let cancelling = session.clone();
        let handle = tokio::spawn(async move {
            run(&cancelling, "WAITFOR DELAY '00:00:10'; SELECT 1", 1000).await
        });
        tokio::time::sleep(Duration::from_millis(200)).await;
        let cancelled_at = std::time::Instant::now();
        assert!(session.attention.cancel());
        session.stop.notify_one();
        let stopped = tokio::time::timeout(Duration::from_secs(2), handle)
            .await
            .expect("Cancellation must not wait for the 10-second query");
        assert!(!stopped.unwrap().unwrap_err().closed);
        eprintln!("SQLSERVER_CANCEL_MS {}", cancelled_at.elapsed().as_millis());
        assert!(session.client.lock().await.is_some());
        let kept = run(
            &session,
            "SELECT @@SPID AS session_id; SELECT COUNT(*) AS n FROM #dbplayground_qa",
            10,
        )
        .await
        .unwrap();
        assert_eq!(kept[0].rows[0]["session_id"], json!(sid));
        assert_eq!(kept[1].rows[0]["n"], json!(1));
        run(
            &session,
            "SET CONTEXT_INFO 0x123456; BEGIN TRANSACTION; INSERT INTO #dbplayground_qa VALUES(3);",
            10,
        )
        .await
        .unwrap();
        for _ in 0..3 {
            let cancelling = session.clone();
            let handle = tokio::spawn(async move {
                run(&cancelling,"SELECT TOP (20000) REPLICATE(N'x',1000) AS payload FROM sys.all_objects a CROSS JOIN sys.all_objects b; WAITFOR DELAY '00:00:10';",10).await
            });
            tokio::time::sleep(Duration::from_millis(50)).await;
            assert!(session.attention.cancel());
            session.stop.notify_one();
            let failure = tokio::time::timeout(Duration::from_secs(2), handle)
                .await
                .unwrap()
                .unwrap()
                .unwrap_err();
            assert!(!failure.closed, "{}", failure.message);
            let kept = run(&session,"SELECT @@SPID AS sid,CONVERT(varchar(20),SUBSTRING(CONTEXT_INFO(),1,3),1) AS ctx,@@TRANCOUNT AS transactions; SELECT COUNT(*) AS n FROM #dbplayground_qa",10).await.unwrap();
            assert_eq!(kept[0].rows[0]["sid"], json!(sid));
            assert_eq!(kept[0].rows[0]["ctx"], json!("0x123456"));
            assert_eq!(kept[0].rows[0]["transactions"], json!(1));
            assert_eq!(kept[1].rows[0]["n"], json!(2));
        }
        run(
            &session,
            "ROLLBACK; SELECT COUNT(*) AS n FROM #dbplayground_qa",
            10,
        )
        .await
        .unwrap();

        // Verify the server request disappears, rather than only abandoning
        // the client future. The local fixture login has DMV visibility.
        tokio::time::timeout(Duration::from_secs(2), async {
            loop {
                let row = observer
                    .query(
                        "SELECT COUNT(*) FROM sys.dm_exec_requests WHERE session_id=@P1",
                        &[&sid],
                    )
                    .await
                    .unwrap()
                    .into_row()
                    .await
                    .unwrap()
                    .unwrap();
                if row.get::<i32, _>(0) == Some(0) {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
        })
        .await
        .expect("SQL Server must stop the disconnected request");
    }
    #[tokio::test]
    #[ignore = "requires SQLSERVER_TEST_PASSWORD and isolated codex_multidb_qa database"]
    async fn live_sqlserver_database_contexts() {
        let state = MsState::default();
        let config = MsConfig {
            auth: "sql".into(),
            host: "127.0.0.1".into(),
            port: 1433,
            database: "master".into(),
            user: "sa".into(),
            encrypt: true,
            trust_certificate: true,
            read_only: true,
        };
        let opts = options(
            &config,
            std::env::var("SQLSERVER_TEST_PASSWORD").expect("Set SQLSERVER_TEST_PASSWORD"),
        )
        .unwrap();
        let first = connect_options(&state, opts, true).await.unwrap();
        let first_id = first["sessionId"].as_str().unwrap();
        let second = open_database(&state, first_id, "codex_multidb_qa")
            .await
            .unwrap();
        let second_id = second["sessionId"].as_str().unwrap();
        assert_ne!(first_id, second_id);
        let a = session(&state, first_id).await.unwrap();
        let b = session(&state, second_id).await.unwrap();
        assert!(b.read_only);
        let (ra, rb) = tokio::join!(
            run(&a, "SELECT DB_NAME() AS db", 10),
            run(&b, "SELECT DB_NAME() AS db", 10)
        );
        assert_eq!(ra.unwrap()[0].rows[0]["db"], json!("master"));
        assert_eq!(rb.unwrap()[0].rows[0]["db"], json!("codex_multidb_qa"));
        assert!(
            run(&b, "CREATE TABLE forbidden(id integer)", 10)
                .await
                .is_err()
        );
        assert!(
            open_database(&state, first_id, "absent_db_codex_qa")
                .await
                .is_err()
        );
        assert_eq!(
            run(&a, "SELECT DB_NAME() AS db", 10).await.unwrap()[0].rows[0]["db"],
            json!("master")
        );
        assert!(
            second["catalog"]["tables"]
                .as_array()
                .unwrap()
                .iter()
                .any(|t| t["name"] == "database_marker")
        );
        for s in [a, b] {
            s.client.lock().await.take();
        }
    }
    #[tokio::test]
    #[ignore = "read-only benchmark requiring the local AdventureWorks StressTest fixture"]
    async fn live_sqlserver_stress_performance() {
        let config = MsConfig {
            auth: "sql".into(),
            host: std::env::var("SQLSERVER_TEST_HOST").expect("Set SQLSERVER_TEST_HOST"),
            port: std::env::var("SQLSERVER_TEST_PORT")
                .unwrap_or_else(|_| "1433".into())
                .parse()
                .unwrap(),
            database: "AdventureWorksLT2019_Test".into(),
            user: std::env::var("SQLSERVER_TEST_USER").unwrap_or_else(|_| "sa".into()),
            encrypt: true,
            trust_certificate: std::env::var("SQLSERVER_TEST_TRUST_CERT")
                .is_ok_and(|v| v == "true"),
            read_only: true,
        };
        let opts = options(
            &config,
            std::env::var("SQLSERVER_TEST_PASSWORD").unwrap_or_default(),
        )
        .unwrap();
        let start = std::time::Instant::now();
        let (_, catalog, mut client) = metadata(opts).await.unwrap();
        let schema_ms = start.elapsed().as_secs_f64() * 1000.0;
        let tables = catalog["tables"].as_array().unwrap();
        assert!(tables.len() >= 3000, "Seed StressTest first");
        let columns: usize = tables
            .iter()
            .map(|t| t["columns"].as_array().unwrap().len())
            .sum();
        let start = std::time::Instant::now();
        let bytes = serde_json::to_vec(&catalog).unwrap().len();
        let serialize_ms = start.elapsed().as_secs_f64() * 1000.0;
        let mut point_reads = Vec::new();
        let mut wide_reads = Vec::new();
        let mut full_wide_reads = Vec::new();
        for _ in 0..3 {
            let start = std::time::Instant::now();
            let result = collect(
                &mut client,
                "SELECT TOP (3) * FROM StressTest.BigOrders ORDER BY OrderID",
                100,
            )
            .await
            .unwrap();
            point_reads.push(start.elapsed().as_secs_f64() * 1000.0);
            assert_eq!(result[0].rows.len(), 3);
            let start = std::time::Instant::now();
            let result = collect(
                &mut client,
                "SELECT TOP (100) * FROM StressTest.WideRows ORDER BY RowID",
                100,
            )
            .await
            .unwrap();
            wide_reads.push(start.elapsed().as_secs_f64() * 1000.0);
            assert_eq!(result[0].columns.len(), 121);
            assert_eq!(result[0].rows.len(), 100);
            let start = std::time::Instant::now();
            let result = collect(
                &mut client,
                "SELECT TOP (1000) * FROM StressTest.WideRows ORDER BY RowID; SELECT TOP (1000) * FROM StressTest.BigOrders ORDER BY OrderID;",
                1000,
            ).await.unwrap();
            full_wide_reads.push(start.elapsed().as_secs_f64() * 1000.0);
            assert_eq!(result.len(), 2);
            assert_eq!(result[0].columns.len(), 121);
            assert_eq!(result[0].rows.len(), 1000);
            assert_eq!(result[0].rows[999]["RowID"], json!(1000));
            assert_eq!(result[1].rows.len(), 1000);
        }
        eprintln!(
            "STRESS_PERF {}",
            json!({"tables":tables.len(),"columns":columns,"catalogBytes":bytes,"connectAndCatalogMs":schema_ms,"serializeCatalogMs":serialize_ms,"pointReadMs":point_reads,"wideReadMs":wide_reads,"wide1000AndOrders1000Ms":full_wide_reads})
        );
    }
}
