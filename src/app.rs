use std::collections::HashSet;

use gpui::{
    AnyElement, App, Context, FocusHandle, Focusable, FontWeight, Render, Subscription, Window,
    actions, div, prelude::*, px, rgb, rgba,
};

use crate::db::redis::{RedisClient, RedisValueView};
use crate::db::{
    Cell, CellKind, ColumnInfo, ConnectionConfig, DbClient, Engine, FETCH_LIMIT, QueryOutput,
    TableInfo, drive, format_literal, insert_default_row_sql, quote_identifier, spawn_background,
};
use crate::editor::{TextInput, TextInputEvent};
use crate::i18n::{Language, SQL_PLACEHOLDER_EN, SQL_PLACEHOLDER_ZH, tr};
use crate::storage;
use crate::theme;

mod dialog;
mod redis_view;
mod results;
mod sidebar;
mod widgets;

use dialog::{dialog_database_placeholder, new_connection_dialog, read_dialog_config};
use widgets::*;

pub(crate) const MAX_DISPLAY_ROWS: usize = 200;

actions!(dbhub, [RunQuery, CloseDialog]);

#[derive(Clone)]
pub(crate) struct SummaryInfo {
    pub statements: usize,
    pub returned_rows: usize,
    pub affected_rows: u64,
    pub has_grid: bool,
    pub truncated: bool,
}

impl SummaryInfo {
    fn from_output(output: &QueryOutput) -> Self {
        Self {
            statements: output.statements,
            returned_rows: output.returned_rows,
            affected_rows: output.affected_rows,
            has_grid: output.has_grid,
            truncated: output.truncated,
        }
    }

    pub(crate) fn text(&self, language: Language) -> String {
        let detail = if self.has_grid {
            match language {
                Language::Zh => format!("返回 {} 行", self.returned_rows),
                Language::En => {
                    if self.returned_rows == 1 {
                        "1 row returned".to_string()
                    } else {
                        format!("{} rows returned", self.returned_rows)
                    }
                }
            }
        } else if self.affected_rows > 0 {
            match language {
                Language::Zh => format!("影响 {} 行", self.affected_rows),
                Language::En => {
                    if self.affected_rows == 1 {
                        "1 row affected".to_string()
                    } else {
                        format!("{} rows affected", self.affected_rows)
                    }
                }
            }
        } else {
            tr(language, "Query OK", "执行成功").to_string()
        };

        let mut text = if self.statements > 1 {
            match language {
                Language::Zh => format!("{} 条语句 · {}", self.statements, detail),
                Language::En => format!("{} statements · {}", self.statements, detail),
            }
        } else {
            detail
        };

        if self.truncated {
            text.push_str(&match language {
                Language::Zh => format!(" · 结果超过 {FETCH_LIMIT} 行，已截断"),
                Language::En => format!(" · truncated at {FETCH_LIMIT} rows"),
            });
        }
        text
    }
}

pub(crate) struct ResultView {
    pub columns: Vec<ColumnInfo>,
    pub widths: Vec<f32>,
    pub rows: Vec<Vec<Cell>>,
    pub summary: SummaryInfo,
    pub elapsed_ms: u64,
    pub has_grid: bool,
}

impl ResultView {
    fn new(output: QueryOutput) -> Self {
        let widths = compute_widths(&output.columns, &output.rows);
        let summary = SummaryInfo::from_output(&output);
        Self {
            columns: output.columns,
            widths,
            rows: output.rows,
            summary,
            elapsed_ms: output.elapsed_ms,
            has_grid: output.has_grid,
        }
    }
}

pub(crate) struct HistoryEntry {
    pub sql: String,
    pub ok: bool,
    pub summary: Option<SummaryInfo>,
    pub elapsed_ms: u64,
}

#[derive(Clone, Copy)]
pub(crate) enum ReadOnlyReason {
    View,
    NoPrimaryKey,
}

#[derive(Clone)]
pub(crate) struct TableEditContext {
    pub table: TableInfo,
    pub engine: Engine,
    pub read_only: Option<ReadOnlyReason>,
}

impl TableEditContext {
    fn new(table: TableInfo, engine: Engine) -> Self {
        let read_only = if table.is_view {
            Some(ReadOnlyReason::View)
        } else if table.primary_keys().is_empty() {
            Some(ReadOnlyReason::NoPrimaryKey)
        } else {
            None
        };
        Self {
            table,
            engine,
            read_only,
        }
    }

    pub(crate) fn is_editable(&self) -> bool {
        self.read_only.is_none()
    }

    pub(crate) fn column(&self, name: &str) -> Option<&crate::db::ColumnDef> {
        self.table.columns.iter().find(|column| column.name == name)
    }
}

pub(crate) struct CellEditState {
    pub row: usize,
    pub col: usize,
}

pub(crate) struct ConnectionDialog {
    pub editing: Option<usize>,
    pub engine: Engine,
    pub name: gpui::Entity<TextInput>,
    pub host: gpui::Entity<TextInput>,
    pub port: gpui::Entity<TextInput>,
    pub username: gpui::Entity<TextInput>,
    pub password: gpui::Entity<TextInput>,
    pub database: gpui::Entity<TextInput>,
    pub error: Option<String>,
    pub test_result: Option<Result<String, String>>,
    pub testing: bool,
}

pub(crate) struct RedisKeyInfo {
    pub key: String,
    pub kind: String,
}

pub(crate) struct RedisSelection {
    pub key: String,
    pub kind: String,
    pub ttl: i64,
    pub value: RedisValueView,
}

pub(crate) struct RedisState {
    pub keys: Vec<RedisKeyInfo>,
    pub keys_loading: bool,
    pub selected: Option<RedisSelection>,
    pub loading_value: bool,
    pub saving: bool,
    pub error: Option<String>,
    pub pending_delete: bool,
}

impl Default for RedisState {
    fn default() -> Self {
        Self {
            keys: Vec::new(),
            keys_loading: false,
            selected: None,
            loading_value: false,
            saving: false,
            error: None,
            pending_delete: false,
        }
    }
}

pub(crate) struct RedisNewKeyState {
    pub key: gpui::Entity<TextInput>,
    pub value: gpui::Entity<TextInput>,
    pub error: Option<String>,
    pub saving: bool,
}

pub(crate) enum SessionClient {
    Sql(DbClient),
    Redis(RedisClient),
}

