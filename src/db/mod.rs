pub mod redis;
pub mod sql;

use std::future::Future;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow};
use futures::StreamExt;
use serde::{Deserialize, Serialize};
use sqlx::mysql::{MySqlConnectOptions, MySqlPool, MySqlPoolOptions, MySqlQueryResult, MySqlRow};
use sqlx::postgres::{PgConnectOptions, PgPool, PgPoolOptions, PgQueryResult, PgRow};
use sqlx::sqlite::{
    SqliteConnectOptions, SqlitePool, SqlitePoolOptions, SqliteQueryResult, SqliteRow,
};
use sqlx::types::chrono::{DateTime, NaiveDate, NaiveDateTime, NaiveTime, Utc};
use sqlx::types::{BigDecimal, Json, Uuid};
use sqlx::{Column, Database, Either, Executor, Pool, Row, Sqlite, TypeInfo, ValueRef};

/// Maximum number of rows fetched for a single result set.
pub const FETCH_LIMIT: usize = 5000;

static RUNTIME: OnceLock<tokio::runtime::Runtime> = OnceLock::new();

fn runtime() -> &'static tokio::runtime::Runtime {
    RUNTIME.get_or_init(|| {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .thread_name("dbhub-db")
            .build()
            .expect("failed to start database runtime")
    })
}

/// Run a database future on the internal Tokio runtime and await its result
/// from GPUI's executor.
pub fn drive<F, T>(future: F) -> impl Future<Output = T>
where
    F: Future<Output = T> + Send + 'static,
    T: Send + 'static,
{
    let (tx, rx) = futures::channel::oneshot::channel();
    runtime().spawn(async move {
        let _ = tx.send(future.await);
    });
    async move { rx.await.expect("database worker stopped unexpectedly") }
}

pub fn spawn_background<F>(future: F)
where
    F: Future<Output = ()> + Send + 'static,
{
    runtime().spawn(future);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Engine {
    Sqlite,
    Postgres,
    MySql,
    Redis,
}

impl Engine {
    pub const ALL: [Engine; 4] = [
        Engine::Sqlite,
        Engine::Postgres,
        Engine::MySql,
        Engine::Redis,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Engine::Sqlite => "SQLite",
            Engine::Postgres => "PostgreSQL",
            Engine::MySql => "MySQL / MariaDB",
            Engine::Redis => "Redis",
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            Engine::Sqlite => "SQLite",
            Engine::Postgres => "PostgreSQL",
            Engine::MySql => "MySQL",
            Engine::Redis => "Redis",
        }
    }

    pub fn badge_letter(self) -> &'static str {
        match self {
            Engine::Sqlite => "S",
            Engine::Postgres => "P",
            Engine::MySql => "M",
            Engine::Redis => "R",
        }
    }

    pub fn default_port(self) -> u16 {
        match self {
            Engine::Sqlite => 0,
            Engine::Postgres => 5432,
            Engine::MySql => 3306,
            Engine::Redis => 6379,
        }
    }
}

impl std::fmt::Display for Engine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.label())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ConnectionConfig {
    #[serde(default)]
    pub name: String,
    pub engine: Engine,
    /// File path for SQLite, database name for server SQL engines, DB index for Redis.
    #[serde(default)]
    pub database: String,
    #[serde(default)]
    pub host: String,
    #[serde(default)]
    pub port: u16,
    #[serde(default)]
    pub username: String,
    #[serde(default)]
    pub password: String,
}

impl ConnectionConfig {
    pub fn new(engine: Engine) -> Self {
        let mut config = Self {
            name: String::new(),
            engine,
            database: String::new(),
            host: String::new(),
            port: engine.default_port(),
            username: String::new(),
            password: String::new(),
        };

        match engine {
            Engine::Sqlite => {}
            Engine::Postgres => {
                config.host = "localhost".into();
                config.username = "postgres".into();
                config.database = "postgres".into();
            }
            Engine::MySql => {
                config.host = "localhost".into();
                config.username = "root".into();
            }
            Engine::Redis => {
                config.host = "localhost".into();
                config.database = "0".into();
            }
        }

        config
    }

