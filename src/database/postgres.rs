use futures_util::TryStreamExt;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use sqlx::{
    Column, ConnectOptions, Connection, Either, Executor, PgPool, Postgres, Row, Statement,
    TypeInfo, ValueRef,
    pool::PoolConnection,
    postgres::{PgConnectOptions, PgPoolOptions, PgSslMode, PgValueFormat},
};
use std::{
    collections::{HashMap, HashSet},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::sync::Mutex;

#[derive(Clone, Default)]
pub struct PgState {
    sessions: Arc<Mutex<HashMap<String, Arc<Session>>>>,
}
struct Running<'a>(&'a AtomicBool, &'a AtomicBool);
impl Drop for Running<'_> {
    fn drop(&mut self) {
        self.1.store(false, Ordering::SeqCst);
        self.0.store(false, Ordering::SeqCst);
    }
}
struct Session {
    pool: PgPool,
    connection: Mutex<Option<PoolConnection<Postgres>>>,
    pid: i32,
    read_only: bool,
    running: AtomicBool,
    cancel_requested: AtomicBool,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PgConfig {
    pub host: String,
    pub port: u16,
    pub database: String,
    pub user: String,
    pub ssl_mode: String,
    pub read_only: bool,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PgFailure {
    pub message: String,
    pub position: Option<usize>,
    pub code: Option<String>,
    pub uncertain: bool,
}
impl From<sqlx::Error> for PgFailure {
    fn from(error: sqlx::Error) -> Self {
        if let Some(db) = error
            .as_database_error()
            .and_then(|e| e.try_downcast_ref::<sqlx::postgres::PgDatabaseError>())
        {
            let position = match db.position() {
                Some(sqlx::postgres::PgErrorPosition::Original(p)) => Some(p),
                _ => None,
            };
            let mut message = db.message().to_string();
            if let Some(hint) = db.hint() {
                message.push_str(&format!("\nHint: {hint}"));
            }
            Self {
                message,
                position,
                code: Some(db.code().to_string()),
                uncertain: false,
            }
        } else {
            Self::message(error.to_string())
        }
    }
}
impl PgFailure {
    fn message(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            position: None,
            code: None,
            uncertain: false,
        }
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PgResult {
    pub columns: Vec<String>,
    pub column_types: Vec<String>,
    pub rows: Vec<Value>,
    pub affected_rows: u64,
    pub truncated: bool,
}
fn unique_columns(names: impl Iterator<Item = String>) -> Vec<String> {
    let mut used = HashSet::new();
    names
        .map(|name| {
            let mut candidate = name.clone();
            let mut n = 2;
            while !used.insert(candidate.clone()) {
                candidate = format!("{name} ({n})");
                n += 1;
            }
            candidate
        })
        .collect()
}
fn text_value(text: &str, kind: &str) -> Value {
    match kind {
        "BOOL" => json!(text == "t" || text == "true"),
        "INT2" | "INT4" | "OID" => text
            .parse::<i64>()
            .map_or_else(|_| json!(text), |n| json!(n)),
        "INT8" => text
            .parse::<i64>()
            .ok()
            .filter(|n| (-9_007_199_254_740_991..=9_007_199_254_740_991).contains(n))
            .map_or_else(|| json!(text), |n| json!(n)),
        // Preserve NUMERIC / arrays / JSON / timestamps and large BIGINT values as text.
        "FLOAT4" | "FLOAT8" => text
            .parse::<f64>()
            .ok()
            .filter(|n| n.is_finite())
            .map_or_else(|| json!(text), |n| json!(n)),
        _ => json!(text),
    }
}
fn first_word(sql: &str) -> String {
    let mut s = sql.trim_start();
    loop {
        if let Some(rest) = s.strip_prefix("--") {
            s = rest
                .split_once('\n')
                .map_or("", |(_, tail)| tail)
                .trim_start();
        } else if let Some(rest) = s.strip_prefix("/*") {
            let mut level = 1;
            let mut i = 0;
            let bytes = rest.as_bytes();
            while i + 1 < bytes.len() && level > 0 {
                if &bytes[i..i + 2] == b"/*" {
                    level += 1;
                    i += 2;
                } else if &bytes[i..i + 2] == b"*/" {
                    level -= 1;
                    i += 2;
                } else {
                    i += 1;
                }
            }
            if level > 0 {
                return String::new();
            }
            s = rest[i..].trim_start();
        } else {
            break;
        }
    }
    s.chars()
        .take_while(|c| c.is_ascii_alphabetic())
        .collect::<String>()
        .to_uppercase()
}
async fn session(state: &PgState, id: &str) -> Result<Arc<Session>, PgFailure> {
    state
        .sessions
        .lock()
        .await
        .get(id)
        .cloned()
        .ok_or_else(|| PgFailure::message("Connection closed. Connect again to continue."))
}
const TABLES: &str = r#"
SELECT COALESCE(json_agg(t ORDER BY t.schema, t.name), '[]'::json) FROM (
SELECT c.oid::text AS id, n.nspname AS schema, c.relname AS name, c.relkind::text AS kind,
 (SELECT COALESCE(json_agg(json_build_object('id', c.oid::text || ':' || a.attnum, 'name', a.attname,
 'type', format_type(a.atttypid, a.atttypmod), 'nullable', NOT a.attnotnull,
 'generated', a.attidentity<>'' OR a.attgenerated<>'', 'defaultValue', COALESCE((SELECT pg_get_expr(d.adbin,d.adrelid) FROM pg_attrdef d WHERE d.adrelid=c.oid AND d.adnum=a.attnum),''),
 'primaryKey', EXISTS (SELECT 1 FROM pg_index i WHERE i.indrelid=c.oid AND i.indisprimary AND a.attnum=ANY(i.indkey))) ORDER BY a.attnum), '[]'::json)
 FROM pg_attribute a WHERE a.attrelid=c.oid AND a.attnum>0 AND NOT a.attisdropped) AS columns
FROM pg_class c JOIN pg_namespace n ON n.oid=c.relnamespace
WHERE c.relkind IN ('r','p','v','m','f') AND n.nspname NOT LIKE 'pg_%' AND n.nspname<>'information_schema'
AND has_table_privilege(c.oid, 'SELECT')) t
"#;
const SCHEMAS: &str = r#"
SELECT COALESCE(json_agg(n.nspname ORDER BY n.nspname), '[]'::json)
FROM pg_namespace n
WHERE n.nspname NOT LIKE 'pg_%' AND n.nspname <> 'information_schema'
"#;
const RELATIONS: &str = r#"
SELECT COALESCE(json_agg(json_build_object('id', c.oid::text, 'sourceTable', c.conrelid::text, 'targetTable', c.confrelid::text,
 'sourceColumns', (SELECT json_agg(c.conrelid::text || ':' || k ORDER BY pos) FROM unnest(c.conkey) WITH ORDINALITY x(k,pos)),
 'targetColumns', (SELECT json_agg(c.confrelid::text || ':' || k ORDER BY pos) FROM unnest(c.confkey) WITH ORDINALITY x(k,pos)))), '[]'::json)
FROM pg_constraint c WHERE c.contype='f'
"#;
const FUNCTIONS: &str = r#"
SELECT COALESCE(json_agg(f ORDER BY f.schema, f.name), '[]'::json) FROM (
SELECT p.oid::text AS id, n.nspname AS schema, p.proname AS name,
 CASE p.prokind WHEN 'p' THEN 'procedure' WHEN 'a' THEN 'aggregate' WHEN 'w' THEN 'window' ELSE 'function' END AS kind,
 pg_get_function_result(p.oid) AS "resultType",
 pg_get_function_arguments(p.oid) AS arguments,
 CASE WHEN l.lanname IN ('sql', 'plpgsql') THEN pg_get_functiondef(p.oid) ELSE NULL END AS definition
FROM pg_proc p
JOIN pg_namespace n ON n.oid = p.pronamespace
LEFT JOIN pg_language l ON l.oid = p.prolang
WHERE n.nspname NOT LIKE 'pg_%' AND n.nspname <> 'information_schema'
AND has_function_privilege(p.oid, 'EXECUTE')) f
"#;
async fn catalog(pool: &PgPool) -> Result<Value, PgFailure> {
    let schemas: Value = sqlx::query_scalar(SCHEMAS)
        .fetch_one(pool)
        .await
        .unwrap_or(json!([]));
    let tables: Value = sqlx::query_scalar(TABLES).fetch_one(pool).await?;
    let relationships: Value = sqlx::query_scalar(RELATIONS).fetch_one(pool).await?;
    let functions: Value = sqlx::query_scalar(FUNCTIONS)
        .fetch_one(pool)
        .await
        .unwrap_or(json!([]));
    Ok(
        json!({"schemas":schemas,"tables":tables,"relationships":relationships,"functions":functions}),
    )
}
pub async fn pg_connect(
    state: &PgState,
    config: PgConfig,
    password: String,
) -> Result<Value, PgFailure> {
    connect(state, config, password).await
}
async fn open_pool(config: &PgConfig, password: &str) -> Result<PgPool, PgFailure> {
    if config.host.trim().is_empty()
        || config.database.trim().is_empty()
        || config.user.trim().is_empty()
        || config.port == 0
    {
        return Err(PgFailure::message(
            "Host, database, user and a valid port are required.",
        ));
    }
    let ssl = match config.ssl_mode.as_str() {
        "verify-full" => PgSslMode::VerifyFull,
        "require" => PgSslMode::Require,
        "disable" => PgSslMode::Disable,
        _ => return Err(PgFailure::message("Invalid SSL mode.")),
    };
    let options = PgConnectOptions::new()
        .host(&config.host)
        .port(config.port)
        .database(&config.database)
        .username(&config.user)
        .password(password)
        .ssl_mode(ssl)
        .application_name("Max Learning")
        .disable_statement_logging();
    let pool = pool_options().connect_with(options.clone()).await;
    let pool = match pool {
        Ok(pool) => pool,
        Err(sqlx::Error::PoolTimedOut) => {
            // Pool acquisition retries connection refusals and hides their cause.
            // Probe directly only on failure so the UI can show the actual error.
            let detail = match tokio::time::timeout(Duration::from_secs(3), options.connect()).await
            {
                Ok(Ok(connection)) => {
                    connection.close().await?;
                    "The server responded, but the connection pool could not initialize. Try again."
                        .to_string()
                }
                Ok(Err(error)) => PgFailure::from(error).message,
                Err(_) => "The server did not respond. Check the host, port, network and firewall."
                    .to_string(),
            };
            return Err(PgFailure::message(format!(
                "Could not connect to PostgreSQL at {}:{}. {} For a local server, ensure PostgreSQL is running and check the SSL setting.",
                config.host, config.port, detail
            )));
        }
        Err(error) => return Err(error.into()),
    };
    Ok(pool)
}
fn pool_options() -> PgPoolOptions {
    PgPoolOptions::new()
        .max_connections(3)
        .acquire_timeout(Duration::from_secs(10))
        .after_connect(|c, _| {
            Box::pin(async move {
                sqlx::query("SET statement_timeout = '60s'")
                    .execute(&mut *c)
                    .await?;
                sqlx::query("SET lock_timeout = '5s'")
                    .execute(&mut *c)
                    .await?;
                sqlx::query("SET standard_conforming_strings = on")
                    .execute(c)
                    .await?;
                Ok(())
            })
        })
}
pub async fn pg_databases(state: &PgState, session_id: String) -> Result<Vec<String>, PgFailure> {
    let s = session(state, &session_id).await?;
    Ok(sqlx::query_scalar("SELECT datname::text FROM pg_database WHERE datallowconn AND NOT datistemplate AND has_database_privilege(oid, 'CONNECT') ORDER BY datname").fetch_all(&s.pool).await?)
}
pub async fn pg_open_database(
    state: &PgState,
    session_id: String,
    database: String,
) -> Result<Value, PgFailure> {
    open_database(state, &session_id, &database).await
}
async fn open_database(
    state: &PgState,
    session_id: &str,
    database: &str,
) -> Result<Value, PgFailure> {
    if database.is_empty() || database.contains('\0') {
        return Err(PgFailure::message("Invalid database name."));
    }
    let source = session(state, session_id).await?;
    let options = (*source.pool.connect_options()).clone().database(database);
    let pool = pool_options().connect_with(options).await?;
    connect_pool(state, pool, source.read_only).await
}
pub async fn pg_test_connection(config: PgConfig, password: String) -> Result<Value, PgFailure> {
    let pool = open_pool(&config, &password).await?;
    let result = async {
        let version: String = sqlx::query_scalar("SHOW server_version")
            .fetch_one(&pool)
            .await?;
        catalog(&pool).await?;
        Ok(json!({"serverVersion": version}))
    }
    .await;
    pool.close().await;
    result
}
async fn connect(state: &PgState, config: PgConfig, password: String) -> Result<Value, PgFailure> {
    let pool = open_pool(&config, &password).await?;
    connect_pool(state, pool, config.read_only).await
}
async fn connect_pool(state: &PgState, pool: PgPool, read_only: bool) -> Result<Value, PgFailure> {
    let mut connection = pool.acquire().await?;
    let pid: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
        .fetch_one(&mut *connection)
        .await?;
    let version: String = sqlx::query_scalar("SHOW server_version")
        .fetch_one(&mut *connection)
        .await?;
    let metadata = catalog(&pool).await?;
    let id = uuid::Uuid::new_v4().to_string();
    state.sessions.lock().await.insert(
        id.clone(),
        Arc::new(Session {
            pool,
            connection: Mutex::new(Some(connection)),
            pid,
            read_only,
            running: AtomicBool::new(false),
            cancel_requested: AtomicBool::new(false),
        }),
    );
    Ok(json!({"sessionId":id,"serverVersion":version,"catalog":metadata}))
}
pub async fn pg_catalog(state: &PgState, session_id: String) -> Result<Value, PgFailure> {
    catalog(&session(state, &session_id).await?.pool).await
}
pub async fn pg_disconnect(state: &PgState, session_id: String) -> Result<(), PgFailure> {
    let entry = state.sessions.lock().await.remove(&session_id);
    if let Some(s) = entry {
        let _ = sqlx::query("SELECT pg_cancel_backend($1)")
            .bind(s.pid)
            .execute(&s.pool)
            .await;
        s.connection.lock().await.take();
        s.pool.close().await;
    }
    Ok(())
}
pub async fn pg_cancel(state: &PgState, session_id: String) -> Result<(), PgFailure> {
    let s = session(state, &session_id).await?;
    if s.running.load(Ordering::SeqCst) {
        s.cancel_requested.store(true, Ordering::SeqCst);
        sqlx::query("SELECT pg_cancel_backend($1)")
            .bind(s.pid)
            .execute(&s.pool)
            .await?;
    }
    Ok(())
}
async fn execute(
    c: &mut sqlx::PgConnection,
    sql: &str,
    limit: usize,
    cancel_requested: &AtomicBool,
) -> Result<PgResult, PgFailure> {
    if cancel_requested.load(Ordering::SeqCst) {
        return Err(PgFailure::message("Query stopped."));
    }
    c.clear_cached_statements().await?;
    let statement = c.prepare(sql).await?; // PostgreSQL rejects multiple statements here; never execute an unparsed batch.
    if cancel_requested.load(Ordering::SeqCst) {
        return Err(PgFailure::message("Query stopped."));
    }
    read_result(c, sql, limit, statement.columns()).await
}
async fn read_result(
    c: &mut sqlx::PgConnection,
    sql: &str,
    limit: usize,
    columns: &[sqlx::postgres::PgColumn],
) -> Result<PgResult, PgFailure> {
    let mut result = PgResult {
        columns: unique_columns(columns.iter().map(|col| col.name().to_owned())),
        column_types: columns
            .iter()
            .map(|col| col.type_info().name().to_owned())
            .collect(),
        rows: Vec::new(),
        affected_rows: 0,
        truncated: false,
    };
    let mut stream = sqlx::raw_sql(sql).fetch_many(&mut *c);
    while let Some(message) = stream.try_next().await? {
        match message {
            Either::Left(done) => result.affected_rows = done.rows_affected(),
            Either::Right(row) => {
                if result.rows.len() >= limit {
                    result.truncated = true;
                    continue;
                }
                if result.rows.is_empty() {
                    result.columns =
                        unique_columns(row.columns().iter().map(|c| c.name().to_string()));
                    result.column_types = row
                        .columns()
                        .iter()
                        .map(|col| col.type_info().name().to_owned())
                        .collect();
                }
                let mut values = Map::new();
                for (i, col) in row.columns().iter().enumerate() {
                    let raw = row.try_get_raw(i)?;
                    let value = if raw.is_null() {
                        Value::Null
                    } else {
                        if raw.format() != PgValueFormat::Text {
                            return Err(PgFailure::message("Unexpected result format."));
                        }
                        text_value(
                            raw.as_str()
                                .map_err(|e| PgFailure::message(e.to_string()))?,
                            col.type_info().name(),
                        )
                    };
                    values.insert(result.columns[i].clone(), value);
                }
                result.rows.push(Value::Object(values));
            }
        }
    }
    Ok(result)
}
async fn preview(
    c: &mut sqlx::PgConnection,
    sql: &str,
    limit: usize,
    cancel_requested: &AtomicBool,
) -> Result<PgResult, PgFailure> {
    if cancel_requested.load(Ordering::SeqCst) {
        return Err(PgFailure::message("Query stopped."));
    }
    c.clear_cached_statements().await?;
    let statement = c.prepare(sql).await?;
    if cancel_requested.load(Ordering::SeqCst) {
        return Err(PgFailure::message("Query stopped."));
    }
    let declaration = format!("DECLARE dbplayground_preview NO SCROLL CURSOR FOR {sql}");
    sqlx::query(&declaration).execute(&mut *c).await?;
    if cancel_requested.load(Ordering::SeqCst) {
        let _ = sqlx::query("CLOSE dbplayground_preview")
            .execute(&mut *c)
            .await;
        return Err(PgFailure::message("Query stopped."));
    }
    let fetch = if limit == usize::MAX {
        "FETCH ALL FROM dbplayground_preview".to_string()
    } else {
        format!(
            "FETCH FORWARD {} FROM dbplayground_preview",
            limit.saturating_add(1)
        )
    };
    let result = read_result(c, &fetch, limit, statement.columns()).await?;
    sqlx::query("CLOSE dbplayground_preview")
        .execute(&mut *c)
        .await?;
    Ok(result)
}
async fn run(s: &Session, sql: &str, limit: usize) -> Result<PgResult, PgFailure> {
    let mut guard = s.connection.lock().await;
    let c = guard
        .as_mut()
        .ok_or_else(|| PgFailure::message("Connection closed."))?;
    s.cancel_requested.store(false, Ordering::SeqCst);
    s.running.store(true, Ordering::SeqCst);
    let _running = Running(&s.running, &s.cancel_requested);
    let result = if s.read_only {
        if !matches!(
            first_word(sql).as_str(),
            "SELECT" | "WITH" | "SHOW" | "EXPLAIN" | "VALUES" | "TABLE"
        ) {
            Err(PgFailure::message(
                "Read-only connection: only queries are allowed. Reconnect with read-only disabled to write.",
            ))
        } else {
            let mut transaction = c.begin().await?;
            sqlx::query("SET TRANSACTION READ ONLY")
                .execute(&mut *transaction)
                .await?;
            let result = if matches!(
                first_word(sql).as_str(),
                "SELECT" | "WITH" | "VALUES" | "TABLE"
            ) {
                preview(&mut transaction, sql, limit, &s.cancel_requested).await
            } else {
                execute(&mut transaction, sql, limit, &s.cancel_requested).await
            };
            let _ = transaction.rollback().await;
            result
        }
    } else {
        execute(c, sql, limit, &s.cancel_requested).await
    };
    result
}
pub async fn pg_query(
    state: &PgState,
    session_id: String,
    sql: String,
    limit: Option<usize>,
) -> Result<PgResult, PgFailure> {
    let s = session(state, &session_id).await?;
    run(&s, &sql, limit.unwrap_or(usize::MAX)).await
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_values() {
        assert_eq!(
            text_value("9007199254740993", "INT8"),
            json!("9007199254740993")
        );
        assert_eq!(text_value("12.3400", "NUMERIC"), json!("12.3400"));
        assert_eq!(text_value("t", "BOOL"), json!(true));
        assert_eq!(text_value("42", "INT4"), json!(42));
    }
    #[test]
    fn comment_prefixes() {
        assert_eq!(first_word(" /* x /* y */ z */ -- a\n SELECT 1"), "SELECT");
        assert_eq!(first_word("COMMIT; DELETE FROM a"), "COMMIT");
    }
    #[test]
    fn unique_names() {
        assert_eq!(
            unique_columns(["id", "id", "id (2)", "id"].into_iter().map(String::from)),
            ["id", "id (2)", "id (2) (2)", "id (3)"]
        );
    }
    #[tokio::test]
    async fn refused_connection_reports_endpoint() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        drop(listener);
        let config = PgConfig {
            host: "127.0.0.1".into(),
            port,
            database: "postgres".into(),
            user: "postgres".into(),
            ssl_mode: "disable".into(),
            read_only: true,
        };
        let error = open_pool(&config, "").await.err().unwrap();
        assert!(error.message.contains(&format!("127.0.0.1:{port}")));
        assert!(error.message.contains("refused"));
        assert!(!error.message.contains("pool timed out"));
    }
    #[tokio::test]
    #[ignore = "requires PostgreSQL fixture on localhost:55439"]
    async fn live_postgres_driver() {
        let state = PgState::default();
        let config = PgConfig {
            host: "127.0.0.1".into(),
            port: 55439,
            database: "playground_qa".into(),
            user: "postgres".into(),
            ssl_mode: "disable".into(),
            read_only: true,
        };
        let tested = pg_test_connection(config.clone(), "playground_qa_only".into())
            .await
            .unwrap();
        assert!(tested["serverVersion"].as_str().is_some());
        assert!(state.sessions.lock().await.is_empty());
        assert!(
            pg_test_connection(config.clone(), "incorrect-password".into())
                .await
                .is_err()
        );
        let info = connect(&state, config, "playground_qa_only".into())
            .await
            .unwrap();
        let s = session(&state, info["sessionId"].as_str().unwrap())
            .await
            .unwrap();
        assert!(
            info["catalog"]["tables"]
                .as_array()
                .unwrap()
                .iter()
                .any(|t| t["schema"] == "sales" && t["name"] == "customers")
        );
        let result = run(
            &s,
            "SELECT id, total, NULL::text AS missing FROM public.orders",
            1000,
        )
        .await
        .unwrap();
        assert_eq!(result.rows[0]["id"], json!("9007199254740993"));
        assert_eq!(result.rows[0]["total"], json!("123.4500"));
        assert_eq!(result.rows[0]["missing"], Value::Null);
        let result = run(
            &s,
            "SELECT * FROM public.customers ORDER BY id LIMIT 101",
            100,
        )
        .await
        .unwrap();
        assert_eq!(result.rows.len(), 100);
        assert!(result.truncated);
        assert!(run(&s, "DELETE FROM public.customers", 100).await.is_err());
        let error=run(&s,"WITH inserted AS (INSERT INTO public.customers(id,name) VALUES (9999,'blocked') RETURNING *) SELECT * FROM inserted",100).await.err().unwrap();
        assert!(matches!(
            error.code.as_deref(),
            Some("25006") | Some("0A000")
        ));
        let error = run(&s, "SELECT * FROM nonexistent_table", 100)
            .await
            .err()
            .unwrap();
        assert_eq!(error.code.as_deref(), Some("42P01"));
        assert!(error.position.is_some());
        assert!(
            run(&s, "SELECT 1; DELETE FROM public.customers", 100)
                .await
                .is_err()
        );
        let result = run(&s, "SELECT count(*) AS count FROM public.customers", 100)
            .await
            .unwrap();
        assert_eq!(result.rows[0]["count"], json!(230));

        let (slow, _) = tokio::join!(run(&s, "SELECT pg_sleep(10)", 100), async {
            tokio::time::sleep(Duration::from_millis(150)).await;
            sqlx::query("SELECT pg_cancel_backend($1)")
                .bind(s.pid)
                .execute(&s.pool)
                .await
                .unwrap();
        });
        assert_eq!(slow.err().unwrap().code.as_deref(), Some("57014"));
        assert!(run(&s, "SELECT 1", 100).await.is_ok());
        let empty = run(&s, "SELECT id FROM public.customers WHERE false", 100)
            .await
            .unwrap();
        assert!(empty.rows.is_empty());
        assert_eq!(empty.columns, vec!["id"]);
        let limited = run(&s, "SELECT n FROM generate_series(1,1000000) n", 10)
            .await
            .unwrap();
        assert_eq!(limited.rows.len(), 10);
        assert!(limited.truncated);

        let write_config = PgConfig {
            host: "127.0.0.1".into(),
            port: 55439,
            database: "playground_qa".into(),
            user: "postgres".into(),
            ssl_mode: "disable".into(),
            read_only: false,
        };
        let info = connect(&state, write_config, "playground_qa_only".into())
            .await
            .unwrap();
        let writer = session(&state, info["sessionId"].as_str().unwrap())
            .await
            .unwrap();
        run(&writer, "CREATE TEMP TABLE driver_test(id integer)", 100)
            .await
            .unwrap();
        let result = run(&writer, "INSERT INTO driver_test VALUES (1),(2)", 100)
            .await
            .unwrap();
        assert_eq!(result.affected_rows, 2);
        run(&writer, "BEGIN", 100).await.unwrap();
        run(&writer, "INSERT INTO driver_test VALUES (3)", 100)
            .await
            .unwrap();
        run(&writer, "ROLLBACK", 100).await.unwrap();
        let result = run(&writer, "SELECT count(*) AS count FROM driver_test", 100)
            .await
            .unwrap();
        assert_eq!(result.rows[0]["count"], json!(2));
        writer.connection.lock().await.take();
        writer.pool.close().await;
        s.connection.lock().await.take();
        s.pool.close().await;
    }
    #[tokio::test]
    #[ignore = "requires disposable PostgreSQL fixture on localhost:55440"]
    async fn live_postgres_database_contexts() {
        let state = PgState::default();
        let config = PgConfig {
            host: "127.0.0.1".into(),
            port: 55440,
            database: "postgres".into(),
            user: "postgres".into(),
            ssl_mode: "disable".into(),
            read_only: true,
        };
        let first = connect(&state, config, "multidb_qa_only".into())
            .await
            .unwrap();
        let first_id = first["sessionId"].as_str().unwrap();
        let second = open_database(&state, first_id, "analytics_qa")
            .await
            .unwrap();
        let second_id = second["sessionId"].as_str().unwrap();
        assert_ne!(first_id, second_id);
        let a = session(&state, first_id).await.unwrap();
        let b = session(&state, second_id).await.unwrap();
        assert!(b.read_only);
        let (ra, rb) = tokio::join!(
            run(&a, "SELECT current_database() AS db", 10),
            run(&b, "SELECT current_database() AS db", 10)
        );
        assert_eq!(ra.unwrap().rows[0]["db"], json!("postgres"));
        assert_eq!(rb.unwrap().rows[0]["db"], json!("analytics_qa"));
        assert!(
            run(&b, "CREATE TABLE forbidden(id integer)", 10)
                .await
                .is_err()
        );
        assert!(
            open_database(&state, first_id, "absent_db_qa")
                .await
                .is_err()
        );
        assert_eq!(
            run(&a, "SELECT current_database() AS db", 10)
                .await
                .unwrap()
                .rows[0]["db"],
            json!("postgres")
        );
        assert!(
            second["catalog"]["tables"]
                .as_array()
                .unwrap()
                .iter()
                .any(|t| t["name"] == "database_marker")
        );
        for s in [a, b] {
            s.connection.lock().await.take();
            s.pool.close().await;
        }
    }
}