impl SessionClient {
    async fn close(self) {
        match self {
            SessionClient::Sql(client) => client.close().await,
            SessionClient::Redis(client) => client.close().await,
        }
    }
}

pub(crate) struct ConnectedSession {
    pub index: usize,
    pub engine: Engine,
    pub client: SessionClient,
    pub schema: Vec<TableInfo>,
    pub schema_error: Option<String>,
}

enum SessionPayload {
    Sql {
        client: DbClient,
        schema: Vec<TableInfo>,
        schema_error: Option<String>,
    },
    Redis {
        client: RedisClient,
        keys: Vec<RedisKeyInfo>,
    },
}

pub struct DbHub {
    focus_handle: FocusHandle,
    pub(crate) language: Language,
    pub(crate) connections: Vec<ConnectionConfig>,
    pub(crate) connected: Option<ConnectedSession>,
    pub(crate) connecting: Option<usize>,
    pub(crate) expanded_tables: HashSet<String>,
    pub(crate) editor: gpui::Entity<TextInput>,
    pub(crate) cell_editor: gpui::Entity<TextInput>,
    pub(crate) running: bool,
    pub(crate) mutating: bool,
    pub(crate) output: Option<ResultView>,
    pub(crate) table_edit: Option<TableEditContext>,
    pub(crate) cell_edit: Option<CellEditState>,
    pub(crate) pending_row_delete: Option<usize>,
    pub(crate) error: Option<String>,
    pub(crate) history: Vec<HistoryEntry>,
    pub(crate) dialog: Option<ConnectionDialog>,
    pub(crate) notice: Option<String>,
    pub(crate) redis_state: RedisState,
    pub(crate) redis_editor: gpui::Entity<TextInput>,
    pub(crate) redis_new_key: Option<RedisNewKeyState>,
    pub(crate) redis_seq: u64,
    _subscriptions: Vec<Subscription>,
}

impl DbHub {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let connections = storage::load_connections();
        let language = storage::load_language()
            .and_then(|code| Language::from_code(&code))
            .unwrap_or(Language::Zh);
        let placeholder = tr(language, SQL_PLACEHOLDER_EN, SQL_PLACEHOLDER_ZH);
        let editor = cx.new(|cx| TextInput::code(cx, placeholder, ""));
        let cell_editor = cx.new(|cx| TextInput::submit_field(cx, "", ""));
        let redis_editor = cx.new(|cx| TextInput::code(cx, "", ""));
        let subscription = cx.subscribe(&cell_editor, |this, _source, event, cx| {
            if matches!(event, TextInputEvent::Submit) {
                this.commit_cell_edit(cx);
            }
        });