    pub fn endpoint(&self) -> String {
        match self.engine {
            Engine::Sqlite => {
                if self.database.trim().is_empty() {
                    "no database file".to_string()
                } else {
                    self.database.clone()
                }
            }
            Engine::Redis => {
                let host = if self.host.trim().is_empty() {
                    "localhost"
                } else {
                    self.host.trim()
                };
                let port = if self.port == 0 { 6379 } else { self.port };
                let db = if self.database.trim().is_empty() {
                    "0"
                } else {
                    self.database.trim()
                };
                format!("{host}:{port}/{db}")
            }
            _ => {
                let host = if self.host.trim().is_empty() {
                    "localhost"
                } else {
                    self.host.trim()
                };
                let port = if self.port == 0 {
                    self.engine.default_port()
                } else {
                    self.port
                };
                let user = if self.username.trim().is_empty() {
                    String::new()
                } else {
                    format!("{}@", self.username.trim())
                };
                let database = if self.database.trim().is_empty() {
                    String::new()
                } else {
                    format!("/{}", self.database.trim())
                };
                format!("{user}{host}:{port}{database}")
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CellKind {
    Null,
    Number,
    Text,
    Bool,
    Temporal,
    Binary,
    Json,
    Other,
}

#[derive(Clone, Debug)]
pub struct Cell {
    pub text: String,
    pub kind: CellKind,
}

impl Cell {
    fn null() -> Self {
        Self {
            text: "NULL".into(),
            kind: CellKind::Null,
        }
    }

    fn number(value: impl std::fmt::Display) -> Self {
        Self {
            text: truncate_text(value.to_string()),
            kind: CellKind::Number,
        }
    }

    fn boolean(value: bool) -> Self {
        Self {
            text: if value { "true" } else { "false" }.into(),
            kind: CellKind::Bool,
        }
    }

    fn temporal(value: impl std::fmt::Display) -> Self {
        Self {
            text: truncate_text(value.to_string()),
            kind: CellKind::Temporal,
        }
    }

    fn text_with_kind(text: String, kind: CellKind) -> Self {
        Self {
            text: truncate_text(text),
            kind,
        }
    }

    fn text(value: String, type_name: &str) -> Self {
        let kind = if type_name.to_ascii_uppercase().contains("JSON") {
            CellKind::Json
        } else {
            CellKind::Text
        };
        Self::text_with_kind(value, kind)
    }

    fn json(value: serde_json::Value) -> Self {
        Self::text_with_kind(value.to_string(), CellKind::Json)
    }

    fn binary(bytes: &[u8]) -> Self {
        let shown: Vec<String> = bytes.iter().take(24).map(|b| format!("{b:02X}")).collect();
        let mut text = format!("x'{}'", shown.join(""));
        if bytes.len() > shown.len() {
            text.push_str(&format!("… ({} bytes)", bytes.len()));
        } else {
            text.push_str(&format!(" ({} bytes)", bytes.len()));
        }
        Self {
            text,
            kind: CellKind::Binary,
        }
    }

    fn unsupported(type_name: &str) -> Self {
        Self {
            text: format!("<{type_name}>"),
            kind: CellKind::Other,
        }
    }
}

fn truncate_text(text: String) -> String {
    const MAX_CHARS: usize = 400;
    if text.chars().count() > MAX_CHARS {
        let mut truncated: String = text.chars().take(MAX_CHARS).collect();
        truncated.push('…');
        truncated
    } else {
        text
    }
}

#[derive(Clone, Debug)]
pub struct ColumnInfo {
    pub name: String,
    pub type_name: String,
}

#[derive(Clone, Debug)]
pub struct ColumnDef {
    pub name: String,
    pub data_type: String,
    pub nullable: bool,
    pub primary_key: bool,
    pub default: Option<String>,
}

#[derive(Clone, Debug)]
pub struct TableInfo {
    pub schema: Option<String>,
    pub name: String,
    pub is_view: bool,
    pub columns: Vec<ColumnDef>,
    /// Identifier already quoted for the owning engine.
    pub qualified_name: String,
}

impl TableInfo {
    pub fn display_name(&self) -> String {
        match &self.schema {
            Some(schema) if schema != "public" => format!("{schema}.{}", self.name),
            _ => self.name.clone(),
        }
    }

    pub fn primary_keys(&self) -> Vec<&ColumnDef> {
        self.columns
            .iter()
            .filter(|column| column.primary_key)
            .collect()
    }
}

#[derive(Clone, Debug)]
pub struct QueryOutput {
    pub columns: Vec<ColumnInfo>,
    pub rows: Vec<Vec<Cell>>,
    pub truncated: bool,
    pub has_grid: bool,
    pub statements: usize,
    pub returned_rows: usize,
    pub affected_rows: u64,
    pub elapsed_ms: u64,
}

#[derive(Clone)]
pub enum DbClient {
    Sqlite(SqlitePool),
    Postgres(PgPool),
    MySql(MySqlPool),
}

impl DbClient {
    pub async fn connect(config: &ConnectionConfig) -> Result<Self> {
        match config.engine {
            Engine::Sqlite => {
                let path = config.database.trim();
                if path.is_empty() {
                    return Err(anyhow!("SQLite database file path is required"));
                }
                let options = SqliteConnectOptions::new()
                    .filename(path)
                    .create_if_missing(true)
                    .foreign_keys(true);
                let pool = SqlitePoolOptions::new()
                    .max_connections(1)
                    .acquire_timeout(Duration::from_secs(10))
                    .connect_with(options)
                    .await
                    .with_context(|| format!("Failed to open SQLite database at {path}"))?;
                Ok(DbClient::Sqlite(pool))
            }
            Engine::Postgres => {
                let host = if config.host.trim().is_empty() {
                    "localhost"
                } else {
                    config.host.trim()
                };
                let port = if config.port == 0 { 5432 } else { config.port };
                let mut options = PgConnectOptions::new().host(host).port(port);
                if !config.username.trim().is_empty() {
                    options = options.username(config.username.trim());
                }
                if !config.password.is_empty() {
                    options = options.password(&config.password);
                }
                let database = if config.database.trim().is_empty() {
                    "postgres"
                } else {
                    config.database.trim()
                };
                options = options.database(database);

                let pool = PgPoolOptions::new()
                    .max_connections(3)
                    .acquire_timeout(Duration::from_secs(10))
                    .connect_with(options)
                    .await
                    .with_context(|| format!("Failed to connect to PostgreSQL at {host}:{port}"))?;
                Ok(DbClient::Postgres(pool))
            }
            Engine::MySql => {
                let host = if config.host.trim().is_empty() {
                    "localhost"
                } else {
                    config.host.trim()
                };
                let port = if config.port == 0 { 3306 } else { config.port };
                let mut options = MySqlConnectOptions::new().host(host).port(port);
                if !config.username.trim().is_empty() {
                    options = options.username(config.username.trim());
                }
                if !config.password.is_empty() {
                    options = options.password(&config.password);
                }
                if !config.database.trim().is_empty() {
                    options = options.database(config.database.trim());
                }

                let pool = MySqlPoolOptions::new()
                    .max_connections(3)
                    .acquire_timeout(Duration::from_secs(10))
                    .connect_with(options)
                    .await
                    .with_context(|| format!("Failed to connect to MySQL at {host}:{port}"))?;
                Ok(DbClient::MySql(pool))
            }
            Engine::Redis => Err(anyhow!("Redis connections are handled by the Redis client")),
        }
    }

    pub async fn close(self) {
        match self {
            DbClient::Sqlite(pool) => pool.close().await,
            DbClient::Postgres(pool) => pool.close().await,
            DbClient::MySql(pool) => pool.close().await,
        }
    }

    pub async fn fetch_schema(&self) -> Result<Vec<TableInfo>> {
        match self {
            DbClient::Sqlite(pool) => sqlite_schema(pool).await,
            DbClient::Postgres(pool) => postgres_schema(pool).await,
            DbClient::MySql(pool) => mysql_schema(pool).await,
        }
    }

    pub async fn execute(&self, sql_text: &str) -> Result<QueryOutput> {
        match self {
            DbClient::Sqlite(pool) => execute_with_pool::<Sqlite>(pool, sql_text).await,
            DbClient::Postgres(pool) => execute_with_pool::<sqlx::Postgres>(pool, sql_text).await,
            DbClient::MySql(pool) => execute_with_pool::<sqlx::MySql>(pool, sql_text).await,
        }
    }
}

async fn execute_with_pool<DB>(pool: &Pool<DB>, sql_text: &str) -> Result<QueryOutput>
where
    DB: RowFormatter,
    for<'c> &'c mut DB::Connection: Executor<'c, Database = DB>,
{
    let statements = sql::split_statements(sql_text);
    if statements.is_empty() {
        return Err(anyhow!("No SQL statement to execute"));
    }

    let started = Instant::now();
    let mut last_columns: Vec<ColumnInfo> = Vec::new();
    let mut last_rows: Vec<Vec<Cell>> = Vec::new();
    let mut has_grid = false;
    let mut truncated = false;
    let mut returned_rows: usize = 0;
    let mut affected_rows: u64 = 0;
    let mut any_affected = false;

    // Every statement of one run shares a connection, so explicit transactions
    // and session state (temp tables, `SET @var`) behave as expected.
    let mut connection = pool
        .acquire()
        .await
        .context("Failed to acquire a database connection")?;
    let connection: &mut DB::Connection = &mut connection;

    for statement in &statements {
        let mut result = run_statement::<DB>(&mut *connection, statement, FETCH_LIMIT)
            .await
            .with_context(|| format!("Failed to execute: {}", preview_statement(statement)))?;

        let mut row_query = looks_like_row_query(statement) || !result.columns.is_empty();
        if row_query && result.columns.is_empty() {
            if let Ok(columns) = describe_columns_on::<DB>(&mut *connection, statement).await
                && !columns.is_empty()
            {
                result.columns = columns;
            }
        }

        if !result.columns.is_empty() {
            row_query = true;
            has_grid = true;
            returned_rows = result.total_rows;
            truncated = result.truncated;
            last_columns = result.columns;
            last_rows = result.rows;
        }

        if !row_query
            && let Some(affected) = result.rows_affected
            && affected > 0
        {
            any_affected = true;
            affected_rows += affected;
        }
    }

    let elapsed_ms = started.elapsed().as_millis() as u64;

    Ok(QueryOutput {
        columns: last_columns,
        rows: last_rows,
        truncated,
        has_grid,
        statements: statements.len(),
        returned_rows: if has_grid { returned_rows } else { 0 },
        affected_rows: if any_affected { affected_rows } else { 0 },
        elapsed_ms,
    })
}

struct StatementResult {
    columns: Vec<ColumnInfo>,
    rows: Vec<Vec<Cell>>,
    total_rows: usize,
    rows_affected: Option<u64>,
    truncated: bool,
}

trait RowFormatter: Database + Sized {
    fn format_row(row: &Self::Row) -> Vec<Cell>;
    fn rows_affected(result: &Self::QueryResult) -> u64;
}

impl RowFormatter for Sqlite {
    fn format_row(row: &SqliteRow) -> Vec<Cell> {
        (0..row.len())
            .map(|idx| format_sqlite_cell(row, idx))
            .collect()
    }

    fn rows_affected(result: &SqliteQueryResult) -> u64 {
        result.rows_affected()
    }
}

impl RowFormatter for sqlx::Postgres {
    fn format_row(row: &PgRow) -> Vec<Cell> {
        (0..row.len())
            .map(|idx| format_postgres_cell(row, idx))
            .collect()
    }

    fn rows_affected(result: &PgQueryResult) -> u64 {
        result.rows_affected()
    }
}

impl RowFormatter for sqlx::MySql {
    fn format_row(row: &MySqlRow) -> Vec<Cell> {
        (0..row.len())
            .map(|idx| format_mysql_cell(row, idx))
            .collect()
    }

    fn rows_affected(result: &MySqlQueryResult) -> u64 {
        result.rows_affected()
    }
}

async fn run_statement<DB>(
    connection: &mut DB::Connection,
    statement: &str,
    max_rows: usize,
) -> std::result::Result<StatementResult, sqlx::Error>
where
    DB: RowFormatter,
    for<'c> &'c mut DB::Connection: Executor<'c, Database = DB>,
{
    let mut stream = (&mut *connection).fetch_many(sqlx::raw_sql(statement));
    let mut columns: Vec<ColumnInfo> = Vec::new();
    let mut rows: Vec<Vec<Cell>> = Vec::new();
    let mut total_rows = 0usize;
    let mut rows_affected: Option<u64> = None;
    let mut truncated = false;

    while let Some(item) = stream.next().await {
        match item? {
            Either::Left(result) => {
                rows_affected = Some(DB::rows_affected(&result));
            }
            Either::Right(row) => {
                if columns.is_empty() {
                    columns = row
                        .columns()
                        .iter()
                        .map(|column| ColumnInfo {
                            name: column.name().to_string(),
                            type_name: column.type_info().name().to_string(),
                        })
                        .collect();
                }
                if rows.len() < max_rows {
                    total_rows += 1;
                    rows.push(DB::format_row(&row));
                } else {
                    truncated = true;
                    break;
                }
            }
        }
    }

    Ok(StatementResult {
        columns,
        rows,
        total_rows,
        rows_affected,
        truncated,
    })
}

async fn describe_columns_on<DB>(
    connection: &mut DB::Connection,
    statement: &str,
) -> std::result::Result<Vec<ColumnInfo>, sqlx::Error>
where
    DB: Database,
    for<'c> &'c mut DB::Connection: Executor<'c, Database = DB>,
{
    let describe = (&mut *connection).describe(statement).await?;
    Ok(describe
        .columns()
        .iter()
        .map(|column| ColumnInfo {
            name: column.name().to_string(),
            type_name: column.type_info().name().to_string(),
        })
        .collect())
}

fn sqlite_cell_is_null(row: &SqliteRow, idx: usize) -> bool {
    row.try_get_raw(idx)
        .map(|value| value.is_null())
        .unwrap_or(true)
}

fn postgres_cell_is_null(row: &PgRow, idx: usize) -> bool {
    row.try_get_raw(idx)
        .map(|value| value.is_null())
        .unwrap_or(true)
}

fn mysql_cell_is_null(row: &MySqlRow, idx: usize) -> bool {
    row.try_get_raw(idx)
        .map(|value| value.is_null())
        .unwrap_or(true)
}

fn format_sqlite_cell(row: &SqliteRow, idx: usize) -> Cell {
    if sqlite_cell_is_null(row, idx) {
        return Cell::null();
    }
    let type_name = row.columns()[idx].type_info().name().to_string();

    if let Ok(value) = row.try_get::<i64, _>(idx) {
        return Cell::number(value);
    }
    if let Ok(value) = row.try_get::<f64, _>(idx) {
        return Cell::number(value);
    }
    if let Ok(value) = row.try_get::<bool, _>(idx) {
        return Cell::boolean(value);
    }
    if let Ok(value) = row.try_get::<String, _>(idx) {
        return Cell::text(value, &type_name);
    }
    if let Ok(value) = row.try_get::<Vec<u8>, _>(idx) {
        return Cell::binary(&value);
    }
    if let Ok(value) = row.try_get::<NaiveDateTime, _>(idx) {
        return Cell::temporal(value);
    }
    if let Ok(value) = row.try_get::<DateTime<Utc>, _>(idx) {
        return Cell::temporal(value);
    }
    if let Ok(value) = row.try_get::<NaiveDate, _>(idx) {
        return Cell::temporal(value);
    }
    if let Ok(value) = row.try_get::<NaiveTime, _>(idx) {
        return Cell::temporal(value);
    }
    if let Ok(value) = row.try_get::<Uuid, _>(idx) {
        return Cell::text_with_kind(value.to_string(), CellKind::Text);
    }
    if let Ok(value) = row.try_get::<Json<serde_json::Value>, _>(idx) {
        return Cell::json(value.0);
    }

    Cell::unsupported(&type_name)
}

fn format_postgres_cell(row: &PgRow, idx: usize) -> Cell {
    if postgres_cell_is_null(row, idx) {
        return Cell::null();
    }
    let type_name = row.columns()[idx].type_info().name().to_string();
    let upper = type_name.to_ascii_uppercase();
    let bool_type = upper == "BOOL" || upper == "BOOLEAN";

    if bool_type && let Ok(value) = row.try_get::<bool, _>(idx) {
        return Cell::boolean(value);
    }
    if let Ok(value) = row.try_get::<i64, _>(idx) {
        return Cell::number(value);
    }
    if let Ok(value) = row.try_get::<i32, _>(idx) {
        return Cell::number(value);
    }
    if let Ok(value) = row.try_get::<i16, _>(idx) {
        return Cell::number(value);
    }
    if let Ok(value) = row.try_get::<f64, _>(idx) {
        return Cell::number(value);
    }
    if let Ok(value) = row.try_get::<f32, _>(idx) {
        return Cell::number(value);
    }
    if !bool_type && let Ok(value) = row.try_get::<bool, _>(idx) {
        return Cell::boolean(value);
    }
    if let Ok(value) = row.try_get::<String, _>(idx) {
        return Cell::text(value, &type_name);
    }
    if let Ok(value) = row.try_get::<Vec<String>, _>(idx) {
        return Cell::text_with_kind(format!("{{{}}}", value.join(",")), CellKind::Text);
    }
    if let Ok(value) = row.try_get::<Vec<i64>, _>(idx) {
        let joined = value
            .iter()
            .map(|v| v.to_string())
            .collect::<Vec<_>>()
            .join(",");
        return Cell::text_with_kind(format!("{{{joined}}}"), CellKind::Text);
    }
    if let Ok(value) = row.try_get::<Vec<i32>, _>(idx) {
        let joined = value
            .iter()
            .map(|v| v.to_string())
            .collect::<Vec<_>>()
            .join(",");
        return Cell::text_with_kind(format!("{{{joined}}}"), CellKind::Text);
    }
    if let Ok(value) = row.try_get::<Vec<u8>, _>(idx) {
        return Cell::binary(&value);
    }
    if let Ok(value) = row.try_get::<NaiveDateTime, _>(idx) {
        return Cell::temporal(value);
    }
    if let Ok(value) = row.try_get::<DateTime<Utc>, _>(idx) {
        return Cell::temporal(value);
    }
    if let Ok(value) = row.try_get::<NaiveDate, _>(idx) {
        return Cell::temporal(value);
    }
    if let Ok(value) = row.try_get::<NaiveTime, _>(idx) {
        return Cell::temporal(value);
    }
    if let Ok(value) = row.try_get::<BigDecimal, _>(idx) {
        return Cell::number(value);
    }
    if let Ok(value) = row.try_get::<Uuid, _>(idx) {
        return Cell::text_with_kind(value.to_string(), CellKind::Text);
    }
    if let Ok(value) = row.try_get::<Json<serde_json::Value>, _>(idx) {
        return Cell::json(value.0);
    }

    Cell::unsupported(&type_name)
}

fn format_mysql_cell(row: &MySqlRow, idx: usize) -> Cell {
    if mysql_cell_is_null(row, idx) {
        return Cell::null();
    }
    let type_name = row.columns()[idx].type_info().name().to_string();
    let bool_type = type_name.eq_ignore_ascii_case("BOOLEAN");

    if bool_type && let Ok(value) = row.try_get::<bool, _>(idx) {
        return Cell::boolean(value);
    }
    if let Ok(value) = row.try_get::<i64, _>(idx) {
        return Cell::number(value);
    }
    if let Ok(value) = row.try_get::<u64, _>(idx) {
        return Cell::number(value);
    }
    if let Ok(value) = row.try_get::<f64, _>(idx) {
        return Cell::number(value);
    }
    if !bool_type && let Ok(value) = row.try_get::<bool, _>(idx) {
        return Cell::boolean(value);
    }
    if let Ok(value) = row.try_get::<String, _>(idx) {
        return Cell::text(value, &type_name);
    }
    if let Ok(value) = row.try_get::<Vec<u8>, _>(idx) {
        return Cell::binary(&value);
    }
    if let Ok(value) = row.try_get::<NaiveDateTime, _>(idx) {
        return Cell::temporal(value);
    }
    if let Ok(value) = row.try_get::<DateTime<Utc>, _>(idx) {
        return Cell::temporal(value);
    }
    if let Ok(value) = row.try_get::<NaiveDate, _>(idx) {
        return Cell::temporal(value);
    }
    if let Ok(value) = row.try_get::<NaiveTime, _>(idx) {
        return Cell::temporal(value);
    }
    if let Ok(value) = row.try_get::<BigDecimal, _>(idx) {
        return Cell::number(value);
    }
    if let Ok(value) = row.try_get::<Uuid, _>(idx) {
        return Cell::text_with_kind(value.to_string(), CellKind::Text);
    }
    if let Ok(value) = row.try_get::<Json<serde_json::Value>, _>(idx) {
        return Cell::json(value.0);
    }

    Cell::unsupported(&type_name)
}

fn looks_like_row_query(statement: &str) -> bool {
    let trimmed = strip_leading_comments(statement);
    let first_word: String = trimmed
        .chars()
        .take_while(|c| c.is_ascii_alphabetic())
        .collect::<String>()
        .to_ascii_uppercase();
    let keyword = matches!(
        first_word.as_str(),
        "SELECT"
            | "WITH"
            | "SHOW"
            | "DESCRIBE"
            | "DESC"
            | "EXPLAIN"
            | "PRAGMA"
            | "TABLE"
            | "VALUES"
            | "CALL"
            | "EXECUTE"
    );
    keyword || statement.to_ascii_uppercase().contains("RETURNING")
}

fn strip_leading_comments(mut source: &str) -> &str {
    loop {
        source = source.trim_start();
        if let Some(rest) = source.strip_prefix("--") {
            source = match rest.find('\n') {
                Some(ix) => &rest[ix + 1..],
                None => "",
            };
        } else if let Some(rest) = source.strip_prefix("/*") {
            source = match rest.find("*/") {
                Some(ix) => &rest[ix + 2..],
                None => "",
            };
        } else {
            return source;
        }
    }
}

fn preview_statement(statement: &str) -> String {
    let collapsed = statement.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.chars().count() > 100 {
        let mut short: String = collapsed.chars().take(100).collect();
        short.push('…');
        short
    } else {
        collapsed
    }
}

/// Quote an identifier for the given SQL engine.
pub fn quote_identifier(engine: Engine, name: &str) -> String {
    match engine {
        Engine::MySql => format!("`{}`", name.replace('`', "``")),
        _ => format!("\"{}\"", name.replace('"', "\"\"")),
    }
}

fn quote_string_literal(engine: Engine, value: &str) -> String {
    match engine {
        Engine::MySql => {
            let mut escaped = String::with_capacity(value.len() + 2);
            escaped.push('\'');
            for ch in value.chars() {
                match ch {
                    '\\' => escaped.push_str("\\\\"),
                    '\'' => escaped.push_str("\\'"),
                    '\0' => escaped.push_str("\\0"),
                    '\n' => escaped.push_str("\\n"),
                    '\r' => escaped.push_str("\\r"),
                    '\u{1a}' => escaped.push_str("\\Z"),
                    _ => escaped.push(ch),
                }
            }
            escaped.push('\'');
            escaped
        }
        _ => format!("'{}'", value.replace('\'', "''")),
    }
}

/// Format a user-entered text value as a SQL literal for the target column type.
/// Empty input becomes NULL when the column is nullable.
pub fn format_literal(engine: Engine, data_type: &str, text: &str, nullable: bool) -> String {
    if text.is_empty() && nullable {
        return "NULL".to_string();
    }

    let upper = data_type.to_ascii_uppercase();
    let bool_type = upper.contains("BOOL")
        || (engine == Engine::MySql && upper.trim().starts_with("TINYINT(1)"));
    if bool_type {
        let lower = text.trim().to_ascii_lowercase();
        let truthy = matches!(lower.as_str(), "true" | "t" | "1" | "yes" | "y" | "on");
        return if truthy { "TRUE" } else { "FALSE" }.to_string();
    }

    let numeric_type = upper
        .split(|ch: char| !ch.is_ascii_alphabetic())
        .any(|token| {
            matches!(
                token,
                "INT"
                    | "INTEGER"
                    | "BIGINT"
                    | "SMALLINT"
                    | "TINYINT"
                    | "MEDIUMINT"
                    | "SERIAL"
                    | "BIGSERIAL"
                    | "SMALLSERIAL"
                    | "NUMERIC"
                    | "DECIMAL"
                    | "REAL"
                    | "FLOAT"
                    | "DOUBLE"
                    | "NUMBER"
                    | "MONEY"
                    | "YEAR"
            )
        });
    if numeric_type && text.trim().parse::<f64>().is_ok() {
        return text.trim().to_string();
    }

    quote_string_literal(engine, text)
}

/// SQL used by the "add row" action in the editable grid.
pub fn insert_default_row_sql(engine: Engine, qualified_table: &str) -> String {
    match engine {
        Engine::MySql => format!("INSERT INTO {qualified_table} () VALUES ();"),
        _ => format!("INSERT INTO {qualified_table} DEFAULT VALUES;"),
    }
}

fn quote_identifier_legacy(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

fn quote_mysql_identifier(name: &str) -> String {
    format!("`{}`", name.replace('`', "``"))
}

async fn sqlite_schema(pool: &SqlitePool) -> Result<Vec<TableInfo>> {
    let objects: Vec<(String, String)> = sqlx::query_as(
        "SELECT name, type FROM sqlite_master \
         WHERE type IN ('table', 'view') AND name NOT LIKE 'sqlite_%' \
         ORDER BY name",
    )
    .fetch_all(pool)
    .await
    .context("Failed to read SQLite schema")?;

    let mut tables = Vec::with_capacity(objects.len());
    for (name, kind) in objects {
        let qualified = quote_identifier_legacy(&name);
        let pragma = format!("PRAGMA table_info({qualified})");
        let column_rows: Vec<(i64, String, String, i64, Option<String>, i64)> =
            sqlx::query_as(&pragma)
                .fetch_all(pool)
                .await
                .with_context(|| format!("Failed to inspect columns of {name}"))?;

        let columns = column_rows
            .into_iter()
            .map(
                |(_cid, column_name, data_type, not_null, default, pk)| ColumnDef {
                    name: column_name,
                    data_type: if data_type.is_empty() {
                        "ANY".to_string()
                    } else {
                        data_type
                    },
                    nullable: not_null == 0,
                    primary_key: pk > 0,
                    default,
                },
            )
            .collect();

        tables.push(TableInfo {
            schema: None,
            name,
            is_view: kind == "view",
            columns,
            qualified_name: qualified,
        });
    }
    Ok(tables)
}

async fn postgres_schema(pool: &PgPool) -> Result<Vec<TableInfo>> {
    type RowTuple = (
        String,
        String,
        String,
        String,
        String,
        String,
        Option<String>,
        bool,
    );

    let rows: Vec<RowTuple> = sqlx::query_as(
        r#"
        SELECT c.table_schema::text,
               c.table_name::text,
               t.table_type::text,
               c.column_name::text,
               c.data_type::text,
               c.is_nullable::text,
               c.column_default::text,
               EXISTS (
                   SELECT 1
                   FROM information_schema.table_constraints tc
                   JOIN information_schema.key_column_usage kcu
                     ON tc.constraint_name = kcu.constraint_name
                    AND tc.table_schema = kcu.table_schema
                   WHERE tc.constraint_type = 'PRIMARY KEY'
                     AND tc.table_schema = c.table_schema
                     AND tc.table_name = c.table_name
                     AND kcu.column_name = c.column_name
               ) AS is_primary_key
        FROM information_schema.columns c
        JOIN information_schema.tables t
          ON t.table_schema = c.table_schema
         AND t.table_name = c.table_name
        WHERE c.table_schema NOT IN ('pg_catalog', 'information_schema')
          AND t.table_type IN ('BASE TABLE', 'VIEW')
        ORDER BY c.table_schema, c.table_name, c.ordinal_position
        "#,
    )
    .fetch_all(pool)
    .await
    .context("Failed to read PostgreSQL schema")?;

    let mut tables: Vec<TableInfo> = Vec::new();
    let mut current_key: Option<(String, String)> = None;

    for (schema, table, table_type, column, data_type, is_nullable, default, is_pk) in rows {
        let key = (schema.clone(), table.clone());
        let is_new = current_key.as_ref() != Some(&key);
        if is_new {
            current_key = Some(key);
            let qualified = format!(
                "{}.{}",
                quote_identifier_legacy(&schema),
                quote_identifier_legacy(&table)
            );
            tables.push(TableInfo {
                schema: Some(schema.clone()),
                name: table.clone(),
                is_view: table_type.eq_ignore_ascii_case("VIEW"),
                columns: Vec::new(),
                qualified_name: qualified,
            });
        }
        if let Some(last) = tables.last_mut() {
            last.columns.push(ColumnDef {
                name: column,
                data_type,
                nullable: is_nullable.eq_ignore_ascii_case("YES"),
                primary_key: is_pk,
                default,
            });
        }
    }
    Ok(tables)
}

async fn mysql_schema(pool: &MySqlPool) -> Result<Vec<TableInfo>> {
    type RowTuple = (
        String,
        String,
        String,
        String,
        String,
        String,
        Option<String>,
        String,
    );

    let rows: Vec<RowTuple> = sqlx::query_as(
        r#"
        SELECT CAST(c.table_schema AS CHAR),
               CAST(c.table_name AS CHAR),
               CAST(t.table_type AS CHAR),
               CAST(c.column_name AS CHAR),
               CAST(c.column_type AS CHAR),
               CAST(c.is_nullable AS CHAR),
               CAST(c.column_default AS CHAR),
               CAST(c.column_key AS CHAR)
        FROM information_schema.columns c
        JOIN information_schema.tables t
          ON t.table_schema = c.table_schema
         AND t.table_name = c.table_name
        WHERE c.table_schema = DATABASE()
          AND t.table_type IN ('BASE TABLE', 'VIEW')
        ORDER BY c.table_name, c.ordinal_position
        "#,
    )
    .fetch_all(pool)
    .await
    .context("Failed to read MySQL schema")?;

    let mut tables: Vec<TableInfo> = Vec::new();
    let mut current_key: Option<(String, String)> = None;

    for (schema, table, table_type, column, column_type, is_nullable, default, column_key) in rows {
        let key = (schema.clone(), table.clone());
        let is_new = current_key.as_ref() != Some(&key);
        if is_new {
            current_key = Some(key);
            tables.push(TableInfo {
                schema: None,
                name: table.clone(),
                is_view: table_type.to_ascii_uppercase().contains("VIEW"),
                columns: Vec::new(),
                qualified_name: quote_mysql_identifier(&table),
            });
        }
        if let Some(last) = tables.last_mut() {
            last.columns.push(ColumnDef {
                name: column,
                data_type: column_type,
                nullable: is_nullable.eq_ignore_ascii_case("YES"),
                primary_key: column_key.eq_ignore_ascii_case("PRI"),
                default,
            });
        }
    }
    Ok(tables)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn literals_are_quoted_per_engine() {
        assert_eq!(quote_string_literal(Engine::Sqlite, "a'b"), "'a''b'");
        assert_eq!(quote_string_literal(Engine::Postgres, "a'b"), "'a''b'");
        assert_eq!(quote_string_literal(Engine::MySql, "a'b"), "'a\\'b'");
        assert_eq!(quote_identifier(Engine::Sqlite, "user"), "\"user\"");
        assert_eq!(quote_identifier(Engine::MySql, "user"), "`user`");
    }

    #[test]
    fn literals_use_column_type() {
        assert_eq!(format_literal(Engine::Sqlite, "INTEGER", "42", false), "42");
        assert_eq!(
            format_literal(Engine::Sqlite, "TEXT", "hello", false),
            "'hello'"
        );
        assert_eq!(format_literal(Engine::Sqlite, "TEXT", "", true), "NULL");
        assert_eq!(
            format_literal(Engine::Postgres, "boolean", "true", false),
            "TRUE"
        );
        assert_eq!(
            format_literal(Engine::Postgres, "boolean", "0", false),
            "FALSE"
        );
        assert_eq!(
            format_literal(Engine::Postgres, "numeric(10,2)", "9.50", false),
            "9.50"
        );
        assert_eq!(
            format_literal(
                Engine::Postgres,
                "timestamp with time zone",
                "2024-01-02 03:04:05",
                false
            ),
            "'2024-01-02 03:04:05'"
        );
        assert_eq!(
            format_literal(Engine::MySql, "varchar(20)", "x\\y", false),
            "'x\\\\y'"
        );
    }

    #[test]
    fn insert_default_uses_engine_syntax() {
        assert_eq!(
            insert_default_row_sql(Engine::Postgres, "\"public\".\"t\""),
            "INSERT INTO \"public\".\"t\" DEFAULT VALUES;"
        );
        assert_eq!(
            insert_default_row_sql(Engine::MySql, "`t`"),
            "INSERT INTO `t` () VALUES ();"
        );
    }

    #[test]
    fn sqlite_roundtrip() {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        let path =
            std::env::temp_dir().join(format!("dbhub-test-{}-{unique}.sqlite", std::process::id()));
        let path_string = path.to_string_lossy().to_string();

        runtime().block_on(async {
            let config = ConnectionConfig {
                name: "test".into(),
                engine: Engine::Sqlite,
                database: path_string.clone(),
                host: String::new(),
                port: 0,
                username: String::new(),
                password: String::new(),
            };
            let client = DbClient::connect(&config).await.expect("connect");

            let output = client
                .execute(
                    "CREATE TABLE users (id INTEGER PRIMARY KEY, name TEXT NOT NULL, score REAL); \
                     INSERT INTO users (name, score) VALUES ('alice', 9.5), ('bob', 7.25); \
                     SELECT * FROM users ORDER BY id;",
                )
                .await
                .expect("execute");
            assert!(output.has_grid);
            assert_eq!(output.columns.len(), 3);
            assert_eq!(output.columns[0].name, "id");
            assert_eq!(output.rows.len(), 2);
            assert_eq!(output.rows[0][1].text, "alice");
            assert_eq!(output.rows[0][2].text, "9.5");

            let schema = client.fetch_schema().await.expect("schema");
            assert_eq!(schema.len(), 1);
            assert_eq!(schema[0].name, "users");
            assert_eq!(schema[0].columns.len(), 3);
            assert!(schema[0].columns[0].primary_key);

            let empty = client.execute("SELECT * FROM users WHERE 1 = 0").await;
            let empty = empty.expect("empty select");
            assert!(empty.has_grid);
            assert_eq!(empty.columns.len(), 3);
            assert_eq!(empty.rows.len(), 0);

            let failed = client.execute("SELECT * FROM missing_table").await;
            assert!(failed.is_err());

            client.close().await;
        });

        let _ = std::fs::remove_file(&path);
    }

    #[test]
    #[ignore = "requires a running PostgreSQL server; set DBHUB_TEST_PG_HOST (and optionally DBHUB_TEST_PG_PORT / DBHUB_TEST_PG_USER / DBHUB_TEST_PG_DATABASE)"]
    fn postgres_roundtrip() {
        let Ok(host) = std::env::var("DBHUB_TEST_PG_HOST") else {
            return;
        };
        let port = std::env::var("DBHUB_TEST_PG_PORT")
            .ok()
            .and_then(|port| port.parse::<u16>().ok())
            .unwrap_or(5432);
        let user = std::env::var("DBHUB_TEST_PG_USER").unwrap_or_else(|_| "postgres".into());
        let database =
            std::env::var("DBHUB_TEST_PG_DATABASE").unwrap_or_else(|_| "postgres".into());

        runtime().block_on(async {
            let config = ConnectionConfig {
                name: "pg".into(),
                engine: Engine::Postgres,
                database,
                host,
                port,
                username: user,
                password: String::new(),
            };
            let client = DbClient::connect(&config).await.expect("connect postgres");

            let output = client
                .execute(
                    r#"
                    DROP TABLE IF EXISTS dbhub_pg_test;
                    CREATE TABLE dbhub_pg_test (
                        id serial PRIMARY KEY,
                        name text NOT NULL DEFAULT 'unnamed',
                        active boolean,
                        score numeric(10,2),
                        tags text[]
                    );
                    INSERT INTO dbhub_pg_test (name, active, score, tags) VALUES
                        ('alice', true, 9.50, ARRAY['a','b']),
                        ('bob', false, NULL, NULL);
                    SELECT id, name, active, score, tags FROM dbhub_pg_test ORDER BY id;
                    "#,
                )
                .await
                .expect("execute postgres");
            assert!(output.has_grid);
            assert_eq!(output.columns.len(), 5);
            assert_eq!(output.rows.len(), 2);
            assert_eq!(output.rows[0][1].text, "alice");
            assert_eq!(output.rows[0][2].text, "true");
            assert_eq!(output.rows[0][3].text, "9.50");
            assert_eq!(output.rows[0][4].text, "{a,b}");
            assert_eq!(output.rows[1][2].text, "false");
            assert_eq!(output.rows[1][3].kind, CellKind::Null);

            let schema = client.fetch_schema().await.expect("postgres schema");
            let table = schema
                .iter()
                .find(|table| table.name == "dbhub_pg_test")
                .expect("table list includes dbhub_pg_test");
            assert_eq!(table.columns.len(), 5);
            assert!(table.columns[0].primary_key);
            assert_eq!(table.columns[1].name, "name");

            // Table editing building blocks: UPDATE with formatted literals and quoted identifiers.
            let name_literal = format_literal(Engine::Postgres, "text", "alice updated", false);
            let sql = format!(
                "UPDATE {} SET {} = {} WHERE {} = 1;",
                table.qualified_name,
                quote_identifier(Engine::Postgres, "name"),
                name_literal,
                quote_identifier(Engine::Postgres, "id")
            );
            client.execute(&sql).await.expect("update text cell");

            let score_literal = format_literal(Engine::Postgres, "numeric(10,2)", "12.75", false);
            let sql = format!(
                "UPDATE {} SET {} = {}, {} = {} WHERE {} = 2;",
                table.qualified_name,
                quote_identifier(Engine::Postgres, "score"),
                score_literal,
                quote_identifier(Engine::Postgres, "active"),
                format_literal(Engine::Postgres, "boolean", "true", false),
                quote_identifier(Engine::Postgres, "id")
            );
            client
                .execute(&sql)
                .await
                .expect("update numeric and bool cells");

            let null_literal = format_literal(Engine::Postgres, "text[]", "", true);
            let sql = format!(
                "UPDATE {} SET {} = {} WHERE {} = 2;",
                table.qualified_name,
                quote_identifier(Engine::Postgres, "tags"),
                null_literal,
                quote_identifier(Engine::Postgres, "id")
            );
            client.execute(&sql).await.expect("update cell to null");

            let check = client
                .execute("SELECT id, name, active, score, tags FROM dbhub_pg_test ORDER BY id")
                .await
                .expect("verify edits");
            assert_eq!(check.rows[0][1].text, "alice updated");
            assert_eq!(check.rows[1][1].text, "bob");
            assert_eq!(check.rows[1][2].text, "true");
            assert_eq!(check.rows[1][3].text, "12.75");
            assert_eq!(check.rows[1][4].kind, CellKind::Null);

            // Add a default row and delete it by primary key, as the grid does.
            let insert = insert_default_row_sql(Engine::Postgres, &table.qualified_name);
            let inserted = client.execute(&insert).await.expect("insert default row");
            let _ = inserted;
            let ids = client
                .execute("SELECT id FROM dbhub_pg_test ORDER BY id")
                .await
                .expect("select ids");
            let new_id = ids
                .rows
                .iter()
                .map(|row| row[0].text.clone())
                .max()
                .expect("new row id");
            assert_eq!(ids.rows.len(), 3);
            let delete = format!(
                "DELETE FROM {} WHERE {} = {};",
                table.qualified_name,
                quote_identifier(Engine::Postgres, "id"),
                format_literal(Engine::Postgres, "integer", &new_id, false)
            );
            client.execute(&delete).await.expect("delete row");
            let count = client
                .execute("SELECT COUNT(*) FROM dbhub_pg_test")
                .await
                .expect("count after delete");
            assert_eq!(count.rows[0][0].text, "2");

            let transaction = client
                .execute(
                    "BEGIN; INSERT INTO dbhub_pg_test (name, active) VALUES ('temp', true); \
                     ROLLBACK; SELECT COUNT(*) FROM dbhub_pg_test;",
                )
                .await
                .expect("transaction script");
            assert_eq!(transaction.rows[0][0].text, "2");

            let _ = client.execute("DROP TABLE dbhub_pg_test").await;
            client.close().await;
        });
    }

    #[test]
    fn sqlite_transactions_share_connection() {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        let path = std::env::temp_dir().join(format!(
            "dbhub-tx-test-{}-{unique}.sqlite",
            std::process::id()
        ));

        runtime().block_on(async {
            let config = ConnectionConfig {
                name: "tx".into(),
                engine: Engine::Sqlite,
                database: path.to_string_lossy().to_string(),
                host: String::new(),
                port: 0,
                username: String::new(),
                password: String::new(),
            };
            let client = DbClient::connect(&config).await.expect("connect");

            let output = client
                .execute(
                    "CREATE TABLE items (id INTEGER); \
                     BEGIN; INSERT INTO items VALUES (1); ROLLBACK; \
                     SELECT COUNT(*) FROM items;",
                )
                .await
                .expect("transaction script");
            assert_eq!(output.rows[0][0].text, "0");

            let output = client
                .execute("BEGIN; INSERT INTO items VALUES (2); COMMIT; SELECT COUNT(*) FROM items;")
                .await
                .expect("committed transaction");
            assert_eq!(output.rows[0][0].text, "1");

            client.close().await;
        });

        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn sqlite_truncates_large_results_and_keeps_connection_usable() {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        let path = std::env::temp_dir().join(format!(
            "dbhub-large-test-{}-{unique}.sqlite",
            std::process::id()
        ));

        runtime().block_on(async {
            let config = ConnectionConfig {
                name: "large".into(),
                engine: Engine::Sqlite,
                database: path.to_string_lossy().to_string(),
                host: String::new(),
                port: 0,
                username: String::new(),
                password: String::new(),
            };
            let client = DbClient::connect(&config).await.expect("connect");

            let setup = format!(
                "CREATE TABLE numbers (n INTEGER); \
                 WITH RECURSIVE counter(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM counter WHERE n < {}) \
                 INSERT INTO numbers SELECT n FROM counter; \
                 SELECT n FROM numbers ORDER BY n;",
                FETCH_LIMIT + 25
            );
            let output = client.execute(&setup).await.expect("large select");
            assert!(output.has_grid);
            assert!(output.truncated);
            assert_eq!(output.rows.len(), FETCH_LIMIT);
            assert_eq!(output.rows[0][0].text, "1");
            assert_eq!(output.rows[FETCH_LIMIT - 1][0].text, FETCH_LIMIT.to_string());

            let follow_up = client.execute("SELECT COUNT(*) FROM numbers").await;
            let follow_up = follow_up.expect("connection still usable");
            assert_eq!(follow_up.rows[0][0].text, (FETCH_LIMIT + 25).to_string());

            client.close().await;
        });

        let _ = std::fs::remove_file(&path);
    }
}