        Self {
            focus_handle: cx.focus_handle(),
            language,
            connections,
            connected: None,
            connecting: None,
            expanded_tables: HashSet::new(),
            editor,
            cell_editor,
            running: false,
            mutating: false,
            output: None,
            table_edit: None,
            cell_edit: None,
            pending_row_delete: None,
            error: None,
            history: Vec::new(),
            dialog: None,
            notice: None,
            redis_state: RedisState::default(),
            redis_editor,
            redis_new_key: None,
            redis_seq: 0,
            _subscriptions: vec![subscription],
        }
    }

    pub fn initial_focus(&self, cx: &App) -> FocusHandle {
        self.editor.focus_handle(cx)
    }

    pub(crate) fn focus_editor(&self, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.editor.focus_handle(cx), cx);
    }

    pub(crate) fn connected_engine(&self) -> Option<Engine> {
        self.connected.as_ref().map(|session| session.engine)
    }

    pub(crate) fn sql_client(&self) -> Option<DbClient> {
        self.connected
            .as_ref()
            .and_then(|session| match &session.client {
                SessionClient::Sql(client) => Some(client.clone()),
                SessionClient::Redis(_) => None,
            })
    }

    pub(crate) fn redis_client(&self) -> Option<RedisClient> {
        self.connected
            .as_ref()
            .and_then(|session| match &session.client {
                SessionClient::Redis(client) => Some(client.clone()),
                SessionClient::Sql(_) => None,
            })
    }

    pub(crate) fn set_language(&mut self, language: Language, cx: &mut Context<Self>) {
        if self.language == language {
            return;
        }
        self.language = language;
        self.notice = None;
        let _ = storage::save_language(language.code());

        let placeholder = tr(language, SQL_PLACEHOLDER_EN, SQL_PLACEHOLDER_ZH);
        self.editor
            .update(cx, |editor, cx| editor.set_placeholder(placeholder, cx));

        if let Some(dialog) = self.dialog.as_mut() {
            dialog.error = None;
            dialog.test_result = None;
            let engine = dialog.engine;
            let name_placeholder = tr(language, "e.g. Local database", "例如：本地数据库");
            let username_placeholder = tr(language, "username", "用户名");
            let password_placeholder = tr(language, "password", "密码");
            let database_placeholder_text = dialog_database_placeholder(engine, language);
            dialog
                .name
                .update(cx, |input, cx| input.set_placeholder(name_placeholder, cx));
            dialog.username.update(cx, |input, cx| {
                input.set_placeholder(username_placeholder, cx)
            });
            dialog.password.update(cx, |input, cx| {
                input.set_placeholder(password_placeholder, cx)
            });
            dialog.database.update(cx, |input, cx| {
                input.set_placeholder(database_placeholder_text, cx)
            });
        }

        if let Some(form) = self.redis_new_key.as_mut() {
            let key_placeholder = tr(language, "Key name", "键名");
            let value_placeholder = tr(language, "String value", "字符串值");
            form.key
                .update(cx, |input, cx| input.set_placeholder(key_placeholder, cx));
            form.value
                .update(cx, |input, cx| input.set_placeholder(value_placeholder, cx));
        }

        cx.notify();
    }

    pub(crate) fn persist(&mut self) {
        if let Err(error) = storage::save_connections(&self.connections) {
            let message = tr(self.language, "Could not save connections", "无法保存连接");
            self.notice = Some(format!("{message}: {error}"));
        }
    }

    pub(crate) fn disconnect_client(&mut self) {
        if let Some(session) = self.connected.take() {
            let client = session.client;
            spawn_background(async move {
                client.close().await;
            });
        }
        self.expanded_tables.clear();
        self.output = None;
        self.table_edit = None;
        self.cell_edit = None;
        self.pending_row_delete = None;
        self.error = None;
        self.running = false;
        self.mutating = false;
        self.redis_state = RedisState::default();
        self.redis_new_key = None;
    }

    pub(crate) fn open_new_connection_dialog(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.cell_edit = None;
        self.pending_row_delete = None;
        let dialog =
            new_connection_dialog(&self.connections, None, Engine::Sqlite, self.language, cx);
        window.focus(&dialog.name.focus_handle(cx), cx);
        self.dialog = Some(dialog);
        self.notice = None;
        cx.notify();
    }

    pub(crate) fn edit_connection(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(config) = self.connections.get(index).cloned() else {
            return;
        };
        self.cell_edit = None;
        self.pending_row_delete = None;
        let dialog = new_connection_dialog(
            &self.connections,
            Some(index),
            config.engine,
            self.language,
            cx,
        );
        window.focus(&dialog.name.focus_handle(cx), cx);
        self.dialog = Some(dialog);
        self.notice = None;
        cx.notify();
    }

    pub(crate) fn delete_connection(&mut self, index: usize, cx: &mut Context<Self>) {
        if index >= self.connections.len() {
            return;
        }
        self.connections.remove(index);

        let removed_active = self
            .connected
            .as_ref()
            .is_some_and(|session| session.index == index);
        if removed_active {
            self.disconnect_client();
        } else if let Some(session) = self.connected.as_mut()
            && session.index > index
        {
            session.index -= 1;
        }

        let editing = self.dialog.as_ref().and_then(|dialog| dialog.editing);
        if editing == Some(index) {
            self.dialog = None;
        } else if let Some(dialog) = self.dialog.as_mut()
            && let Some(editing) = dialog.editing
            && editing > index
        {
            dialog.editing = Some(editing - 1);
        }

        self.persist();
        cx.notify();
    }

    pub(crate) fn close_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.dialog = None;
        self.focus_editor(window, cx);
        cx.notify();
    }

    pub(crate) fn handle_escape(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.cell_edit.is_some() {
            self.cancel_cell_edit(cx);
        } else if self.pending_row_delete.is_some() {
            self.pending_row_delete = None;
            cx.notify();
        } else if self.redis_state.pending_delete {
            self.redis_state.pending_delete = false;
            cx.notify();
        } else if self.redis_new_key.is_some() {
            self.redis_new_key = None;
            cx.notify();
        } else if self.dialog.is_some() {
            self.close_dialog(window, cx);
        }
    }

    pub(crate) fn set_dialog_engine(&mut self, engine: Engine, cx: &mut Context<Self>) {
        let language = self.language;
        let Some(dialog) = self.dialog.as_mut() else {
            return;
        };
        if dialog.engine == engine {
            return;
        }
        let old_default_port = dialog.engine.default_port().to_string();
        let new_default_port = engine.default_port().to_string();
        let current_port = dialog.port.read(cx).text().trim().to_string();
        let port_looks_default = current_port.is_empty()
            || current_port == old_default_port
            || current_port == "5432"
            || current_port == "3306"
            || current_port == "6379";

        dialog.engine = engine;
        dialog.error = None;
        dialog.test_result = None;

        if port_looks_default && engine.default_port() != 0 {
            dialog
                .port
                .update(cx, |input, cx| input.set_content(new_default_port, cx));
        }

        let host_empty = dialog.host.read(cx).text().trim().is_empty();
        if host_empty && engine != Engine::Sqlite {
            dialog
                .host
                .update(cx, |input, cx| input.set_content("localhost", cx));
        }

        let username_empty = dialog.username.read(cx).text().trim().is_empty();
        if username_empty {
            let default_username = match engine {
                Engine::Postgres => "postgres",
                Engine::MySql => "root",
                Engine::Sqlite | Engine::Redis => "",
            };
            if !default_username.is_empty() {
                dialog
                    .username
                    .update(cx, |input, cx| input.set_content(default_username, cx));
            }
        }

        let db_empty = dialog.database.read(cx).text().trim().is_empty();
        if db_empty {
            let default_db = match engine {
                Engine::Sqlite => "",
                Engine::Postgres => "postgres",
                Engine::MySql => "",
                Engine::Redis => "0",
            };
            if !default_db.is_empty() {
                dialog
                    .database
                    .update(cx, |input, cx| input.set_content(default_db, cx));
            }
        }

        dialog.database.update(cx, |input, cx| {
            input.set_placeholder(dialog_database_placeholder(engine, language), cx)
        });

        cx.notify();
    }

    pub(crate) fn save_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(dialog) = self.dialog.as_ref() else {
            return;
        };
        let mut config = read_dialog_config(dialog, cx);
        let editing = dialog.editing;
        let language = self.language;

        let validation = if config.name.trim().is_empty() {
            Some(tr(
                language,
                "Please enter a connection name.",
                "请输入连接名称。",
            ))
        } else if config.engine == Engine::Sqlite && config.database.trim().is_empty() {
            Some(tr(
                language,
                "Please enter the path to a SQLite database file.",
                "请输入 SQLite 数据库文件路径。",
            ))
        } else if config.engine == Engine::Postgres && config.database.trim().is_empty() {
            Some(tr(
                language,
                "Please enter a PostgreSQL database name.",
                "请输入 PostgreSQL 数据库名称。",
            ))
        } else if config.engine == Engine::Redis
            && !config.database.trim().is_empty()
            && config.database.trim().parse::<u32>().is_err()
        {
            Some(tr(
                language,
                "Redis database index must be a non-negative integer.",
                "Redis 数据库编号必须是非负整数。",
            ))
        } else {
            None
        };

        if let Some(message) = validation {
            if let Some(dialog) = self.dialog.as_mut() {
                dialog.error = Some(message.to_string());
            }
            cx.notify();
            return;
        }

        config.name = config.name.trim().to_string();
        if config.engine == Engine::Sqlite {
            config.host.clear();
            config.port = 0;
            config.username.clear();
            config.password.clear();
        }
        if config.engine == Engine::Redis && config.database.trim().is_empty() {
            config.database = "0".to_string();
        }

        let active_changed = editing.is_some_and(|index| {
            self.connected
                .as_ref()
                .is_some_and(|session| session.index == index)
        });

        if let Some(index) = editing {
            if index < self.connections.len() {
                self.connections[index] = config;
            }
        } else {
            self.connections.push(config);
        }

        if active_changed {
            self.disconnect_client();
            self.notice = Some(
                tr(
                    language,
                    "Connection updated — reconnect to apply the changes.",
                    "连接已更新，请重新连接以应用更改。",
                )
                .to_string(),
            );
        }

        self.dialog = None;
        self.persist();
        self.focus_editor(window, cx);
        cx.notify();
    }

    pub(crate) fn test_connection(&mut self, cx: &mut Context<Self>) {
        let Some(dialog) = self.dialog.as_ref() else {
            return;
        };
        if dialog.testing {
            return;
        }
        let config = read_dialog_config(dialog, cx);
        let endpoint = config.endpoint();
        let language = self.language;

        if let Some(dialog) = self.dialog.as_mut() {
            dialog.testing = true;
            dialog.test_result = None;
            dialog.error = None;
        }
        cx.notify();

        cx.spawn(async move |this, cx| {
            let result = drive(async move {
                match config.engine {
                    Engine::Redis => {
                        let client = RedisClient::connect(&config).await?;
                        client.close().await;
                    }
                    _ => {
                        let client = DbClient::connect(&config).await?;
                        client.close().await;
                    }
                }
                let message = tr(language, "Connection successful", "连接成功");
                Ok::<String, anyhow::Error>(format!("{message}: {endpoint}"))
            })
            .await;

            let _ = this.update(cx, |this, cx| {
                if let Some(dialog) = this.dialog.as_mut() {
                    dialog.testing = false;
                    dialog.test_result = Some(match result {
                        Ok(message) => Ok(message),
                        Err(error) => Err(format!("{error:#}")),
                    });
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(crate) fn connect_to(&mut self, index: usize, cx: &mut Context<Self>) {
        if index >= self.connections.len() || self.connecting.is_some() {
            return;
        }
        if self
            .connected
            .as_ref()
            .is_some_and(|session| session.index == index)
        {
            return;
        }

        let config = self.connections[index].clone();
        let name = config.name.clone();
        let engine = config.engine;
        self.connecting = Some(index);
        self.notice = None;
        cx.notify();

        cx.spawn(async move |this, cx| {
            let result = drive(async move {
                match engine {
                    Engine::Redis => {
                        let client = RedisClient::connect(&config).await?;
                        let keys = client.scan_keys(500).await?;
                        let pairs = client.key_types(&keys).await.unwrap_or_default();
                        let key_infos = pairs
                            .into_iter()
                            .map(|(key, kind)| RedisKeyInfo { key, kind })
                            .collect();
                        Ok::<SessionPayload, anyhow::Error>(SessionPayload::Redis {
                            client,
                            keys: key_infos,
                        })
                    }
                    _ => {
                        let client = DbClient::connect(&config).await?;
                        let (schema, schema_error) = match client.fetch_schema().await {
                            Ok(schema) => (schema, None),
                            Err(error) => (Vec::new(), Some(format!("{error:#}"))),
                        };
                        Ok::<SessionPayload, anyhow::Error>(SessionPayload::Sql {
                            client,
                            schema,
                            schema_error,
                        })
                    }
                }
            })
            .await;

            let _ = this.update(cx, |this, cx| {
                this.connecting = None;
                match result {
                    Ok(payload) => {
                        let (client, schema, schema_error) = match payload {
                            SessionPayload::Sql {
                                client,
                                schema,
                                schema_error,
                            } => {
                                this.redis_state = RedisState::default();
                                this.redis_new_key = None;
                                this.redis_editor.update(cx, |editor, cx| {
                                    editor.set_content("", cx);
                                });
                                (SessionClient::Sql(client), schema, schema_error)
                            }
                            SessionPayload::Redis { client, keys } => {
                                this.redis_state = RedisState {
                                    keys,
                                    ..RedisState::default()
                                };
                                this.redis_new_key = None;
                                this.redis_editor.update(cx, |editor, cx| {
                                    editor.set_content("", cx);
                                });
                                (SessionClient::Redis(client), Vec::new(), None)
                            }
                        };
                        let previous = this.connected.replace(ConnectedSession {
                            index,
                            engine,
                            client,
                            schema,
                            schema_error,
                        });
                        if let Some(previous) = previous {
                            spawn_background(async move {
                                previous.client.close().await;
                            });
                        }
                        this.expanded_tables.clear();
                        this.output = None;
                        this.table_edit = None;
                        this.cell_edit = None;
                        this.pending_row_delete = None;
                        this.error = None;
                        this.running = false;
                        this.mutating = false;
                        let prefix = tr(this.language, "Connected to", "已连接到");
                        this.notice = Some(format!("{prefix} {name}"));
                    }
                    Err(error) => {
                        let prefix = tr(this.language, "Connection failed", "连接失败");
                        this.error = Some(format!("{prefix}: {error:#}"));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn toggle_table(&mut self, key: &str, cx: &mut Context<Self>) {
        if !self.expanded_tables.insert(key.to_string()) {
            self.expanded_tables.remove(key);
        }
        cx.notify();
    }

    pub(crate) fn open_table(
        &mut self,
        table: TableInfo,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.running || self.mutating || self.dialog.is_some() {
            return;
        }
        let Some(engine) = self.connected_engine() else {
            return;
        };
        if engine == Engine::Redis {
            return;
        }
        let sql = format!("SELECT * FROM {} LIMIT 200;", table.qualified_name);
        self.editor
            .update(cx, |editor, cx| editor.set_content(sql.clone(), cx));
        let context = TableEditContext::new(table, engine);
        self.execute_sql(sql, Some(context), false, cx);
        self.focus_editor(window, cx);
    }

    pub(crate) fn refresh_schema(&mut self, cx: &mut Context<Self>) {
        let Some(client) = self.sql_client() else {
            return;
        };
        let Some(index) = self.connected.as_ref().map(|session| session.index) else {
            return;
        };
        cx.spawn(async move |this, cx| {
            let result = drive(async move { client.fetch_schema().await }).await;
            let _ = this.update(cx, |this, cx| {
                if let Some(session) = this.connected.as_mut()
                    && session.index == index
                {
                    match result {
                        Ok(schema) => {
                            session.schema = schema;
                            session.schema_error = None;
                        }
                        Err(error) => {
                            session.schema_error = Some(format!("{error:#}"));
                        }
                    }
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(crate) fn new_query(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.running || self.mutating {
            return;
        }
        self.editor
            .update(cx, |editor, cx| editor.set_content("", cx));
        self.output = None;
        self.table_edit = None;
        self.cell_edit = None;
        self.pending_row_delete = None;
        self.error = None;
        self.focus_editor(window, cx);
        cx.notify();
    }

    pub(crate) fn load_history(
        &mut self,
        sql: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.editor
            .update(cx, |editor, cx| editor.set_content(sql, cx));
        self.focus_editor(window, cx);
        cx.notify();
    }

    pub(crate) fn run_query_internal(&mut self, cx: &mut Context<Self>) {
        if self.running || self.mutating || self.dialog.is_some() {
            return;
        }
        let Some(engine) = self.connected_engine() else {
            self.error = Some(
                tr(
                    self.language,
                    "Not connected to a database. Choose a connection in the sidebar first.",
                    "尚未连接数据库，请先在侧边栏中选择一个连接。",
                )
                .to_string(),
            );
            cx.notify();
            return;
        };
        if engine == Engine::Redis {
            self.notice = Some(
                tr(
                    self.language,
                    "This is a Redis connection — use the key panel instead of SQL.",
                    "当前是 Redis 连接，请使用键浏览面板进行操作。",
                )
                .to_string(),
            );
            cx.notify();
            return;
        }
        let sql = self.editor.read(cx).text().to_string();
        if sql.trim().is_empty() {
            self.notice = Some(
                tr(
                    self.language,
                    "Nothing to run — write a SQL statement first.",
                    "没有可执行的内容，请先编写 SQL 语句。",
                )
                .to_string(),
            );
            cx.notify();
            return;
        }
        let refresh_schema = {
            let upper = sql.to_ascii_uppercase();
            ["CREATE", "DROP", "ALTER", "RENAME", "TRUNCATE"]
                .iter()
                .any(|keyword| upper.contains(keyword))
        };
        self.execute_sql(sql, None, refresh_schema, cx);
    }

    pub(crate) fn execute_sql(
        &mut self,
        sql: String,
        table_edit: Option<TableEditContext>,
        refresh_schema: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(client) = self.sql_client() else {
            return;
        };
        self.running = true;
        self.error = None;
        self.output = None;
        self.table_edit = table_edit;
        self.cell_edit = None;
        self.pending_row_delete = None;
        self.notice = None;
        cx.notify();

        cx.spawn(async move |this, cx| {
            let statement = sql.clone();
            let result = drive(async move { client.execute(&statement).await }).await;

            let _ = this.update(cx, |this, cx| {
                this.running = false;
                match result {
                    Ok(output) => {
                        let summary = SummaryInfo::from_output(&output);
                        this.history.insert(
                            0,
                            HistoryEntry {
                                sql: sql.clone(),
                                ok: true,
                                summary: Some(summary),
                                elapsed_ms: output.elapsed_ms,
                            },
                        );
                        if this.history.len() > 60 {
                            this.history.truncate(60);
                        }
                        this.error = None;
                        this.output = Some(ResultView::new(output));
                        if refresh_schema {
                            this.refresh_schema(cx);
                        }
                    }
                    Err(error) => {
                        this.history.insert(
                            0,
                            HistoryEntry {
                                sql: sql.clone(),
                                ok: false,
                                summary: None,
                                elapsed_ms: 0,
                            },
                        );
                        if this.history.len() > 60 {
                            this.history.truncate(60);
                        }
                        this.output = None;
                        this.table_edit = None;
                        this.error = Some(format!("{error:#}"));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn reload_table_data(&mut self, cx: &mut Context<Self>) {
        let Some(context) = self.table_edit.clone() else {
            return;
        };
        if self.running || self.mutating {
            return;
        }
        let sql = format!("SELECT * FROM {} LIMIT 200;", context.table.qualified_name);
        self.execute_sql(sql, Some(context), false, cx);
    }

    fn run_mutation(&mut self, sql: String, cx: &mut Context<Self>) {
        let Some(client) = self.sql_client() else {
            return;
        };
        if self.mutating || self.running {
            return;
        }
        self.mutating = true;
        self.error = None;
        self.cell_edit = None;
        self.pending_row_delete = None;
        cx.notify();

        cx.spawn(async move |this, cx| {
            let result = drive(async move { client.execute(&sql).await }).await;
            let _ = this.update(cx, |this, cx| {
                this.mutating = false;
                match result {
                    Ok(_) => {
                        this.error = None;
                        this.reload_table_data(cx);
                        cx.notify();
                    }
                    Err(error) => {
                        this.error = Some(format!("{error:#}"));
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    pub(crate) fn start_cell_edit(
        &mut self,
        row: usize,
        col: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.running || self.mutating || self.dialog.is_some() {
            return;
        }
        let Some(context) = self.table_edit.as_ref() else {
            return;
        };
        if !context.is_editable() {
            return;
        }
        let Some(view) = self.output.as_ref() else {
            return;
        };
        let Some(column) = view.columns.get(col) else {
            return;
        };
        let Some(cell) = view.rows.get(row).and_then(|cells| cells.get(col)) else {
            return;
        };
        let Some(definition) = context.column(&column.name) else {
            return;
        };
        if cell.kind == CellKind::Binary || is_binary_type(&definition.data_type) {
            self.notice = Some(
                tr(
                    self.language,
                    "Binary cells cannot be edited inline.",
                    "二进制单元格不支持直接编辑。",
                )
                .to_string(),
            );
            cx.notify();
            return;
        }
        if cell.text.ends_with('…') {
            self.notice = Some(
                tr(
                    self.language,
                    "This value is too long to edit inline.",
                    "该值过长，不支持直接内联编辑。",
                )
                .to_string(),
            );
            cx.notify();
            return;
        }

        let initial = if cell.kind == CellKind::Null {
            String::new()
        } else {
            cell.text.clone()
        };
        self.cell_editor
            .update(cx, |editor, cx| editor.set_content(initial, cx));
        window.focus(&self.cell_editor.focus_handle(cx), cx);
        self.pending_row_delete = None;
        self.cell_edit = Some(CellEditState { row, col });
        self.notice = None;
        cx.notify();
    }

    pub(crate) fn cancel_cell_edit(&mut self, cx: &mut Context<Self>) {
        if self.cell_edit.take().is_some() {
            cx.notify();
        }
    }

    pub(crate) fn commit_cell_edit(&mut self, cx: &mut Context<Self>) {
        if self.mutating || self.running {
            return;
        }
        let Some(edit) = self.cell_edit.take() else {
            return;
        };
        let Some(context) = self.table_edit.as_ref().cloned() else {
            cx.notify();
            return;
        };
        if !context.is_editable() {
            cx.notify();
            return;
        }
        let Some(view) = self.output.as_ref() else {
            cx.notify();
            return;
        };
        let Some(column) = view.columns.get(edit.col) else {
            cx.notify();
            return;
        };
        let Some(original) = view.rows.get(edit.row).and_then(|row| row.get(edit.col)) else {
            cx.notify();
            return;
        };
        let Some(definition) = context.column(&column.name) else {
            cx.notify();
            return;
        };

        let new_text = self.cell_editor.read(cx).text().to_string();
        let unchanged = match original.kind {
            CellKind::Null => new_text.is_empty(),
            _ => original.text == new_text,
        };
        if unchanged {
            cx.notify();
            return;
        }

        let Some(pk_predicates) = build_pk_predicates(&context, view, edit.row) else {
            self.error = Some(
                tr(
                    self.language,
                    "Cannot edit this row: its primary key is unavailable.",
                    "无法编辑该行：缺少可用的主键信息。",
                )
                .to_string(),
            );
            cx.notify();
            return;
        };

        let literal = format_literal(
            context.engine,
            &definition.data_type,
            &new_text,
            definition.nullable,
        );
        let sql = format!(
            "UPDATE {} SET {} = {} WHERE {};",
            context.table.qualified_name,
            quote_identifier(context.engine, &definition.name),
            literal,
            pk_predicates.join(" AND ")
        );
        self.run_mutation(sql, cx);
    }

    pub(crate) fn request_delete_row(&mut self, row: usize, cx: &mut Context<Self>) {
        if self.running || self.mutating {
            return;
        }
        self.cell_edit = None;
        self.pending_row_delete = Some(row);
        cx.notify();
    }

    pub(crate) fn cancel_delete_row(&mut self, cx: &mut Context<Self>) {
        self.pending_row_delete = None;
        cx.notify();
    }

    pub(crate) fn confirm_delete_row(&mut self, cx: &mut Context<Self>) {
        if self.mutating || self.running {
            return;
        }
        let Some(row_index) = self.pending_row_delete.take() else {
            return;
        };
        let Some(context) = self.table_edit.as_ref().cloned() else {
            cx.notify();
            return;
        };
        let Some(view) = self.output.as_ref() else {
            cx.notify();
            return;
        };
        let Some(predicates) = build_pk_predicates(&context, view, row_index) else {
            self.error = Some(
                tr(
                    self.language,
                    "Cannot delete this row: its primary key is unavailable.",
                    "无法删除该行：缺少可用的主键信息。",
                )
                .to_string(),
            );
            cx.notify();
            return;
        };
        let sql = format!(
            "DELETE FROM {} WHERE {};",
            context.table.qualified_name,
            predicates.join(" AND ")
        );
        self.run_mutation(sql, cx);
    }

    pub(crate) fn add_row(&mut self, cx: &mut Context<Self>) {
        if self.running || self.mutating {
            return;
        }
        let Some(context) = self.table_edit.as_ref().cloned() else {
            return;
        };
        if !context.is_editable() {
            return;
        }
        let sql = insert_default_row_sql(context.engine, &context.table.qualified_name);
        self.cell_edit = None;
        self.pending_row_delete = None;
        self.notice = Some(
            tr(
                self.language,
                "Row added — double-click cells to fill in values.",
                "已添加空行，双击单元格填写内容。",
            )
            .to_string(),
        );
        self.run_mutation(sql, cx);
    }

    // ---- Redis operations ----

    pub(crate) fn refresh_redis_keys(&mut self, cx: &mut Context<Self>) {
        let Some(client) = self.redis_client() else {
            return;
        };
        if self.redis_state.keys_loading {
            return;
        }
        self.redis_state.keys_loading = true;
        self.redis_state.error = None;
        cx.notify();

        cx.spawn(async move |this, cx| {
            let result = drive(async move {
                let keys = client.scan_keys(500).await?;
                let pairs = client.key_types(&keys).await.unwrap_or_default();
                Ok::<Vec<RedisKeyInfo>, anyhow::Error>(
                    pairs
                        .into_iter()
                        .map(|(key, kind)| RedisKeyInfo { key, kind })
                        .collect(),
                )
            })
            .await;
            let _ = this.update(cx, |this, cx| {
                this.redis_state.keys_loading = false;
                match result {
                    Ok(keys) => {
                        this.redis_state.keys = keys;
                        this.redis_state.error = None;
                    }
                    Err(error) => {
                        this.redis_state.error = Some(format!("{error:#}"));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn select_redis_key(&mut self, key: String, cx: &mut Context<Self>) {
        let Some(client) = self.redis_client() else {
            return;
        };
        self.redis_seq = self.redis_seq.wrapping_add(1);
        let seq = self.redis_seq;
        self.redis_state.pending_delete = false;
        self.redis_state.error = None;
        self.redis_state.loading_value = true;
        self.redis_state.selected = Some(RedisSelection {
            key: key.clone(),
            kind: String::new(),
            ttl: 0,
            value: RedisValueView::String(String::new()),
        });
        cx.notify();

        let key_for_load = key.clone();
        cx.spawn(async move |this, cx| {
            let result = drive(async move {
                let kind = client.key_type(&key_for_load).await?;
                let ttl = client.ttl(&key_for_load).await?;
                let value = client.value_view(&key_for_load, &kind).await?;
                Ok::<(String, i64, RedisValueView), anyhow::Error>((kind, ttl, value))
            })
            .await;
            let _ = this.update(cx, |this, cx| {
                if this.redis_seq != seq {
                    return;
                }
                this.redis_state.loading_value = false;
                match result {
                    Ok((kind, ttl, value)) => {
                        if let RedisValueView::String(text) = &value {
                            let text = text.clone();
                            this.redis_editor
                                .update(cx, |editor, cx| editor.set_content(text, cx));
                        }
                        this.redis_state.selected = Some(RedisSelection {
                            key: key.clone(),
                            kind: kind.clone(),
                            ttl,
                            value: value.clone(),
                        });
                        this.redis_state.error = None;
                    }
                    Err(error) => {
                        this.redis_state.selected = None;
                        this.redis_state.error = Some(format!("{error:#}"));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn refresh_selected_redis_key(&mut self, cx: &mut Context<Self>) {
        let Some(key) = self
            .redis_state
            .selected
            .as_ref()
            .map(|selection| selection.key.clone())
        else {
            return;
        };
        self.select_redis_key(key, cx);
    }

    pub(crate) fn save_redis_value(&mut self, cx: &mut Context<Self>) {
        if self.redis_state.saving || self.redis_state.loading_value {
            return;
        }
        let Some(client) = self.redis_client() else {
            return;
        };
        let Some(selection) = self.redis_state.selected.as_ref() else {
            return;
        };
        if selection.kind != "string" {
            return;
        }
        let key = selection.key.clone();
        let value = self.redis_editor.read(cx).text().to_string();
        self.redis_state.saving = true;
        self.redis_state.error = None;
        cx.notify();

        let key_for_save = key.clone();
        cx.spawn(async move |this, cx| {
            let result = drive(async move {
                client.set(&key_for_save, &value).await?;
                Ok::<(), anyhow::Error>(())
            })
            .await;
            let _ = this.update(cx, |this, cx| {
                this.redis_state.saving = false;
                match result {
                    Ok(()) => {
                        let prefix = tr(this.language, "Saved key", "已保存键");
                        this.notice = Some(format!("{prefix}: {key}"));
                        this.redis_state.error = None;
                        this.select_redis_key(key.clone(), cx);
                    }
                    Err(error) => {
                        this.redis_state.error = Some(format!("{error:#}"));
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    pub(crate) fn request_delete_redis_key(&mut self, cx: &mut Context<Self>) {
        if self.redis_state.selected.is_none() || self.redis_state.saving {
            return;
        }
        self.redis_state.pending_delete = true;
        cx.notify();
    }

    pub(crate) fn cancel_delete_redis_key(&mut self, cx: &mut Context<Self>) {
        self.redis_state.pending_delete = false;
        cx.notify();
    }

    pub(crate) fn confirm_delete_redis_key(&mut self, cx: &mut Context<Self>) {
        if self.redis_state.saving {
            return;
        }
        let Some(client) = self.redis_client() else {
            return;
        };
        let Some(selection) = self.redis_state.selected.as_ref() else {
            return;
        };
        let key = selection.key.clone();
        self.redis_state.pending_delete = false;
        self.redis_state.saving = true;
        self.redis_state.error = None;
        cx.notify();

        cx.spawn(async move |this, cx| {
            let key_for_delete = key.clone();
            let result = drive(async move {
                client.del(&key_for_delete).await?;
                Ok::<(), anyhow::Error>(())
            })
            .await;
            let _ = this.update(cx, |this, cx| {
                this.redis_state.saving = false;
                match result {
                    Ok(()) => {
                        this.redis_state.keys.retain(|info| info.key != key);
                        this.redis_state.selected = None;
                        this.redis_state.error = None;
                        this.redis_editor
                            .update(cx, |editor, cx| editor.set_content("", cx));
                        let prefix = tr(this.language, "Deleted key", "已删除键");
                        this.notice = Some(format!("{prefix}: {key}"));
                        cx.notify();
                    }
                    Err(error) => {
                        this.redis_state.error = Some(format!("{error:#}"));
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    pub(crate) fn open_redis_new_key(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.redis_client().is_none() || self.redis_new_key.is_some() {
            return;
        }
        let key_placeholder = tr(self.language, "Key name", "键名");
        let value_placeholder = tr(self.language, "String value", "字符串值");
        let key = cx.new(|cx| TextInput::field(cx, key_placeholder, ""));
        let value = cx.new(|cx| TextInput::code(cx, value_placeholder, ""));
        window.focus(&key.focus_handle(cx), cx);
        self.redis_new_key = Some(RedisNewKeyState {
            key,
            value,
            error: None,
            saving: false,
        });
        self.redis_state.error = None;
        cx.notify();
    }

    pub(crate) fn close_redis_new_key(&mut self, cx: &mut Context<Self>) {
        self.redis_new_key = None;
        cx.notify();
    }

    pub(crate) fn save_redis_new_key(&mut self, cx: &mut Context<Self>) {
        let Some(form) = self.redis_new_key.as_ref() else {
            return;
        };
        if form.saving {
            return;
        }
        let Some(client) = self.redis_client() else {
            return;
        };
        let key = form.key.read(cx).text().trim().to_string();
        let value = form.value.read(cx).text().to_string();
        if key.is_empty() {
            if let Some(form) = self.redis_new_key.as_mut() {
                form.error =
                    Some(tr(self.language, "Key name is required.", "请输入键名。").to_string());
            }
            cx.notify();
            return;
        }
        if let Some(form) = self.redis_new_key.as_mut() {
            form.saving = true;
            form.error = None;
        }
        cx.notify();

        let key_for_save = key.clone();
        cx.spawn(async move |this, cx| {
            let result = drive(async move {
                client.set(&key_for_save, &value).await?;
                Ok::<(), anyhow::Error>(())
            })
            .await;
            let _ = this.update(cx, |this, cx| match result {
                Ok(()) => {
                    this.redis_new_key = None;
                    let prefix = tr(this.language, "Created key", "已创建键");
                    this.notice = Some(format!("{prefix}: {key}"));
                    this.refresh_redis_keys(cx);
                    this.select_redis_key(key.clone(), cx);
                }
                Err(error) => {
                    if let Some(form) = this.redis_new_key.as_mut() {
                        form.saving = false;
                        form.error = Some(format!("{error:#}"));
                    }
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(crate) fn render_topbar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let left: AnyElement = if let Some(session) = &self.connected {
            let config = self.connections.get(session.index);
            let engine = config.map(|config| config.engine).unwrap_or(Engine::Sqlite);
            let name = config.map(|config| config.name.clone()).unwrap_or_default();
            let endpoint = config.map(|config| config.endpoint()).unwrap_or_default();

            div()
                .flex()
                .items_center()
                .gap_2()
                .child(engine_badge(engine))
                .child(div().text_sm().font_weight(FontWeight::MEDIUM).child(name))
                .child(div().text_xs().text_color(theme::faint()).child(endpoint))
                .into_any_element()
        } else {
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(div().size(px(8.)).rounded_full().bg(theme::faint()))
                .child(div().text_sm().text_color(theme::muted()).child(tr(
                    self.language,
                    "No connection",
                    "未连接",
                )))
                .into_any_element()
        };

        let right: AnyElement = if self.connected_engine() == Some(Engine::Redis) {
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    ghost_button(
                        "redis-refresh-keys",
                        tr(self.language, "Refresh Keys", "刷新键列表"),
                    )
                    .on_click(cx.listener(|this, _, _window, cx| this.refresh_redis_keys(cx))),
                )
                .child(
                    primary_button("redis-new-key", tr(self.language, "New Key", "新建键"))
                        .on_click(
                            cx.listener(|this, _, window, cx| this.open_redis_new_key(window, cx)),
                        ),
                )
                .into_any_element()
        } else {
            let run_button: AnyElement = if self.running || self.mutating {
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .h(px(28.))
                    .px_3()
                    .rounded_md()
                    .bg(theme::panel_alt())
                    .border_1()
                    .border_color(theme::border())
                    .text_xs()
                    .text_color(theme::muted())
                    .child(tr(self.language, "Running…", "执行中…"))
                    .into_any_element()
            } else {
                div()
                    .id("run-query")
                    .flex()
                    .items_center()
                    .gap_2()
                    .h(px(28.))
                    .px_3()
                    .rounded_md()
                    .bg(theme::accent())
                    .cursor_pointer()
                    .text_xs()
                    .font_weight(FontWeight::BOLD)
                    .text_color(rgb(0xffffff))
                    .hover(|style| style.bg(theme::accent_hover()))
                    .on_click(cx.listener(|this, _, _window, cx| this.run_query_internal(cx)))
                    .child(tr(self.language, "Run", "运行"))
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgba(0xffffffb0))
                            .child("Ctrl+Enter"),
                    )
                    .into_any_element()
            };

            div()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    ghost_button("new-query", tr(self.language, "New Query", "新建查询"))
                        .on_click(cx.listener(|this, _, window, cx| this.new_query(window, cx))),
                )
                .child(run_button)
                .into_any_element()
        };

        div()
            .flex_none()
            .h(px(46.))
            .flex()
            .items_center()
            .justify_between()
            .px_4()
            .bg(theme::panel())
            .border_b_1()
            .border_color(theme::border())
            .child(left)
            .child(right)
    }

    pub(crate) fn render_statusbar(&self) -> impl IntoElement {
        let left = if let Some(session) = &self.connected {
            let config = self.connections.get(session.index);
            let engine = config
                .map(|config| config.engine.short_label())
                .unwrap_or(tr(self.language, "Database", "数据库"));
            let endpoint = config.map(|config| config.endpoint()).unwrap_or_default();
            format!("{engine} · {endpoint}")
        } else if let Some(index) = self.connecting {
            let name = self
                .connections
                .get(index)
                .map(|config| config.name.as_str())
                .unwrap_or(tr(self.language, "connection", "连接"));
            match self.language {
                Language::Zh => format!("正在连接 {name}…"),
                Language::En => format!("Connecting to {name}…"),
            }
        } else {
            tr(self.language, "Not connected", "未连接").to_string()
        };

        let right = self.notice.clone().unwrap_or_else(|| match self.language {
            Language::Zh => format!("已保存 {} 个连接", self.connections.len()),
            Language::En => format!("{} saved connections", self.connections.len()),
        });

        div()
            .flex_none()
            .h(px(26.))
            .px_4()
            .flex()
            .items_center()
            .justify_between()
            .bg(theme::sidebar_bg())
            .border_t_1()
            .border_color(theme::border())
            .text_xs()
            .text_color(theme::faint())
            .child(left)
            .child(right)
    }
}

impl Focusable for DbHub {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for DbHub {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let dialog = self.dialog.as_ref().map(|_| self.render_dialog(window, cx));
        let is_redis = self.connected_engine() == Some(Engine::Redis);

        div()
            .size_full()
            .key_context("DbHub")
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(|this, _: &RunQuery, _window, cx| this.run_query_internal(cx)))
            .on_action(
                cx.listener(|this, _: &CloseDialog, window, cx| this.handle_escape(window, cx)),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .size_full()
                    .bg(theme::bg())
                    .text_color(theme::text())
                    .font_family(theme::UI_FONT)
                    .text_sm()
                    .child(
                        div()
                            .flex()
                            .flex_1()
                            .min_h_0()
                            .child(self.render_sidebar(cx))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .flex_1()
                                    .min_w_0()
                                    .min_h_0()
                                    .child(self.render_topbar(cx))
                                    .when(is_redis, |element| {
                                        element.child(self.render_redis_workspace(cx))
                                    })
                                    .when(!is_redis, |element| {
                                        element
                                            .child(self.render_editor_section(cx))
                                            .child(self.render_results(cx))
                                    }),
                            ),
                    )
                    .child(self.render_statusbar()),
            )
            .children(dialog)
    }
}

fn build_pk_predicates(
    context: &TableEditContext,
    view: &ResultView,
    row_index: usize,
) -> Option<Vec<String>> {
    let row = view.rows.get(row_index)?;
    let mut predicates = Vec::new();
    for pk in context.table.primary_keys() {
        let column_index = view
            .columns
            .iter()
            .position(|column| column.name == pk.name)?;
        let cell = row.get(column_index)?;
        if cell.kind == CellKind::Null || cell.kind == CellKind::Binary {
            return None;
        }
        let literal = format_literal(context.engine, &pk.data_type, &cell.text, false);
        predicates.push(format!(
            "{} = {}",
            quote_identifier(context.engine, &pk.name),
            literal
        ));
    }
    if predicates.is_empty() {
        None
    } else {
        Some(predicates)
    }
}

fn is_binary_type(data_type: &str) -> bool {
    let upper = data_type.to_ascii_uppercase();
    upper.contains("BLOB")
        || upper.contains("BYTEA")
        || upper.contains("BINARY")
        || upper.contains("GEOMETRY")
}
