pub mod chrome;
pub mod dialogs;
pub mod result_selection;
pub mod result_table;
pub mod sql_workspace;
mod sql_completion;
mod sql_diagnostics;
pub mod theme;
mod task_shortcuts;
mod excel_import;

use crate::models::{
    ConnectionProfile, DatabaseSchema, DbEngine, RemoteConfig, SqlExecutionResult, SqlLayout,
    SqlPaneGroup, SqlResultSet, SqlSnippet, SqlTab, SqlTabResults, WorkspaceDefinition, WorkspaceSource,
};
use crate::mssql::{
    MsConfig, MsState, ms_cancel, ms_catalog, ms_connect, ms_databases, ms_disconnect,
    ms_open_database, ms_query_sets, ms_test_connection,
};
use crate::postgres::{
    PgConfig, PgState, pg_cancel, pg_catalog, pg_connect, pg_databases, pg_disconnect,
    pg_open_database, pg_query, pg_test_connection,
};
use crate::sql_files::{
    SqlFolderEntry, create_numbered_query_file, list_sql_folder, managed_entry_path,
    move_query_file, read_sql_file, rename_query_folder, save_sql_folder, sql_folder,
    sql_folder_picker, validated_folder_name, validated_tab_file_name,
};
use crate::sql_utils::{split_sql_statements, sql_may_change_schema};
use crate::storage::{
    AppPreferences, create_workspace_from_config, load_connections, load_preferences,
    load_workspaces, migrate_workspace_snippets, save_connections, save_preferences,
    save_workspaces,
};
use crate::ui::theme::{WorkspacePalette, sync_gpui_theme};

use gpui::{
    AppContext, Context, Entity, EntityInputHandler, InteractiveElement, IntoElement, KeyDownEvent,
    MouseButton, ParentElement, Render, Styled, Subscription, Window, div, prelude::FluentBuilder,
    px,
};
use gpui_component::input::{InputEvent, InputState, Position};
use serde_json::{Map, Value};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    future::Future,
    path::PathBuf,
    sync::{Arc, OnceLock},
    time::Instant,
};
use uuid::Uuid;

gpui::actions!(sql_workspace, [RunSql]);

static TOKIO_RT: OnceLock<tokio::runtime::Runtime> = OnceLock::new();

pub fn tokio_runtime() -> &'static tokio::runtime::Runtime {
    TOKIO_RT.get_or_init(|| {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(4)
            .enable_all()
            .build()
            .expect("Failed to start Tokio runtime")
    })
}

pub fn spawn_tokio<F, T>(future: F) -> tokio::task::JoinHandle<T>
where
    F: Future<Output = T> + Send + 'static,
    T: Send + 'static,
{
    tokio_runtime().handle().spawn(future)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConnectionDialogTarget {
    ConnectWorkspace,
    EditWorkspace,
    SaveProfileOnly,
}

#[derive(Clone)]
struct SqlTabConnectionTarget {
    workspace_id: String,
    group_id: String,
    tab_id: String,
}

const CLOSED_SQL_TAB_LIMIT: usize = 32;

struct ClosedSqlTab {
    workspace_id: String,
    group_id: String,
    position: usize,
    tab: SqlTab,
}

impl ClosedSqlTab {
    fn restore(self, workspace: &mut WorkspaceDefinition) {
        let id = self.tab.id.clone();
        if let Some(layout) = &mut workspace.sql_layout
            && !layout.groups.is_empty()
        {
            let original = layout.groups.iter().position(|group| group.id == self.group_id);
            let index = original.or_else(|| {
                layout.groups.iter().position(|group| group.id == layout.active_group_id)
            }).unwrap_or(0);
            let group = &mut layout.groups[index];
            let position = original.map_or(group.tab_ids.len(), |_| self.position.min(group.tab_ids.len()));
            group.tab_ids.insert(position, id.clone());
            group.active_tab_id = id.clone();
            layout.active_group_id = group.id.clone();
        }
        workspace.active_sql_tab_id = Some(id);
        if workspace.sql_layout.as_ref().is_some_and(|layout| !layout.groups.is_empty()) {
            workspace.sql_tabs.push(self.tab);
        } else {
            workspace.sql_tabs.insert(self.position.min(workspace.sql_tabs.len()), self.tab);
        }
    }
}

struct GoToLineDialog {
    editor: Entity<InputState>,
    input: Entity<InputState>,
    error: bool,
}

pub struct ConnectionDialogState {
    pub open: bool,
    options_open: bool,
    pub target: ConnectionDialogTarget,
    pub editing_workspace_id: Option<String>,
    pub editing_profile_id: Option<String>,
    sql_tab_target: Option<SqlTabConnectionTarget>,
    keep_active_workspace: bool,
    pub engine: DbEngine,
    pub auth: String,
    pub ssl_mode: String,
    pub encrypt: bool,
    pub trust_certificate: bool,
    pub read_only: bool,
    pub color: Option<String>,
    pub busy: bool,
    pub testing: bool,
    pub error: Option<String>,
    pub notice: Option<String>,
    pub name_input: Entity<InputState>,
    pub host_input: Entity<InputState>,
    pub port_input: Entity<InputState>,
    pub database_input: Entity<InputState>,
    pub user_input: Entity<InputState>,
    pub password_input: Entity<InputState>,
}

pub struct SnippetSettingsDialogState {
    pub open: bool,
    pub selected_id: Option<String>,
    pub filter: Entity<InputState>,
    pub prefix_input: Entity<InputState>,
    pub error: Option<String>,
    pub body_input: Entity<InputState>,
}

#[derive(Clone, Debug)]
pub enum ConfirmAction {
    DeleteSqlFolderEntry { relative: PathBuf, directory: bool },
}

impl ConfirmAction {
    pub fn describe(&self) -> (String, String, String) {
        match self {
            ConfirmAction::DeleteSqlFolderEntry { relative, directory } => (
                "Delete SQL Folder entry".into(),
                format!("Delete {}{}?", relative.display(),
                    if *directory { " and all its contents" } else { "" }),
                "Delete".into(),
            ),
        }
    }
}

#[derive(Clone, Debug)]
pub struct StackedResultResize {
    pub result_key: String,
    pub set_index: usize,
    pub start_y: f32,
    pub start_height: f32,
}

struct SqlPaneResize {
    workspace_id: String,
    start_x: f32,
    start_ratio: f32,
    pane_width: f32,
}

enum SqlFolderNameAction {
    CreateFolder { parent: PathBuf },
    Rename { relative: PathBuf, directory: bool },
}

struct ResultsPaneResize {
    workspace_id: String,
    tab_id: String,
    start_y: f32,
    start_height: f32,
}

#[derive(Clone, Debug)]
pub struct StackScrollDrag {
    pub result_key: String,
    pub start_mouse_y: f32,
    pub start_scroll_y: f32,
    pub track_travel: f32,
    pub max_scroll_y: f32,
}

pub struct MaxLearningApp {
    pub pg_state: PgState,
    pub ms_state: MsState,
    pub preferences: AppPreferences,
    excel_import: Option<excel_import::ExcelImportDialog>,
    pub workspaces: Vec<WorkspaceDefinition>,
    pub active_workspace_id: Option<String>,
    pub saved_connections: Vec<ConnectionProfile>,

    resizing_results: Option<ResultsPaneResize>,
    resizing_sql_panes: Option<SqlPaneResize>,
    pub resizing_stacked_result: Option<StackedResultResize>,
    pub dragging_stack_scroll: Option<StackScrollDrag>,
    pub sql_files_open: bool,

    pub sql_folder_path: Option<PathBuf>,
    sql_folder_entries: HashMap<PathBuf, Vec<SqlFolderEntry>>,
    expanded_sql_folders: HashSet<PathBuf>,
    sql_file_move_pending: bool,
    sql_folder_relative: PathBuf,
    sql_folder_search: Entity<InputState>,
    choosing_sql_folder: bool,

    pub sql_editors: HashMap<String, Entity<InputState>>,
    sql_diagnostic_tasks: HashMap<String, gpui::Task<()>>,
    closed_sql_tabs: VecDeque<ClosedSqlTab>,
    pub sql_editor_subscriptions: HashMap<String, Subscription>,
    rename_sql_tab: Option<(String, String, Entity<InputState>)>,
    sql_folder_name_dialog: Option<(SqlFolderNameAction, Entity<InputState>)>,
    shortcut_dialog: Option<task_shortcuts::ShortcutDialog>,
    go_to_line: Option<GoToLineDialog>,
    pub sql_running_groups: HashSet<String>,
    pub sql_running_started: HashMap<String, Instant>,
    running_sql_targets: HashMap<String, (DbEngine, String)>,
    pub sql_results: HashMap<String, Arc<SqlExecutionResult>>,
    pub sql_result_tables: HashMap<String, Vec<Entity<result_table::ResultGridView>>>,
    pub sql_result_scrolls: HashMap<String, gpui::ScrollHandle>,
    pub stacked_result_heights: HashMap<String, Vec<f32>>,
    pub active_result_tab: HashMap<String, String>,

    pub connection_dialog: ConnectionDialogState,
    pub snippet_dialog: SnippetSettingsDialogState,
    pub confirm_action: Option<ConfirmAction>,
    pub notification: Option<String>,
    pending_sql_save: Option<gpui::Task<()>>,
    pending_editor_zoom_save: Option<gpui::Task<()>>,
    _shutdown_subscription: Subscription,
}

impl MaxLearningApp {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        sql_completion::register_sql_language();
        let mut preferences = load_preferences();
        sync_gpui_theme(preferences.dark_mode, cx);
        let saved_connections = load_connections();
        let mut persisted = load_workspaces();
        migrate_workspace_snippets(&mut preferences, &mut persisted);

        let connection_dialog = ConnectionDialogState {
            open: false,
            options_open: false,
            target: ConnectionDialogTarget::ConnectWorkspace,
            editing_workspace_id: None,
            editing_profile_id: None,
            sql_tab_target: None,
            keep_active_workspace: false,
            engine: DbEngine::Postgres,
            auth: "sql".into(),
            ssl_mode: "disable".into(),
            encrypt: false,
            trust_certificate: true,
            read_only: false,
            color: Some("#3b82f6".into()),
            busy: false,
            testing: false,
            error: None,
            notice: None,
            name_input: cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder("Local PostgreSQL")
                    .default_value("Local PostgreSQL")
            }),
            host_input: cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder("127.0.0.1")
                    .default_value("127.0.0.1")
            }),
            port_input: cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder("5432")
                    .default_value("5432")
            }),
            database_input: cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder("postgres")
                    .default_value("postgres")
            }),
            user_input: cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder("postgres")
                    .default_value("postgres")
            }),
            password_input: cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder("Database password")
                    .masked(true)
            }),
        };

        let snippet_dialog = SnippetSettingsDialogState {
            open: false,
            selected_id: None,
            filter: cx.new(|cx| InputState::new(window, cx).placeholder("Search snippets")),
            prefix_input: cx.new(|cx| InputState::new(window, cx).placeholder("ssf")),
            error: None,
            body_input: cx.new(|cx| {
                InputState::new(window, cx)
                    .code_editor("sql")
                    .line_number(true)
            }),
        };

        let sql_folder_path = sql_folder().ok().flatten();
        let sql_folder_entries = sql_folder_path.as_ref().map_or_else(HashMap::new, |_| {
            HashMap::from([(PathBuf::new(), list_sql_folder(PathBuf::new()).unwrap_or_default())])
        });

        let active_workspace_id = persisted
            .active_workspace_id
            .or_else(|| persisted.workspaces.first().map(|w| w.id.clone()));

        let shutdown = cx.on_app_quit(|this, _| {
            this.persist_workspaces();
            // GPUI gives quit futures only 100 ms. Flush before returning that future,
            // so a large catalog cannot cause the last SQL edit to be lost on Cmd+Q.
            if let Err(error) = crate::storage::flush_workspaces() {
                eprintln!("Could not flush SQL workspace on exit: {error}");
            }
            async {}
        });
        let view = cx.weak_entity();
        window.on_window_should_close(cx, move |_, cx| {
            let _ = view.update(cx, |this, _| this.persist_workspaces());
            if let Err(error) = crate::storage::flush_workspaces() {
                eprintln!("Could not flush SQL workspace on window close: {error}");
            }
            if cx.windows().len() == 1 {
                // Closing the last window should follow the same graceful shutdown as Cmd+Q.
                // GPUI's macOS native close callback can abort while tearing down the window.
                // quit() queues termination, so AppKit resumes after this callback returns.
                cx.quit();
                false
            } else {
                true
            }
        });

        let mut app = Self {
            pg_state: PgState::default(),
            ms_state: MsState::default(),
            preferences,
            excel_import: None,
            workspaces: persisted.workspaces,
            active_workspace_id,
            saved_connections,
            resizing_results: None,
            resizing_sql_panes: None,
            resizing_stacked_result: None,
            dragging_stack_scroll: None,
            sql_files_open: false,
            sql_folder_path,
            sql_folder_entries,
            expanded_sql_folders: HashSet::new(),
            sql_file_move_pending: false,
            sql_folder_relative: PathBuf::new(),
            sql_folder_search: cx.new(|cx| InputState::new(window, cx).placeholder("Find SQL files")),
            choosing_sql_folder: false,
            sql_editors: HashMap::new(),
            sql_diagnostic_tasks: HashMap::new(),
            closed_sql_tabs: VecDeque::new(),
            sql_editor_subscriptions: HashMap::new(),
            rename_sql_tab: None,
            sql_folder_name_dialog: None,
            shortcut_dialog: None,
            go_to_line: None,
            sql_running_groups: HashSet::new(),
            sql_running_started: HashMap::new(),
            running_sql_targets: HashMap::new(),
            sql_results: HashMap::new(),
            sql_result_tables: HashMap::new(),
            sql_result_scrolls: HashMap::new(),
            stacked_result_heights: HashMap::new(),
            active_result_tab: HashMap::new(),
            connection_dialog,
            snippet_dialog,
            confirm_action: None,
            notification: None,
            pending_sql_save: None,
            pending_editor_zoom_save: None,
            _shutdown_subscription: shutdown,
        };

        let snippet_filter = cx.subscribe(&app.snippet_dialog.filter, |_, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        });
        app.sql_editor_subscriptions.insert("snippet-filter".into(), snippet_filter);
        let subscription = cx.subscribe(&app.sql_folder_search, |_, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        });
        app.sql_editor_subscriptions.insert("sql-folder-search".into(), subscription);
        let subscription = cx.subscribe(&app.connection_dialog.password_input, |app, _, event, cx| {
            if app.connection_dialog.open && matches!(event, InputEvent::PressEnter { secondary: false }) {
                app.submit_dialog_connection(cx);
            }
        });
        app.sql_editor_subscriptions.insert("connection-password".into(), subscription);
        app.ensure_sql_editors_for_all_tabs(window, cx);
        app
    }

    pub fn active_workspace(&self) -> Option<&WorkspaceDefinition> {
        let id = self.active_workspace_id.as_deref()?;
        self.workspaces.iter().find(|w| w.id == id)
    }

    pub fn active_workspace_mut(&mut self) -> Option<&mut WorkspaceDefinition> {
        let id = self.active_workspace_id.clone()?;
        self.workspaces.iter_mut().find(|w| w.id == id)
    }

    pub fn persist_workspaces(&self) {
        save_workspaces(&self.workspaces, self.active_workspace_id.as_deref());
    }

    pub fn set_notification(&mut self, msg: String, cx: &mut Context<Self>) {
        self.notification = Some(msg.clone());
        cx.notify();
        cx.spawn(async move |this, cx| {
            let _ = spawn_tokio(async {
                tokio::time::sleep(std::time::Duration::from_secs(4)).await;
            })
            .await;
            let _ = this.update(cx, |this, cx| {
                if this.notification.as_deref() == Some(msg.as_str()) {
                    this.notification = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn toggle_dark_mode(&mut self, cx: &mut Context<Self>) {
        self.preferences.dark_mode = !self.preferences.dark_mode;
        sync_gpui_theme(self.preferences.dark_mode, cx);
        save_preferences(&self.preferences);
        cx.notify();
    }

    pub fn ensure_sql_editors_for_all_tabs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut tabs_to_init = Vec::new();
        for ws in &self.workspaces {
            for tab in &ws.sql_tabs {
                if !self.sql_editors.contains_key(&tab.id) {
                    tabs_to_init.push((tab.id.clone(), tab.sql.clone()));
                }
            }
        }
        for (tab_id, initial_sql) in tabs_to_init {
            let provider = std::rc::Rc::new(sql_completion::SqlCompletion::new(
                cx.weak_entity(),
                tab_id.clone(),
            ));
            let editor = cx.new(|cx| {
                let mut input = InputState::new(window, cx)
                    .code_editor("sql")
                    .line_number(true)
                    .searchable(true)
                    .default_value(initial_sql);
                input.lsp.completion_provider = Some(provider);
                input
            });
            let tid_sub = tab_id.clone();
            let sub = cx.subscribe(&editor, move |this, state, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Focus) {
                    this.clear_result_selections_except(None, cx);
                    if let Some(gid) = this.active_workspace().and_then(|ws| {
                        ws.sql_layout.as_ref()?.groups.iter().find_map(|g| {
                            (g.active_tab_id == tid_sub || g.tab_ids.contains(&tid_sub))
                                .then(|| g.id.clone())
                        })
                    }) {
                        this.focus_sql_group(&gid, cx);
                    }
                } else if matches!(event, InputEvent::Change) {
                    if let Some(tab) = this.workspaces.iter_mut()
                        .find_map(|ws| ws.sql_tabs.iter_mut().find(|tab| tab.id == tid_sub))
                    {
                        tab.sql = state.read(cx).text().to_string();
                    }
                    this.schedule_sql_diagnostics(&tid_sub, cx);
                    // Cancel the previous timer; avoid snapshotting the entire catalog per keystroke.
                    this.pending_sql_save = Some(cx.spawn(async move |this, cx| {
                        gpui::Timer::after(std::time::Duration::from_millis(600)).await;
                        let _ = this.update(cx, |this, _| this.persist_workspaces());
                    }));
                }
            });
            self.sql_editors.insert(tab_id.clone(), editor);
            self.schedule_sql_diagnostics(&tab_id, cx);
            self.sql_editor_subscriptions.insert(tab_id, sub);
        }
    }

    fn schedule_sql_diagnostics(&mut self, tab_id: &str, cx: &mut Context<Self>) {
        self.sql_diagnostic_tasks.remove(tab_id);
        let Some(editor) = self.sql_editors.get(tab_id) else { return };
        let Some(engine) = self.workspaces.iter().find_map(|workspace| {
            let tab = workspace.sql_tabs.iter().find(|tab| tab.id == tab_id)?;
            Some(self.sql_tab_connection(workspace, tab).unwrap_or(workspace).source.kind)
        }) else { return };
        let text = editor.read(cx).text().clone();
        let editor = editor.downgrade();
        let executor = cx.background_executor().clone();
        let tab = tab_id.to_owned();
        let task = cx.spawn(async move |app, cx| {
            gpui::Timer::after(std::time::Duration::from_millis(350)).await;
            let (text, (syntax, names)) = executor.spawn(async move {
                let analysis = sql_diagnostics::analyze_sql(&text, engine);
                (text, analysis)
            }).await;
            let diagnostic = syntax.or_else(|| {
                if names.is_empty() {
                    return None;
                }
                app.read_with(cx, |app, _| {
                    let (workspace, tab) = app.workspaces.iter().find_map(|workspace| {
                        let tab = workspace.sql_tabs.iter().find(|entry| entry.id == tab)?;
                        Some((workspace, tab))
                    })?;
                    let connection = app.sql_tab_connection(workspace, tab)?;
                    if connection.source.kind != engine {
                        return None;
                    }
                    let database = tab.target_database(&connection.source.config.database);
                    let catalog = if database == connection.source.config.database {
                        &connection.schema
                    } else {
                        connection.database_schemas.get(database)?
                    };
                    sql_diagnostics::catalog_diagnostic(&text, engine, database, catalog, &names)
                }).ok().flatten()
            });
            let _ = editor.update(cx, |editor, cx| {
                if editor.text() != &text {
                    return;
                }
                if let Some(diagnostics) = editor.diagnostics_mut()
                    && (diagnostic.is_some() || !diagnostics.is_empty())
                {
                    diagnostics.reset(&text);
                    diagnostics.extend(diagnostic);
                    cx.notify();
                }
            });
        });
        self.sql_diagnostic_tasks.insert(tab_id.to_owned(), task);
    }

    fn clear_result_selections_except(&self, active_grid: Option<gpui::EntityId>, cx: &mut gpui::App) {
        for grid in self.sql_result_tables.values().flatten() {
            if active_grid == Some(grid.entity_id()) {
                continue;
            }
            let table = grid.read(cx).table.clone();
            if table.read(cx).delegate().selection.is_some() {
                table.update(cx, |table, cx| {
                    table.delegate_mut().clear_selection();
                    cx.notify();
                });
            }
        }
    }

    // =========================================================================
    // Connection Dialog & Database Lifecycle
    // =========================================================================

    fn open_active_connection_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let target = match self.active_results_tab() {
            Some((workspace, tab)) => self.sql_tab_connection(workspace, tab),
            None => self.active_workspace(),
        };
        match target.map(|ws| (ws.id.clone(), ws.is_connected())) {
            Some((id, true)) => {
                self.open_edit_workspace_connection_dialog(&id, window, cx);
                self.connection_dialog.keep_active_workspace = true;
            }
            Some((id, false)) => self.open_reconnect_dialog(&id, window, cx),
            None => self.open_new_connection_dialog(ConnectionDialogTarget::ConnectWorkspace, window, cx),
        }
    }

    fn open_reconnect_dialog(&mut self, workspace_id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.open_edit_workspace_connection_dialog(workspace_id, window, cx);
        self.connection_dialog.keep_active_workspace = true;
        let dialog = &self.connection_dialog;
        if dialog.engine != DbEngine::Mssql || dialog.auth != "windows" {
            dialog.password_input.update(cx, |input, cx| input.focus(window, cx));
        }
    }

    pub fn open_new_connection_dialog(
        &mut self,
        target: ConnectionDialogTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.connection_dialog.sql_tab_target = None;
        self.connection_dialog.keep_active_workspace = false;
        self.connection_dialog.open = true;
        self.connection_dialog.options_open = false;
        self.connection_dialog.target = target;
        self.connection_dialog.editing_workspace_id = None;
        self.connection_dialog.editing_profile_id = None;
        self.connection_dialog.error = None;
        self.connection_dialog.notice = None;
        self.set_dialog_engine(DbEngine::Postgres, window, cx);
        cx.notify();
    }

    pub fn open_edit_workspace_connection_dialog(
        &mut self,
        workspace_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(ws) = self
            .workspaces
            .iter()
            .find(|w| w.id == workspace_id)
            .cloned()
        else {
            return;
        };
        let cfg = ws.source.config;
        self.connection_dialog.sql_tab_target = None;
        self.connection_dialog.keep_active_workspace = false;
        self.connection_dialog.open = true;
        self.connection_dialog.options_open = false;
        self.connection_dialog.target = ConnectionDialogTarget::EditWorkspace;
        self.connection_dialog.editing_workspace_id = Some(ws.id);
        self.connection_dialog.editing_profile_id = None;
        self.connection_dialog.engine = cfg.engine;
        self.connection_dialog.auth = cfg.auth;
        self.connection_dialog.ssl_mode = cfg.ssl_mode;
        self.connection_dialog.encrypt = cfg.encrypt;
        self.connection_dialog.trust_certificate = cfg.trust_certificate;
        self.connection_dialog.read_only = cfg.read_only;
        self.connection_dialog.color = ws.source.color;
        self.connection_dialog.error = None;
        self.connection_dialog.notice = None;

        self.connection_dialog
            .name_input
            .update(cx, |i, cx| i.set_value(ws.name, window, cx));
        self.connection_dialog
            .host_input
            .update(cx, |i, cx| i.set_value(cfg.host, window, cx));
        self.connection_dialog
            .port_input
            .update(cx, |i, cx| i.set_value(cfg.port.to_string(), window, cx));
        self.connection_dialog
            .database_input
            .update(cx, |i, cx| i.set_value(cfg.database, window, cx));
        self.connection_dialog
            .user_input
            .update(cx, |i, cx| i.set_value(cfg.user, window, cx));
        self.connection_dialog
            .password_input
            .update(cx, |i, cx| i.set_value(String::new(), window, cx));
        cx.notify();
    }

    pub fn set_dialog_engine(
        &mut self,
        engine: DbEngine,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.connection_dialog.engine = engine;
        self.connection_dialog.error = None;
        self.connection_dialog.notice = None;
        match engine {
            DbEngine::Postgres => {
                self.connection_dialog
                    .name_input
                    .update(cx, |i, cx| i.set_value("Local PostgreSQL", window, cx));
                self.connection_dialog
                    .port_input
                    .update(cx, |i, cx| i.set_value("5432", window, cx));
                self.connection_dialog
                    .database_input
                    .update(cx, |i, cx| i.set_value("postgres", window, cx));
                self.connection_dialog
                    .user_input
                    .update(cx, |i, cx| i.set_value("postgres", window, cx));
            }
            DbEngine::Mssql => {
                self.connection_dialog
                    .name_input
                    .update(cx, |i, cx| i.set_value("Local SQL Server", window, cx));
                self.connection_dialog
                    .port_input
                    .update(cx, |i, cx| i.set_value("1433", window, cx));
                self.connection_dialog
                    .database_input
                    .update(cx, |i, cx| i.set_value("master", window, cx));
                self.connection_dialog
                    .user_input
                    .update(cx, |i, cx| i.set_value("sa", window, cx));
            }
        }
        cx.notify();
    }

    fn read_dialog_remote_config(&self, cx: &Context<Self>) -> (String, RemoteConfig, String) {
        let dlg = &self.connection_dialog;
        let name = dlg.name_input.read(cx).value().trim().to_string();
        let host = dlg.host_input.read(cx).value().trim().to_string();
        let port = dlg
            .port_input
            .read(cx)
            .value()
            .trim()
            .parse::<u16>()
            .unwrap_or_else(|_| dlg.engine.default_port());
        let database = dlg.database_input.read(cx).value().trim().to_string();
        let user = dlg.user_input.read(cx).value().trim().to_string();
        let password = dlg.password_input.read(cx).value().to_string();

        let fallback_name = if name.is_empty() {
            format!("{} ({host}:{port}/{database})", dlg.engine.label())
        } else {
            name
        };

        let cfg = RemoteConfig {
            engine: dlg.engine,
            host,
            port,
            database,
            auth: dlg.auth.clone(),
            user,
            ssl_mode: dlg.ssl_mode.clone(),
            encrypt: dlg.encrypt,
            trust_certificate: dlg.trust_certificate,
            read_only: dlg.read_only,
        };
        (fallback_name, cfg, password)
    }

    fn dismiss_connection_dialog(&mut self, cx: &mut Context<Self>) {
        if !self.connection_dialog.busy && !self.connection_dialog.testing {
            self.connection_dialog.open = false;
            cx.notify();
        }
    }

    pub fn test_dialog_connection(&mut self, cx: &mut Context<Self>) {
        if self.connection_dialog.testing || self.connection_dialog.busy {
            return;
        }
        let (_name, cfg, password) = self.read_dialog_remote_config(cx);
        self.connection_dialog.testing = true;
        self.connection_dialog.error = None;
        self.connection_dialog.notice = None;
        cx.notify();

        cx.spawn(async move |this, cx| {
            let outcome: Result<String, String> = spawn_tokio(async move {
                match cfg.engine {
                    DbEngine::Postgres => {
                        let pg_cfg = PgConfig {
                            host: cfg.host,
                            port: cfg.port,
                            database: cfg.database,
                            user: cfg.user,
                            ssl_mode: cfg.ssl_mode,
                            read_only: cfg.read_only,
                        };
                        let res = pg_test_connection(pg_cfg, password)
                            .await
                            .map_err(|e| e.message)?;
                        let ver = res["serverVersion"].as_str().unwrap_or("PostgreSQL");
                        Ok(format!("Connected to PostgreSQL ({ver})"))
                    }
                    DbEngine::Mssql => {
                        let ms_cfg = MsConfig {
                            auth: cfg.auth,
                            host: cfg.host,
                            port: cfg.port,
                            database: cfg.database,
                            user: cfg.user,
                            encrypt: cfg.encrypt,
                            trust_certificate: cfg.trust_certificate,
                            read_only: cfg.read_only,
                        };
                        let res = ms_test_connection(ms_cfg, password)
                            .await
                            .map_err(|e| e.message)?;
                        let ver = res["serverVersion"].as_str().unwrap_or("SQL Server");
                        Ok(format!("Connected to SQL Server ({ver})"))
                    }
                }
            })
            .await
            .unwrap_or_else(|e| Err(e.to_string()));

            let _ = this.update(cx, |this, cx| {
                this.connection_dialog.testing = false;
                match outcome {
                    Ok(msg) => this.connection_dialog.notice = Some(msg),
                    Err(err) => this.connection_dialog.error = Some(err),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn submit_dialog_connection(&mut self, cx: &mut Context<Self>) {
        if self.connection_dialog.busy || self.connection_dialog.testing {
            return;
        }
        let (name, cfg, password) = self.read_dialog_remote_config(cx);
        let color = self.connection_dialog.color.clone();
        let target = self.connection_dialog.target;
        let editing_ws_id = Self::connection_workspace_id(
            &self.workspaces, self.connection_dialog.editing_workspace_id.as_deref(), &cfg,
        );
        let sql_tab_target = self.connection_dialog.sql_tab_target.clone();
        let keep_query_workspace = self.connection_dialog.keep_active_workspace
            || self.active_results_tab().is_some_and(|(owner, tab)| {
            tab.connection_id.as_ref() == editing_ws_id.as_ref()
                && editing_ws_id.as_ref().is_some_and(|id| id != &owner.id)
        });
        let editing_prof_id = self.connection_dialog.editing_profile_id.clone();

        if matches!(target, ConnectionDialogTarget::SaveProfileOnly) {
            if let Some(pid) = editing_prof_id {
                if let Some(p) = self.saved_connections.iter_mut().find(|p| p.id == pid) {
                    p.name = name;
                    p.config = cfg;
                    p.color = color;
                    p.updated_at = chrono::Utc::now().to_rfc3339();
                }
            } else {
                self.saved_connections.push(ConnectionProfile {
                    id: format!("conn-{}", Uuid::new_v4()),
                    name,
                    config: cfg,
                    color,
                    updated_at: chrono::Utc::now().to_rfc3339(),
                });
            }
            save_connections(&self.saved_connections);
            self.connection_dialog.open = false;
            cx.notify();
            return;
        }

        if let Some(ws) = editing_ws_id.as_ref().and_then(|id| self.workspaces.iter().find(|ws| &ws.id == id))
            && self.running_sql_targets.values().any(|(engine, session)| {
                *engine == ws.source.kind && (ws.source.session_id.as_ref() == Some(session)
                    || ws.source.database_sessions.values().any(|id| id == session))
            })
        {
            self.connection_dialog.error = Some("Stop the running query before reconnecting this server.".into());
            cx.notify();
            return;
        }
        self.connection_dialog.busy = true;
        self.connection_dialog.error = None;
        self.connection_dialog.notice = None;
        cx.notify();

        let pg_state = self.pg_state.clone();
        let ms_state = self.ms_state.clone();

        cx.spawn(async move |this, cx| {
            let cfg_clone = cfg.clone();
            let outcome: Result<(String, String, DatabaseSchema, Vec<String>), String> =
                spawn_tokio(async move {
                    match cfg_clone.engine {
                        DbEngine::Postgres => {
                            let pg_cfg = PgConfig {
                                host: cfg_clone.host.clone(),
                                port: cfg_clone.port,
                                database: cfg_clone.database.clone(),
                                user: cfg_clone.user.clone(),
                                ssl_mode: cfg_clone.ssl_mode.clone(),
                                read_only: cfg_clone.read_only,
                            };
                            let info = pg_connect(&pg_state, pg_cfg, password)
                                .await
                                .map_err(|e| e.message)?;
                            let session_id =
                                info["sessionId"].as_str().unwrap_or_default().to_string();
                            let version = info["serverVersion"]
                                .as_str()
                                .unwrap_or_default()
                                .to_string();
                            let schema = DatabaseSchema::from_catalog_json(&info["catalog"]);
                            let dbs = pg_databases(&pg_state, session_id.clone())
                                .await
                                .unwrap_or_else(|_| vec![cfg_clone.database.clone()]);
                            Ok((session_id, version, schema, dbs))
                        }
                        DbEngine::Mssql => {
                            let ms_cfg = MsConfig {
                                auth: cfg_clone.auth.clone(),
                                host: cfg_clone.host.clone(),
                                port: cfg_clone.port,
                                database: cfg_clone.database.clone(),
                                user: cfg_clone.user.clone(),
                                encrypt: cfg_clone.encrypt,
                                trust_certificate: cfg_clone.trust_certificate,
                                read_only: cfg_clone.read_only,
                            };
                            let info = ms_connect(&ms_state, ms_cfg, password)
                                .await
                                .map_err(|e| e.message)?;
                            let session_id =
                                info["sessionId"].as_str().unwrap_or_default().to_string();
                            let version = info["serverVersion"]
                                .as_str()
                                .unwrap_or_default()
                                .to_string();
                            let schema = DatabaseSchema::from_catalog_json(&info["catalog"]);
                            let dbs = ms_databases(&ms_state, session_id.clone())
                                .await
                                .unwrap_or_else(|_| vec![cfg_clone.database.clone()]);
                            Ok((session_id, version, schema, dbs))
                        }
                    }
                })
                .await
                .unwrap_or_else(|e| Err(e.to_string()));

            let _ = this.update(cx, |this, cx| {
                this.connection_dialog.busy = false;
                match outcome {
                    Ok((session_id, version, schema, dbs)) => {
                        let source = WorkspaceSource {
                            kind: cfg.engine,
                            config: cfg.clone(),
                            color,
                            session_id: Some(session_id.clone()),
                            server_version: Some(version),
                            available_databases: dbs,
                            database_sessions: HashMap::from([(cfg.database.clone(), session_id)]),
                        };
                        let ws_id = if let Some(edit_id) = editing_ws_id {
                            if let Some(ws) = this.workspaces.iter_mut().find(|w| w.id == edit_id) {
                                ws.name = name;
                                let (engine, previous_sessions) = Self::replace_workspace_connection(ws, source, schema);
                                for id in previous_sessions {
                                    this.disconnect_sql_session(engine, id);
                                }
                            }
                            edit_id
                        } else {
                            let mut ws = create_workspace_from_config(name, cfg.clone(), source.color.clone());
                            Self::replace_workspace_connection(&mut ws, source, schema);
                            let id = ws.id.clone();
                            this.workspaces.push(ws);
                            id
                        };
                        if let Some(tab) = sql_tab_target {
                            this.set_sql_tab_connection(
                                &tab.workspace_id, &tab.group_id, &tab.tab_id, &ws_id, None, cx,
                            );
                        } else if !keep_query_workspace {
                            this.active_workspace_id = Some(ws_id);
                        }
                        this.connection_dialog.sql_tab_target = None;
                        this.connection_dialog.open = false;
                        this.persist_workspaces();
                    }
                    Err(err) => {
                        this.connection_dialog.error = Some(err);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn open_saved_connection_profile(
        &mut self,
        profile_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(prof) = self
            .saved_connections
            .iter()
            .find(|p| p.id == profile_id)
            .cloned()
        else {
            return;
        };
        let cfg = prof.config;
        self.connection_dialog.sql_tab_target = None;
        self.connection_dialog.keep_active_workspace = false;
        self.connection_dialog.open = true;
        self.connection_dialog.options_open = false;
        self.connection_dialog.target = ConnectionDialogTarget::ConnectWorkspace;
        self.connection_dialog.editing_profile_id = None;
        self.connection_dialog.editing_workspace_id = None;
        self.connection_dialog.engine = cfg.engine;
        self.connection_dialog.auth = cfg.auth;
        self.connection_dialog.ssl_mode = cfg.ssl_mode;
        self.connection_dialog.encrypt = cfg.encrypt;
        self.connection_dialog.trust_certificate = cfg.trust_certificate;
        self.connection_dialog.read_only = cfg.read_only;
        self.connection_dialog.color = prof.color;
        self.connection_dialog.error = None;
        self.connection_dialog.notice = None;

        self.connection_dialog
            .name_input
            .update(cx, |i, cx| i.set_value(prof.name, window, cx));
        self.connection_dialog
            .host_input
            .update(cx, |i, cx| i.set_value(cfg.host, window, cx));
        self.connection_dialog
            .port_input
            .update(cx, |i, cx| i.set_value(cfg.port.to_string(), window, cx));
        self.connection_dialog
            .database_input
            .update(cx, |i, cx| i.set_value(cfg.database, window, cx));
        self.connection_dialog
            .user_input
            .update(cx, |i, cx| i.set_value(cfg.user, window, cx));
        self.connection_dialog
            .password_input
            .update(cx, |i, cx| i.set_value(String::new(), window, cx));
        cx.notify();
    }

    pub fn set_workspace_color(
        &mut self,
        workspace_id: &str,
        color: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if let Some(ws) = self.workspaces.iter_mut().find(|w| w.id == workspace_id) {
            ws.source.color = color;
            self.persist_workspaces();
            cx.notify();
        }
    }

    pub fn refresh_workspace_catalog(&mut self, workspace_id: &str, cx: &mut Context<Self>) {
        let Some(ws) = self.workspaces.iter().find(|w| w.id == workspace_id) else {
            return;
        };
        let Some(session_id) = ws.source.session_id.clone() else {
            self.set_notification(
                "Connection is offline. Click Edit Connection to reconnect.".into(),
                cx,
            );
            return;
        };
        let engine = ws.source.kind;
        let ws_id = workspace_id.to_string();
        let pg_state = self.pg_state.clone();
        let ms_state = self.ms_state.clone();

        cx.spawn(async move |this, cx| {
            let outcome: Result<(DatabaseSchema, Vec<String>), String> = spawn_tokio(async move {
                match engine {
                    DbEngine::Postgres => {
                        let cat = pg_catalog(&pg_state, session_id.clone())
                            .await
                            .map_err(|e| e.message)?;
                        let dbs = pg_databases(&pg_state, session_id)
                            .await
                            .unwrap_or_default();
                        Ok((DatabaseSchema::from_catalog_json(&cat), dbs))
                    }
                    DbEngine::Mssql => {
                        let cat = ms_catalog(&ms_state, session_id.clone())
                            .await
                            .map_err(|e| e.message)?;
                        let dbs = ms_databases(&ms_state, session_id)
                            .await
                            .unwrap_or_default();
                        Ok((DatabaseSchema::from_catalog_json(&cat), dbs))
                    }
                }
            })
            .await
            .unwrap_or_else(|e| Err(e.to_string()));

            let _ = this.update(cx, |this, cx| {
                match outcome {
                    Ok((schema, dbs)) => {
                        if let Some(ws) = this.workspaces.iter_mut().find(|w| w.id == ws_id) {
                            let cur_db = ws.source.config.database.clone();
                            ws.schema = schema.clone();
                            ws.database_schemas.insert(cur_db, schema);
                            if !dbs.is_empty() {
                                ws.source.available_databases = dbs;
                            }
                        }
                        this.persist_workspaces();
                        this.set_notification("Refreshed database schema".into(), cx);
                    }
                    Err(err) => {
                        this.set_notification(format!("Refresh failed: {err}"), cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn execute_confirmed_action(
        &mut self,
        action: ConfirmAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.confirm_action = None;
        match action {
            ConfirmAction::DeleteSqlFolderEntry { relative, directory } => {
                if let Err(error) = self.delete_sql_folder_entry(&relative, directory, cx) {
                    self.set_notification(error, cx);
                } else {
                    self.focus_active_sql_editor(window, cx);
                }
            }
        }
    }

    // =========================================================================
    // SQL Tabs, Split Panes, Query Execution & Cancellation
    // =========================================================================

    fn active_results_tab(&self) -> Option<(&WorkspaceDefinition, &SqlTab)> {
        let ws = self.active_workspace()?;
        let tab = if let Some(pane) = ws.sql_layout.as_ref().and_then(SqlLayout::active_pane) {
            pane.tab_ids.iter().find(|id| **id == pane.active_tab_id)
                .or_else(|| pane.tab_ids.first())
                .and_then(|id| ws.sql_tabs.iter().find(|tab| &tab.id == id))
        } else {
            ws.sql_tabs.iter().find(|tab| Some(&tab.id) == ws.active_sql_tab_id.as_ref())
                .or_else(|| ws.sql_tabs.first())
        }?;
        Some((ws, tab))
    }

    fn active_results_open(&self) -> bool {
        self.active_results_tab().is_some_and(|(_, tab)| tab.results.open)
    }

    fn sql_tab_connection<'a>(
        &'a self,
        workspace: &'a WorkspaceDefinition,
        tab: &SqlTab,
    ) -> Option<&'a WorkspaceDefinition> {
        match tab.connection_id.as_deref() {
            Some(id) => self.workspaces.iter().find(|ws| ws.id == id),
            None => Some(workspace),
        }
    }

    fn set_sql_tab_connection(
        &mut self,
        workspace_id: &str,
        group_id: &str,
        tab_id: &str,
        connection_id: &str,
        database: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        if self.sql_running_groups.contains(group_id) {
            return;
        }
        let Some(connection) = self.workspaces.iter().find(|ws| ws.id == connection_id) else {
            return;
        };
        let default_database = connection.source.config.database.clone();
        let Some(tab) = self.workspaces.iter_mut().find(|ws| ws.id == workspace_id)
            .and_then(|ws| ws.sql_tabs.iter_mut().find(|tab| tab.id == tab_id))
        else {
            return;
        };
        let target = (connection_id != workspace_id).then(|| connection_id.to_owned());
        let database = database.unwrap_or_else(|| {
            if tab.connection_id == target { tab.target_database(&default_database) } else { &default_database }
        }).to_owned();
        if tab.connection_id == target && tab.query_database.as_deref() == Some(database.as_str()) {
            return;
        }
        tab.connection_id = target;
        tab.query_database = Some(database);
        self.sql_results.remove(tab_id);
        self.sql_result_tables.remove(tab_id);
        self.sql_result_scrolls.remove(tab_id);
        self.stacked_result_heights.remove(tab_id);
        self.active_result_tab.remove(tab_id);
        self.schedule_sql_diagnostics(tab_id, cx);
        self.persist_workspaces();
        cx.notify();
    }

    fn open_connection_for_sql_tab(
        &mut self,
        tab: SqlTabConnectionTarget,
        profile_id: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.sql_running_groups.contains(&tab.group_id) {
            return;
        }
        if let Some(profile_id) = profile_id {
            if !self.saved_connections.iter().any(|profile| profile.id == profile_id) {
                return;
            }
            self.open_saved_connection_profile(profile_id, window, cx);
        } else {
            self.open_new_connection_dialog(ConnectionDialogTarget::ConnectWorkspace, window, cx);
        }
        self.connection_dialog.sql_tab_target = Some(tab);
    }

    fn toggle_active_results(&mut self, cx: &mut Context<Self>) {
        let Some((ws, tab)) = self.active_results_tab() else { return };
        let (workspace_id, tab_id) = (ws.id.clone(), tab.id.clone());
        if let Some(results) = self.tab_results_mut(&workspace_id, &tab_id) {
            results.open = !results.open;
            self.persist_workspaces();
            cx.notify();
        }
    }

    fn tab_results_mut(&mut self, workspace_id: &str, tab_id: &str) -> Option<&mut SqlTabResults> {
        self.workspaces.iter_mut().find(|ws| ws.id == workspace_id)?
            .sql_tabs.iter_mut().find(|tab| tab.id == tab_id)
            .map(|tab| &mut tab.results)
    }

    fn finish_results_resize(&mut self) {
        if let Some(resize) = self.resizing_results.take()
            && self.tab_results_mut(&resize.workspace_id, &resize.tab_id)
                .and_then(|results| results.height)
                .is_some_and(|height| height != resize.start_height)
        {
            self.persist_workspaces();
        }
    }

    fn prune_sql_results(&mut self) {
        let tabs: HashSet<String> = self
            .workspaces
            .iter()
            .flat_map(|w| w.sql_tabs.iter().map(|t| t.id.clone()))
            .collect();
        self.sql_results.retain(|id, _| tabs.contains(id));
        self.sql_result_tables.retain(|id, _| tabs.contains(id));
        self.sql_result_scrolls.retain(|id, _| tabs.contains(id));
        self.stacked_result_heights.retain(|id, _| tabs.contains(id));
        self.active_result_tab.retain(|id, _| tabs.contains(id));
    }

    pub fn focus_sql_group(&mut self, group_id: &str, cx: &mut Context<Self>) {
        if let Some(ws) = self.active_workspace_mut() {
            if let Some(ref mut layout) = ws.sql_layout {
                if layout.active_group_id == group_id {
                    return;
                }
                layout.active_group_id = group_id.to_string();
                if let Some(g) = layout.groups.iter().find(|g| g.id == group_id) {
                    ws.active_sql_tab_id =
                        (!g.active_tab_id.is_empty()).then(|| g.active_tab_id.clone());
                }
            }
            cx.notify();
        }
    }

    pub fn activate_sql_tab(&mut self, group_id: &str, tab_id: &str, cx: &mut Context<Self>) {
        if let Some(ws) = self.active_workspace_mut() {
            ws.active_sql_tab_id = Some(tab_id.to_string());
            if let Some(ref mut layout) = ws.sql_layout {
                layout.active_group_id = group_id.to_string();
                if let Some(g) = layout.groups.iter_mut().find(|g| g.id == group_id) {
                    g.active_tab_id = tab_id.to_string();
                }
            }
            self.persist_workspaces();
            cx.notify();
        }
    }

    // Reconnect replaces transient connection data, preserving every SQL tab and its ID.
    fn replace_workspace_connection(
        workspace: &mut WorkspaceDefinition,
        source: WorkspaceSource,
        schema: DatabaseSchema,
    ) -> (DbEngine, HashSet<String>) {
        let previous_engine = workspace.source.kind;
        let previous_sessions = workspace.source.database_sessions.values()
            .chain(workspace.source.session_id.iter()).cloned().collect();
        if workspace.source.config != source.config {
            workspace.database_schemas.clear();
        }
        if workspace.active_table_id.is_empty()
            && let Some(table) = schema.tables.first()
        {
            workspace.active_table_id = table.id.clone();
            workspace.open_table_ids = vec![table.id.clone()];
        }
        workspace.database_schemas.insert(source.config.database.clone(), schema.clone());
        workspace.schema = schema;
        workspace.source = source;
        (previous_engine, previous_sessions)
    }

    fn connection_workspace_id(
        workspaces: &[WorkspaceDefinition],
        editing_id: Option<&str>,
        config: &RemoteConfig,
    ) -> Option<String> {
        editing_id.map(str::to_owned).or_else(|| workspaces.iter()
            .find(|workspace| workspace.source.config == *config)
            .map(|workspace| workspace.id.clone()))
    }

    fn new_sql_tab_target(
        workspaces: &[WorkspaceDefinition],
        workspace: &WorkspaceDefinition,
        group_id: &str,
    ) -> (Option<String>, String) {
        let active_id = workspace.sql_layout.as_ref()
            .and_then(|layout| layout.groups.iter().find(|group| group.id == group_id))
            .map(|group| group.active_tab_id.as_str())
            .or(workspace.active_sql_tab_id.as_deref());
        let active = active_id.and_then(|id| workspace.sql_tabs.iter().find(|tab| tab.id == id));
        let connection_id = active.and_then(|tab| tab.connection_id.clone());
        let connection = connection_id.as_deref()
            .and_then(|id| workspaces.iter().find(|workspace| workspace.id == id))
            .unwrap_or(workspace);
        let database = active.map_or(connection.source.config.database.as_str(),
            |tab| tab.target_database(&connection.source.config.database));
        (connection_id, database.to_owned())
    }

    fn insert_sql_tab(workspace: &mut WorkspaceDefinition, group_id: &str, tab: SqlTab) {
        let id = tab.id.clone();
        workspace.sql_tabs.push(tab);
        workspace.active_sql_tab_id = Some(id.clone());
        let layout = workspace.sql_layout.get_or_insert_with(|| SqlLayout {
            groups: Vec::new(), active_group_id: group_id.to_owned(), split_ratio: None,
        });
        if !layout.groups.iter().any(|group| group.id == group_id) {
            layout.groups.push(SqlPaneGroup {
                id: group_id.to_owned(), tab_ids: Vec::new(), active_tab_id: String::new(), results: None,
            });
        }
        layout.active_group_id = group_id.to_owned();
        let group = layout.groups.iter_mut().find(|group| group.id == group_id).unwrap();
        group.tab_ids.push(id.clone());
        group.active_tab_id = id;
    }

    pub fn add_sql_tab_to_group(
        &mut self,
        group_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.add_sql_tab_to_group_for_database(group_id, None, window, cx);
    }

    fn add_sql_tab_to_group_for_database(
        &mut self,
        group_id: &str,
        database: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(ws) = self.active_workspace() else {
            return;
        };
        let next_num = ws.sql_tabs.len() + 1;
        let new_id = format!("sql-{}", Uuid::new_v4());
        let (connection_id, inherited_database) = Self::new_sql_tab_target(&self.workspaces, ws, group_id);
        let db = database.unwrap_or(&inherited_database).to_owned();
        let ws_id = ws.id.clone();
        let mut title = format!("Query{next_num}.sql");
        let mut file_path = None;
        if let Some(folder) = &self.sql_folder_path {
            match create_numbered_query_file(&folder.join(&self.sql_folder_relative), next_num) {
                Ok((name, path)) => {
                    title = name;
                    file_path = path.to_str().map(str::to_owned);
                }
                Err(error) => self.set_notification(format!("Could not create SQL file: {error}"), cx),
            }
        }
        let created_file = file_path.is_some();
        let Some(ws) = self.active_workspace_mut() else { return };
        let tab = SqlTab {
            id: new_id.clone(),
            name: title,
            sql: String::new(),
            locked: false,
            pinned: false,
            file_path,
            results: Default::default(),
            connection_id,
            query_database: Some(db.clone()),
            workspace_id: Some(ws_id),
            database: Some(db),
        };
        Self::insert_sql_tab(ws, group_id, tab);
        self.ensure_sql_editors_for_all_tabs(window, cx);
        self.focus_active_sql_editor(window, cx);
        self.persist_workspaces();
        if created_file {
            let folder = self.sql_folder_relative.clone();
            if !folder.as_os_str().is_empty() {
                self.expanded_sql_folders.insert(folder.clone());
            }
            self.refresh_sql_folder_branch(&folder);
        }
        cx.notify();
    }

    pub fn create_new_sql_tab_for_workspace(
        &mut self,
        workspace_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.active_workspace_id = Some(workspace_id.to_string());
        let group_id = self
            .active_workspace()
            .and_then(|w| w.sql_layout.as_ref())
            .map(|l| l.active_group_id.clone())
            .unwrap_or_else(|| "pane-default".into());
        self.add_sql_tab_to_group_for_database(&group_id, None, window, cx);
    }

    pub fn open_sql_tab_with_content(
        &mut self,
        workspace_id: &str,
        title: String,
        sql: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.active_workspace_id = Some(workspace_id.to_string());
        let Some(ws) = self.workspaces.iter().find(|w| w.id == workspace_id) else {
            return;
        };
        let group_id = ws.sql_layout.as_ref().and_then(|layout| layout.active_pane())
            .map_or("pane-default", |group| group.id.as_str()).to_owned();
        let (connection_id, db) = Self::new_sql_tab_target(&self.workspaces, ws, &group_id);
        let ws = self.workspaces.iter_mut().find(|ws| ws.id == workspace_id).unwrap();
        let new_id = format!("sql-{}", Uuid::new_v4());
        let tab = SqlTab {
            id: new_id.clone(),
            name: title,
            sql,
            locked: false,
            pinned: false,
            file_path: None,
            results: Default::default(),
            connection_id,
            query_database: Some(db.clone()),
            workspace_id: Some(workspace_id.to_string()),
            database: Some(db),
        };
        Self::insert_sql_tab(ws, &group_id, tab);
        self.ensure_sql_editors_for_all_tabs(window, cx);
        self.persist_workspaces();
        cx.notify();
    }

    fn open_rename_sql_tab(&mut self, tab_id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ws) = self.active_workspace() else {
            return;
        };
        let Some(tab) = ws.sql_tabs.iter().find(|tab| tab.id == tab_id) else {
            return;
        };
        let name = tab.name.clone();
        let workspace_id = ws.id.clone();
        let input = cx.new(|cx| InputState::new(window, cx).default_value(name));
        self.rename_sql_tab = Some((workspace_id, tab_id.to_owned(), input.clone()));
        window.defer(cx, move |window, cx| {
            input.update(cx, |input, cx| input.focus(window, cx));
        });
        cx.notify();
    }

    fn finish_sql_pane_resize(&mut self) {
        if let Some(resize) = self.resizing_sql_panes.take()
            && self.workspaces.iter().any(|ws| {
                ws.id == resize.workspace_id
                    && ws.sql_layout.as_ref().and_then(|layout| layout.split_ratio)
                        .is_some_and(|ratio| ratio != resize.start_ratio)
            })
        {
            self.persist_workspaces();
        }
    }

    fn save_sql_tab_name(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((workspace_id, tab_id, input)) = &self.rename_sql_tab else { return };
        let (workspace_id, tab_id, name) = (
            workspace_id.clone(), tab_id.clone(), input.read(cx).value().to_string(),
        );
        let (name, _) = match validated_tab_file_name(&name) {
            Ok(name) => name,
            Err(error) => { self.set_notification(error, cx); return; }
        };
        if let Err(error) = self.rename_sql_tab_file(&workspace_id, &tab_id, name, cx) {
            self.set_notification(error, cx);
            return;
        }
        self.dismiss_sql_tab_rename(window, cx);
    }

    fn rename_sql_tab_file(
        &mut self,
        workspace_id: &str,
        tab_id: &str,
        name: &str,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let (_, file_name) = validated_tab_file_name(name)?;
        let (workspace_index, tab_index) = self.workspaces.iter().enumerate()
            .find(|(_, workspace)| workspace.id == workspace_id)
            .and_then(|(workspace_index, workspace)| workspace.sql_tabs.iter()
                .position(|tab| tab.id == tab_id).map(|tab_index| (workspace_index, tab_index)))
            .ok_or("SQL tab is no longer available.")?;
        let tab = &self.workspaces[workspace_index].sql_tabs[tab_index];
        let source = tab.file_path.as_deref().map(PathBuf::from);
        let destination = if let Some(source) = source.as_ref() {
            let destination = source.with_file_name(&file_name);
            if source != &destination {
                self.persist_workspaces();
                crate::storage::flush_workspaces()?;
                move_query_file(source, &destination)?;
            }
            Some(destination)
        } else {
            None
        };
        let tab = &mut self.workspaces[workspace_index].sql_tabs[tab_index];
        tab.name = file_name;
        tab.file_path = destination.and_then(|path| path.to_str().map(str::to_owned));
        self.persist_workspaces();
        self.reload_sql_folder_entries(cx);
        Ok(())
    }

    fn open_sql_folder_name_dialog(
        &mut self,
        action: SqlFolderNameAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let name = match &action {
            SqlFolderNameAction::CreateFolder { .. } => String::new(),
            SqlFolderNameAction::Rename { relative, .. } => relative.file_name()
                .map(|name| name.to_string_lossy().into_owned()).unwrap_or_default(),
        };
        let input = cx.new(|cx| InputState::new(window, cx).default_value(name));
        self.sql_folder_name_dialog = Some((action, input.clone()));
        window.defer(cx, move |window, cx| {
            input.update(cx, |input, cx| input.focus(window, cx));
        });
        cx.notify();
    }

    fn save_sql_folder_entry_name(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((action, input)) = &self.sql_folder_name_dialog else { return };
        let name = input.read(cx).value().to_string();
        let result = match action {
            SqlFolderNameAction::CreateFolder { parent } => {
                let parent = parent.clone();
                self.create_sql_subfolder(&parent, &name)
            }
            SqlFolderNameAction::Rename { relative, directory } => {
                let (relative, directory) = (relative.clone(), *directory);
                self.rename_sql_folder_entry(&relative, directory, &name)
            }
        };
        match result {
            Ok(()) => {
                self.reload_sql_folder_entries(cx);
                self.dismiss_sql_tab_rename(window, cx);
            }
            Err(error) => self.set_notification(error, cx),
        }
    }

    fn create_sql_subfolder(&self, parent: &std::path::Path, name: &str) -> Result<(), String> {
        let name = validated_folder_name(name)?;
        let parent = if parent.as_os_str().is_empty() {
            sql_folder()?.ok_or("Choose a SQL folder first.")?
        } else {
            managed_entry_path(parent)?
        };
        std::fs::create_dir(parent.join(name)).map_err(|error| error.to_string())
    }

    fn rename_sql_folder_entry(
        &mut self,
        relative: &std::path::Path,
        directory: bool,
        name: &str,
    ) -> Result<(), String> {
        let source = managed_entry_path(relative)?;
        if source.is_dir() != directory {
            return Err("The SQL Folder entry changed.".into());
        }
        let name = if directory {
            validated_folder_name(name)?.to_owned()
        } else {
            validated_tab_file_name(name)?.1
        };
        let destination = source.with_file_name(name);
        self.persist_workspaces();
        crate::storage::flush_workspaces()?;
        if directory {
            rename_query_folder(&source, &destination)?;
        } else {
            move_query_file(&source, &destination)?;
        }
        self.rebind_sql_folder_tabs(&source, Some(&destination), !directory);
        Ok(())
    }

    fn move_sql_folder_file(
        &mut self,
        relative: &std::path::Path,
        folder: &std::path::Path,
        cx: &mut Context<Self>,
    ) {
        if self.sql_file_move_pending {
            return;
        }
        let resolve = (|| {
            let source = managed_entry_path(relative)?;
            let target_folder = if folder.as_os_str().is_empty() {
                sql_folder()?.ok_or("Choose a SQL folder first.")?
            } else {
                managed_entry_path(folder)?
            };
            let destination = target_folder.join(source.file_name().ok_or("Invalid SQL file name.")?);
            Ok::<_, String>((source, destination))
        })();
        let (source, destination) = match resolve {
            Ok(paths) => paths,
            Err(error) => { self.set_notification(error, cx); return; }
        };
        if source == destination {
            return;
        }
        let bound = self.workspaces.iter().flat_map(|ws| &ws.sql_tabs)
            .any(|tab| tab.file_path.as_deref().is_some_and(|path| std::path::Path::new(path) == source));
        if bound {
            self.persist_workspaces();
        }
        self.sql_file_move_pending = true;
        let origin = relative.parent().unwrap_or(std::path::Path::new("")).to_owned();
        let folder = folder.to_owned();
        let root = self.sql_folder_path.clone();
        cx.spawn(async move |app, cx| {
            let result = spawn_tokio(async move {
                if bound {
                    crate::storage::flush_workspaces()?;
                }
                move_query_file(&source, &destination)?;
                Ok::<_, String>((source, destination))
            }).await.unwrap_or_else(|error| Err(error.to_string()));
            let _ = app.update(cx, |app, cx| {
                app.sql_file_move_pending = false;
                match result {
                    Ok((source, destination)) => {
                        app.rebind_sql_folder_tabs(&source, Some(&destination), false);
                        if app.sql_folder_path == root {
                            if !folder.as_os_str().is_empty() {
                                app.expanded_sql_folders.insert(folder.clone());
                            }
                            app.refresh_sql_folder_branch(&origin);
                            app.refresh_sql_folder_branch(&folder);
                        }
                        cx.notify();
                    }
                    Err(error) => app.set_notification(error, cx),
                }
            });
        }).detach();
        cx.notify();
    }

    fn delete_sql_folder_entry(
        &mut self,
        relative: &std::path::Path,
        directory: bool,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let path = managed_entry_path(relative)?;
        if path.is_dir() != directory {
            return Err("The SQL Folder entry changed.".into());
        }
        self.persist_workspaces();
        crate::storage::flush_workspaces()?;
        if directory {
            std::fs::remove_dir_all(&path).map_err(|error| error.to_string())?;
        } else {
            std::fs::remove_file(&path).map_err(|error| error.to_string())?;
        }
        let removed: HashSet<_> = self.workspaces.iter_mut()
            .flat_map(|workspace| Self::remove_deleted_file_tabs(workspace, &path))
            .collect();
        for id in &removed {
            self.sql_diagnostic_tasks.remove(id);
            self.sql_editors.remove(id);
            self.sql_editor_subscriptions.remove(id);
        }
        // Closed-tab history must not reopen deleted files or recreate them on save.
        self.closed_sql_tabs.retain(|closed| !closed.tab.file_path.as_deref()
            .is_some_and(|file| std::path::Path::new(file).starts_with(&path)));
        self.prune_sql_results();
        self.persist_workspaces();
        self.reload_sql_folder_entries(cx);
        Ok(())
    }

    fn remove_deleted_file_tabs(
        workspace: &mut WorkspaceDefinition,
        path: &std::path::Path,
    ) -> Vec<String> {
        let mut removed = Vec::new();
        workspace.sql_tabs.retain(|tab| {
            let deleted = tab.file_path.as_deref()
                .is_some_and(|file| std::path::Path::new(file).starts_with(path));
            if deleted {
                removed.push(tab.id.clone());
            }
            !deleted
        });
        if removed.is_empty() {
            return removed;
        }
        let remaining: HashSet<_> = workspace.sql_tabs.iter().map(|tab| tab.id.as_str()).collect();
        if let Some(layout) = &mut workspace.sql_layout {
            for group in &mut layout.groups {
                group.tab_ids.retain(|id| remaining.contains(id.as_str()));
                if !group.tab_ids.contains(&group.active_tab_id) {
                    group.active_tab_id = group.tab_ids.first().cloned().unwrap_or_default();
                }
            }
            layout.remove_empty_panes();
        }
        if workspace.active_sql_tab_id.as_deref().is_none_or(|id| !remaining.contains(id)) {
            workspace.active_sql_tab_id = workspace.sql_layout.as_ref()
                .and_then(|layout| layout.active_pane())
                .map(|group| group.active_tab_id.clone())
                .or_else(|| workspace.sql_tabs.first().map(|tab| tab.id.clone()));
        }
        removed
    }

    fn rebind_sql_folder_tabs(
        &mut self,
        source: &std::path::Path,
        destination: Option<&std::path::Path>,
        rename_tab: bool,
    ) {
        let mut changed = false;
        for tab in self.workspaces.iter_mut().flat_map(|ws| &mut ws.sql_tabs) {
            let Some(relative) = tab.file_path.as_deref()
                .and_then(|path| std::path::Path::new(path).strip_prefix(source).ok())
            else { continue };
            changed = true;
            tab.file_path = destination.and_then(|path| {
                let path = if relative.as_os_str().is_empty() { path.to_owned() } else { path.join(relative) };
                path.to_str().map(str::to_owned)
            });
            if rename_tab && let Some(name) = destination.and_then(|path| path.file_name()).and_then(|name| name.to_str()) {
                tab.name = name.to_owned();
            }
        }
        if changed { self.persist_workspaces(); }
    }

    fn dismiss_sql_tab_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.rename_sql_tab = None;
        self.sql_folder_name_dialog = None;
        if let Some(id) = self
            .active_workspace()
            .and_then(|ws| ws.active_sql_tab_id.as_ref())
            && let Some(editor) = self.sql_editors.get(id)
        {
            editor.update(cx, |editor, cx| editor.focus(window, cx));
        }
        cx.notify();
    }

    fn duplicate_sql_tab(
        &mut self,
        group_id: &str,
        tab_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let editor_sql = self
            .sql_editors
            .get(tab_id)
            .map(|editor| editor.read(cx).value().to_string());
        let Some(ws) = self.active_workspace_mut() else {
            return;
        };
        let Some(index) = ws.sql_tabs.iter().position(|tab| tab.id == tab_id) else {
            return;
        };
        let source = &ws.sql_tabs[index];
        let source_stem = source.name.rsplit_once('.')
            .filter(|(_, ext)| ext.eq_ignore_ascii_case("sql"))
            .map_or(source.name.as_str(), |(stem, _)| stem);
        let stem: String = source_stem.chars().filter(char::is_ascii_alphanumeric).take(180).collect();
        let stem = if stem.is_empty() { "Query" } else { &stem };
        let mut title = format!("{stem}Copy.sql");
        let mut number = 2;
        while ws.sql_tabs.iter().any(|tab| tab.name.eq_ignore_ascii_case(&title)) {
            title = format!("{stem}Copy{number}.sql");
            number += 1;
        }
        let id = format!("sql-{}", Uuid::new_v4());
        let copy = SqlTab {
            id: id.clone(),
            name: title,
            sql: editor_sql.unwrap_or_else(|| source.sql.clone()),
            workspace_id: Some(ws.id.clone()),
            database: source
                .database
                .clone()
                .or_else(|| Some(ws.source.config.database.clone())),
            pinned: false,
            locked: false,
            file_path: None,
            results: Default::default(),
            connection_id: source.connection_id.clone(),
            query_database: source.query_database.clone(),
        };
        if let Some(layout) = ws
            .sql_layout
            .as_mut()
            .filter(|layout| !layout.groups.is_empty())
        {
            let Some(group) = layout.groups.iter_mut().find(|group| group.id == group_id) else {
                return;
            };
            let Some(position) = group.tab_ids.iter().position(|id| id == tab_id) else {
                return;
            };
            group.tab_ids.insert(position + 1, id.clone());
            group.active_tab_id = id.clone();
            layout.active_group_id = group_id.to_owned();
        }
        ws.sql_tabs.insert(index + 1, copy);
        ws.active_sql_tab_id = Some(id.clone());
        self.ensure_sql_editors_for_all_tabs(window, cx);
        self.persist_workspaces();
        if let Some(editor) = self.sql_editors.get(&id).cloned() {
            window.defer(cx, move |window, cx| {
                editor.update(cx, |editor, cx| editor.focus(window, cx));
            });
        }
        cx.notify();
    }

    fn move_sql_tab(
        &mut self,
        group_id: &str,
        tab_id: &str,
        target_id: &str,
        cx: &mut Context<Self>,
    ) {
        if tab_id == target_id {
            return;
        }
        let Some(ws) = self.active_workspace_mut() else {
            return;
        };
        if let Some(layout) = ws
            .sql_layout
            .as_mut()
            .filter(|layout| !layout.groups.is_empty())
        {
            let Some(group) = layout.groups.iter_mut().find(|group| group.id == group_id) else {
                return;
            };
            let Some(from) = group.tab_ids.iter().position(|id| id == tab_id) else {
                return;
            };
            let Some(to) = group.tab_ids.iter().position(|id| id == target_id) else {
                return;
            };
            let tab = group.tab_ids.remove(from);
            group.tab_ids.insert(to, tab);
        } else {
            let Some(from) = ws.sql_tabs.iter().position(|tab| tab.id == tab_id) else {
                return;
            };
            let Some(to) = ws.sql_tabs.iter().position(|tab| tab.id == target_id) else {
                return;
            };
            let tab = ws.sql_tabs.remove(from);
            ws.sql_tabs.insert(to, tab);
        }
        self.persist_workspaces();
        cx.notify();
    }

    fn split_sql_tab(
        &mut self,
        source_id: &str,
        tab_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.sql_running_groups.contains(source_id) {
            return;
        }
        let Some(ws) = self.active_workspace_mut() else {
            return;
        };
        if ws.sql_layout.as_ref().is_none_or(|layout| layout.groups.is_empty()) {
            let tab_ids: Vec<_> = ws.sql_tabs.iter().map(|tab| tab.id.clone()).collect();
            if !tab_ids.iter().any(|id| id == tab_id) {
                return;
            }
            ws.sql_layout = Some(SqlLayout {
                groups: vec![SqlPaneGroup {
                    id: source_id.to_owned(),
                    active_tab_id: ws.active_sql_tab_id.clone().unwrap_or_else(|| tab_id.to_owned()),
                    tab_ids,
                    results: Default::default(),
                }],
                active_group_id: source_id.to_owned(),
                split_ratio: None,
            });
        }
        let Some(layout) = self.active_workspace_mut().and_then(|ws| ws.sql_layout.as_mut()) else {
            return;
        };
        if !layout.groups.iter().any(|group| {
            group.id == source_id && group.tab_ids.iter().any(|id| id == tab_id)
        }) {
            return;
        }
        let destination_id = if let Some(group) = layout.groups.iter().find(|group| group.id != source_id) {
            group.id.clone()
        } else {
            let id = format!("pane-{}", Uuid::new_v4());
            layout.groups.push(SqlPaneGroup {
                id: id.clone(),
                tab_ids: Vec::new(),
                active_tab_id: String::new(),
                results: Default::default(),
            });
            id
        };
        if self.sql_running_groups.contains(&destination_id) {
            return;
        }
        let Some(ws) = self.active_workspace_mut() else { return };
        let Some(layout) = ws.sql_layout.as_mut() else { return };
        if !layout.split_tab_to_pane(source_id, tab_id, &destination_id) {
            return;
        }
        ws.active_sql_tab_id = Some(tab_id.to_owned());
        self.persist_workspaces();
        if let Some(editor) = self.sql_editors.get(tab_id) {
            editor.update(cx, |editor, cx| editor.focus(window, cx));
        }
        cx.notify();
    }

    fn move_sql_tab_to_pane(
        &mut self,
        source_id: &str,
        tab_id: &str,
        destination_id: &str,
        before_tab: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.sql_running_groups.contains(source_id)
            || self.sql_running_groups.contains(destination_id)
        {
            return;
        }
        let Some(ws) = self.active_workspace_mut() else {
            return;
        };
        let Some(layout) = ws.sql_layout.as_mut() else {
            return;
        };
        if !layout.move_tab_between_panes(source_id, tab_id, destination_id, before_tab) {
            return;
        }
        ws.active_sql_tab_id = Some(tab_id.to_owned());
        self.persist_workspaces();
        if let Some(editor) = self.sql_editors.get(tab_id) {
            editor.update(cx, |editor, cx| editor.focus(window, cx));
        }
        cx.notify();
    }

    fn close_active_sql_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ws) = self.active_workspace() else {
            return;
        };
        let active_group = ws.sql_layout.as_ref().and_then(|layout| {
            layout
                .groups
                .iter()
                .find(|group| group.id == layout.active_group_id)
                .or_else(|| layout.groups.first())
        });
        let Some(tab_id) = active_group
            .map(|group| &group.active_tab_id)
            .or(ws.active_sql_tab_id.as_ref())
            .or_else(|| ws.sql_tabs.first().map(|tab| &tab.id))
        else {
            return;
        };
        let group_id = active_group
            .map_or("pane-default", |group| group.id.as_str())
            .to_owned();
        let tab_id = tab_id.clone();
        self.close_sql_tab(&group_id, &tab_id, window, cx);
    }

    fn close_sql_tab(&mut self, group_id: &str, tab_id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.close_sql_tabs(group_id, &[tab_id], window, cx);
    }

    fn close_sql_tabs(
        &mut self,
        group_id: &str,
        tab_ids: &[&str],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let active_id = self.active_results_tab().map(|(_, tab)| tab.id.clone());
        if self.pending_sql_save.is_some()
            && self.active_workspace().is_some_and(|ws| {
                ws.sql_tabs.iter().any(|tab| tab.file_path.is_some() && tab_ids.contains(&tab.id.as_str()))
            })
        {
            self.persist_workspaces();
        }
        let running = self.sql_running_groups.contains(group_id);
        let Some(ws) = self.active_workspace_mut() else {
            return;
        };
        let workspace_id = ws.id.clone();
        let closed: Vec<_> = tab_ids.iter()
            .filter_map(|tab_id| Self::remove_sql_tab(ws, group_id, tab_id, running))
            .collect();
        if closed.is_empty() {
            return;
        }
        let mut active_was_closed = false;
        for (mut tab, position) in closed {
            active_was_closed |= active_id.as_ref() == Some(&tab.id);
            self.sql_diagnostic_tasks.remove(&tab.id);
            self.sql_editors.remove(&tab.id);
            self.sql_editor_subscriptions.remove(&tab.id);
            let connection_id = tab.connection_id.as_deref().unwrap_or(&workspace_id);
            if let Some(connection) = self.workspaces.iter().find(|ws| ws.id == connection_id) {
                tab.query_database = Some(tab.target_database(&connection.source.config.database).to_owned());
            }
            if self.closed_sql_tabs.len() == CLOSED_SQL_TAB_LIMIT {
                self.closed_sql_tabs.pop_front();
            }
            self.closed_sql_tabs.push_back(ClosedSqlTab {
                workspace_id: workspace_id.clone(),
                group_id: group_id.to_owned(),
                position,
                tab,
            });
        }
        self.prune_sql_results();
        self.persist_workspaces();
        if active_was_closed {
            self.focus_active_sql_editor(window, cx);
        }
        cx.notify();
    }

    fn reopen_closed_sql_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(mut closed) = self.closed_sql_tabs.pop_back() else { return };
        if let Some(file) = closed.tab.file_path.as_deref() {
            if self.activate_open_sql_file(file, window, cx) {
                return;
            }
            if !std::path::Path::new(file).is_file() {
                closed.tab.file_path = None;
            }
        }
        let Some(workspace) = self.workspaces.iter_mut().find(|ws| ws.id == closed.workspace_id) else {
            return;
        };
        self.active_workspace_id = Some(workspace.id.clone());
        // A closed tab's in-flight query may still complete using its old ID.
        closed.tab.id = format!("sql-{}", Uuid::new_v4());
        closed.restore(workspace);
        self.ensure_sql_editors_for_all_tabs(window, cx);
        self.focus_active_sql_editor(window, cx);
        self.persist_workspaces();
        cx.notify();
    }

    fn remove_sql_tab(
        ws: &mut WorkspaceDefinition,
        group_id: &str,
        tab_id: &str,
        running: bool,
    ) -> Option<(SqlTab, usize)> {
        if ws.sql_tabs.len() <= 1 {
            return None;
        }
        let Some(index) = ws.sql_tabs.iter().position(|tab| tab.id == tab_id) else {
            return None;
        };
        if ws.sql_tabs[index].locked || ws.sql_tabs[index].pinned {
            return None;
        }
        let mut tab_position = index;
        let mut next_tab = None;
        if let Some(layout) = ws
            .sql_layout
            .as_mut()
            .filter(|layout| !layout.groups.is_empty())
        {
            let Some(group) = layout.groups.iter_mut().find(|group| group.id == group_id) else {
                return None;
            };
            let Some(position) = group.tab_ids.iter().position(|id| id == tab_id) else {
                return None;
            };
            if group.tab_ids.len() == 1 && running {
                return None;
            }
            tab_position = position;
            group.tab_ids.remove(position);
            if group.active_tab_id == tab_id {
                group.active_tab_id = group.tab_ids.get(position)
                    .or_else(|| group.tab_ids.last()).cloned().unwrap_or_default();
            }
            layout.remove_empty_panes();
            next_tab = layout.groups.iter()
                .find(|group| group.id == layout.active_group_id)
                .map(|group| group.active_tab_id.clone());
        }
        let tab = ws.sql_tabs.remove(index);
        if ws.active_sql_tab_id.as_deref() == Some(tab_id) {
            ws.active_sql_tab_id =
                next_tab.or_else(|| Some(ws.sql_tabs[index.min(ws.sql_tabs.len() - 1)].id.clone()));
        }
        Some((tab, tab_position))
    }

    pub fn toggle_sql_tab_pin(&mut self, tab_id: &str, cx: &mut Context<Self>) {
        if let Some(ws) = self.active_workspace_mut() {
            if let Some(tab) = ws.sql_tabs.iter_mut().find(|t| t.id == tab_id) {
                tab.pinned = !tab.pinned;
            }
            self.persist_workspaces();
            cx.notify();
        }
    }

    pub fn toggle_sql_tab_lock(&mut self, tab_id: &str, cx: &mut Context<Self>) {
        if let Some(ws) = self.active_workspace_mut() {
            if let Some(tab) = ws.sql_tabs.iter_mut().find(|t| t.id == tab_id) {
                tab.locked = !tab.locked;
            }
            self.persist_workspaces();
            cx.notify();
        }
    }

    pub fn toggle_split_sql_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ws) = self.active_workspace_mut() else {
            return;
        };
        let current_groups = ws.sql_layout.as_ref().map(|l| l.groups.len()).unwrap_or(1);

        if current_groups > 1 {
            // Merge back to 1 pane
            let all_ids: Vec<String> = ws.sql_tabs.iter().map(|t| t.id.clone()).collect();
            let active = ws
                .active_sql_tab_id
                .clone()
                .or_else(|| all_ids.first().cloned())
                .unwrap_or_default();
            let gid = format!("pane-{}", Uuid::new_v4());
            ws.sql_layout = Some(SqlLayout {
                groups: vec![SqlPaneGroup {
                    id: gid.clone(),
                    tab_ids: all_ids,
                    active_tab_id: active,
                    results: None,
                }],
                active_group_id: gid,
                split_ratio: None,
            });
            self.prune_sql_results();
            self.persist_workspaces();
            cx.notify();
        } else {
            let Some(tab_id) = ws.active_sql_tab_id.clone() else { return };
            let group_id = ws.sql_layout.as_ref().and_then(SqlLayout::active_pane)
                .map(|group| group.id.clone()).unwrap_or_else(|| "pane-default".into());
            self.split_sql_tab(&group_id, &tab_id, window, cx);
        }
    }

    pub fn run_active_sql_query(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((ws, tab)) = self.active_results_tab() else {
            self.open_active_connection_settings(window, cx);
            return;
        };
        let ws_id = ws.id.clone();
        let tab_id = tab.id.clone();
        let group_id = ws.sql_layout.as_ref().and_then(SqlLayout::active_pane)
            .map_or_else(|| "pane-default".into(), |pane| pane.id.clone());
        if self.sql_running_groups.contains(&group_id) {
            return;
        }
        let Some(target) = self.sql_tab_connection(ws, tab) else {
            self.set_notification("The tab's connection was removed. Choose a connection for this tab.".into(), cx);
            return;
        };
        let target_id = target.id.clone();
        let database = tab.target_database(&target.source.config.database).to_owned();
        let Some(base_session) = target.source.session_id.clone() else {
            self.open_reconnect_dialog(&target_id, window, cx);
            return;
        };
        let engine = target.source.kind;
        let cached_session = if database == target.source.config.database {
            Some(base_session.clone())
        } else {
            target.source.database_sessions.get(&database).cloned()
        };

        let sql = self
            .sql_editors
            .get(&tab_id)
            .map(|editor| {
                editor.update(cx, |input, cx| {
                    let selection = input.selected_text_range(false, window, cx);
                    match selection {
                        Some(selection) if !selection.range.is_empty() => input
                            .text_for_range(selection.range, &mut None, window, cx)
                            .unwrap_or_default(),
                        _ => input.value().to_string(),
                    }
                })
            })
            .or_else(|| {
                ws.sql_tabs
                    .iter()
                    .find(|t| t.id == tab_id)
                    .map(|t| t.sql.clone())
            })
            .unwrap_or_default();

        if sql.trim().is_empty() {
            self.set_notification("Write a SQL query before running.".into(), cx);
            return;
        }

        let statements = split_sql_statements(engine, &sql);
        if statements.is_empty() {
            return;
        }

        if let Some(results) = self.tab_results_mut(&ws_id, &tab_id)
            && !results.open
        {
            results.open = true;
            self.persist_workspaces();
        }
        self.sql_running_groups.insert(group_id.clone());
        self.sql_running_started.insert(group_id.clone(), Instant::now());
        cx.notify();

        let timer_group_id = group_id.clone();
        cx.spawn(async move |this, cx| {
            loop {
                gpui::Timer::after(std::time::Duration::from_millis(250)).await;
                let still_running = this
                    .update(cx, |app, cx| {
                        if app.sql_running_groups.contains(&timer_group_id) {
                            cx.notify();
                            true
                        } else {
                            false
                        }
                    })
                    .unwrap_or(false);
                if !still_running {
                    break;
                }
            }
        })
        .detach();

        let pg_state = self.pg_state.clone();
        let ms_state = self.ms_state.clone();
        let started = Instant::now();
        let may_alter_schema = sql_may_change_schema(&sql);

        let result_key = tab_id;
        cx.spawn_in(window, async move |this, cx| {
            let opened = cached_session.is_none();
            let session = if let Some(session) = cached_session {
                Ok((session, None))
            } else {
                let (pg, ms, base, database) = (
                    pg_state.clone(), ms_state.clone(), base_session.clone(), database.clone(),
                );
                spawn_tokio(async move {
                    let info = match engine {
                        DbEngine::Postgres => pg_open_database(&pg, base, database).await.map_err(|e| e.message),
                        DbEngine::Mssql => ms_open_database(&ms, base, database).await.map_err(|e| e.message),
                    }?;
                    info["sessionId"].as_str().filter(|id| !id.is_empty())
                        .map(|id| (id.to_owned(), Some(DatabaseSchema::from_catalog_json(&info["catalog"]))))
                        .ok_or_else(|| "Database session unavailable.".to_owned())
                }).await.unwrap_or_else(|err| Err(err.to_string()))
            };
            let session_id = this.update_in(cx, |app, _, cx| {
                let (session, schema) = match session {
                    Ok(session) => session,
                    Err(error) => {
                        app.sql_running_groups.remove(&group_id);
                        app.sql_running_started.remove(&group_id);
                        app.set_notification(format!("Could not open {database}: {error}"), cx);
                        return None;
                    }
                };
                let active_connection = app.workspaces.iter_mut().find(|ws| ws.id == target_id)
                    .filter(|ws| ws.source.session_id.as_ref() == Some(&base_session));
                let Some(connection) = active_connection else {
                    if opened {
                        app.disconnect_sql_session(engine, session);
                    }
                    app.sql_running_groups.remove(&group_id);
                    app.sql_running_started.remove(&group_id);
                    app.set_notification("The connection changed. Run the query again.".into(), cx);
                    return None;
                };
                let session_id = if opened {
                    if let Some(schema) = schema {
                        connection.database_schemas.insert(database.clone(), schema);
                    }
                    let entry = connection.source.database_sessions.entry(database.clone());
                    let chosen = entry.or_insert_with(|| session.clone()).clone();
                    if chosen != session {
                        app.disconnect_sql_session(engine, session);
                    }
                    chosen
                } else {
                    session
                };
                if app.running_sql_targets.values().any(|(kind, sid)| *kind == engine && sid == &session_id) {
                    app.sql_running_groups.remove(&group_id);
                    app.sql_running_started.remove(&group_id);
                    app.set_notification("A query is already running on this database session.".into(), cx);
                    return None;
                }
                app.running_sql_targets.insert(group_id.clone(), (engine, session_id.clone()));
                cx.notify();
                Some(session_id)
            }).ok().flatten();
            let Some(session_id) = session_id else { return; };
            let outcome: Result<SqlExecutionResult, String> = spawn_tokio(async move {
                let mut result_sets = Vec::new();
                let mut messages = Vec::new();

                match engine {
                    DbEngine::Postgres => {
                        for (idx, stmt) in statements.iter().enumerate() {
                            match pg_query(&pg_state, session_id.clone(), stmt.clone(), None)
                                .await
                            {
                                Ok(res) => {
                                    let rows: Vec<Map<String, Value>> = res
                                        .rows
                                        .into_iter()
                                        .filter_map(|v| match v {
                                            Value::Object(m) => Some(m),
                                            _ => None,
                                        })
                                        .collect();
                                    if !res.columns.is_empty() || !rows.is_empty() {
                                        messages.push(format!(
                                            "Statement {}: returned {} row(s).",
                                            idx + 1,
                                            rows.len()
                                        ));
                                        result_sets.push(SqlResultSet {
                                            columns: res.columns,
                                            column_types: res.column_types,
                                            rows,
                                            affected_rows: res.affected_rows,
                                            truncated: res.truncated,
                                            sql: Some(stmt.clone()),
                                            table_id: None,
                                            table_name: None,
                                        });
                                    } else {
                                        messages.push(format!(
                                            "Statement {}: {} row(s) affected.",
                                            idx + 1,
                                            res.affected_rows
                                        ));
                                    }
                                }
                                Err(err) => {
                                    return Ok(SqlExecutionResult {
                                        columns: Vec::new(),
                                        column_types: Vec::new(),
                                        rows: Vec::new(),
                                        message: err.message,
                                        messages,
                                        result_sets,
                                        is_error: true,
                                        duration_ms: started.elapsed().as_millis(),
                                    });
                                }
                            }
                        }
                    }
                    DbEngine::Mssql => {
                        for (idx, batch) in statements.iter().enumerate() {
                            match ms_query_sets(&ms_state, session_id.clone(), batch.clone()).await
                            {
                                Ok(sets) => {
                                    for parsed in sets {
                                        messages.extend(parsed.messages);
                                        let rows: Vec<Map<String, Value>> = parsed
                                            .rows
                                            .into_iter()
                                            .filter_map(|v| match v {
                                                Value::Object(m) => Some(m),
                                                _ => None,
                                            })
                                            .collect();
                                        if !parsed.columns.is_empty() || !rows.is_empty() {
                                            result_sets.push(SqlResultSet {
                                                columns: parsed.columns,
                                                column_types: parsed.column_types,
                                                rows,
                                                affected_rows: parsed.affected_rows,
                                                truncated: parsed.truncated,
                                                sql: Some(batch.clone()),
                                                table_id: None,
                                                table_name: None,
                                            });
                                        }
                                    }
                                    messages.push(format!("Batch {} completed.", idx + 1));
                                }
                                Err(err) => {
                                    for m in err.messages {
                                        messages.push(m);
                                    }
                                    return Ok(SqlExecutionResult {
                                        columns: Vec::new(),
                                        column_types: Vec::new(),
                                        rows: Vec::new(),
                                        message: err.message,
                                        messages,
                                        result_sets,
                                        is_error: true,
                                        duration_ms: started.elapsed().as_millis(),
                                    });
                                }
                            }
                        }
                    }
                }

                let summary_msg = if result_sets.is_empty() {
                    messages
                        .last()
                        .cloned()
                        .unwrap_or_else(|| "Command completed successfully.".into())
                } else {
                    format!(
                        "Completed in {} ms · {} result set(s).",
                        started.elapsed().as_millis(),
                        result_sets.len()
                    )
                };

                Ok(SqlExecutionResult {
                    columns: Vec::new(),
                    column_types: Vec::new(),
                    rows: Vec::new(),
                    message: summary_msg,
                    messages,
                    result_sets,
                    is_error: false,
                    duration_ms: started.elapsed().as_millis(),
                })
            })
            .await
            .unwrap_or_else(|e| Err(e.to_string()));

            let _ = this.update_in(cx, |this, window, cx| {
                this.sql_running_groups.remove(&group_id);
                this.sql_running_started.remove(&group_id);
                this.running_sql_targets.remove(&group_id);
                if let Ok(exec_res) = outcome
                    && this.workspaces.iter().any(|workspace| workspace.sql_tabs.iter().any(|tab| tab.id == result_key))
                {
                    let next_tab = if exec_res.is_error || exec_res.result_sets.is_empty() {
                        "messages".to_string()
                    } else {
                        "results".to_string()
                    };
                    this.active_result_tab.insert(result_key.clone(), next_tab);
                    let result = Arc::new(exec_res);
                    let stack_scroll = gpui::ScrollHandle::new();
                    let app = cx.weak_entity();
                    let tables = (0..result.result_sets.len())
                        .map(|index| {
                            let result = result.clone();
                            let stack_scroll = stack_scroll.clone();
                            let table = cx.new(|cx| {
                                gpui_component::table::TableState::new(
                                    result_table::ResultTable::new(result, index),
                                    window,
                                    cx,
                                )
                                .row_selectable(false)
                                .col_selectable(false)
                            });
                            cx.new(|cx| {
                                let mut grid = result_table::ResultGridView::new_with_stack_scroll(
                                    table,
                                    stack_scroll,
                                    Some(app.entity_id()),
                                    cx,
                                );
                                grid.track_workspace_focus(app.clone(), window, cx);
                                grid
                            })
                        })
                        .collect();
                    this.sql_result_tables.insert(result_key.clone(), tables);
                    this.sql_result_scrolls
                        .insert(result_key.clone(), stack_scroll);
                    this.stacked_result_heights.remove(&result_key);
                    this.sql_results.insert(result_key, result);
                    if may_alter_schema && this.workspaces.iter().any(|ws| {
                        ws.id == target_id && ws.source.config.database == database
                    }) {
                        this.refresh_workspace_catalog(&target_id, cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn disconnect_sql_session(&self, engine: DbEngine, session_id: String) {
        let pg = self.pg_state.clone();
        let ms = self.ms_state.clone();
        spawn_tokio(async move {
            match engine {
                DbEngine::Postgres => { let _ = pg_disconnect(&pg, session_id).await; }
                DbEngine::Mssql => { let _ = ms_disconnect(&ms, session_id).await; }
            }
        });
    }

    fn disconnect_workspace_sessions(&mut self, workspace_id: &str, cx: &mut Context<Self>) {
        let Some(ws) = self.workspaces.iter_mut().find(|ws| ws.id == workspace_id) else {
            return;
        };
        let engine = ws.source.kind;
        let sessions: HashSet<_> = ws.source.database_sessions.values()
            .chain(ws.source.session_id.iter())
            .cloned()
            .collect();
        if sessions.is_empty() {
            return;
        }
        if self.running_sql_targets.values().any(|(kind, id)| *kind == engine && sessions.contains(id)) {
            self.set_notification("Stop the running query before disconnecting this server.".into(), cx);
            return;
        }
        let name = ws.name.clone();
        ws.source.database_sessions.clear();
        ws.source.session_id = None;
        for session in sessions {
            self.disconnect_sql_session(engine, session);
        }
        self.persist_workspaces();
        self.set_notification(format!("Disconnected from {name}"), cx);
    }

    fn cancel_sql_query(&mut self, group_id: &str, cx: &mut Context<Self>) {
        let Some((engine, session_id)) = self.running_sql_targets.get(group_id).cloned() else {
            return;
        };
        let pg_state = self.pg_state.clone();
        let ms_state = self.ms_state.clone();

        spawn_tokio(async move {
            match engine {
                DbEngine::Postgres => {
                    let _ = pg_cancel(&pg_state, session_id).await;
                }
                DbEngine::Mssql => {
                    let _ = ms_cancel(&ms_state, session_id).await;
                }
            }
        });
        self.set_notification("Sent query cancellation request".into(), cx);
    }

    // =========================================================================
    // SQL Abbreviations / Snippets Dialog
    // =========================================================================

    pub fn open_snippet_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.shortcut_dialog.is_some() {
            self.close_shortcut_dialog(window, cx);
        }
        self.snippet_dialog.open = true;
        self.snippets_changed(window, cx);
    }

    fn close_snippet_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.snippet_dialog.open = false;
        self.focus_active_sql_editor(window, cx);
        cx.notify();
    }

    fn snippets_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = self.preferences.global_snippets.first().map(|snippet| snippet.id.clone()) {
            self.select_snippet_item(&id, window, cx);
        } else {
            self.add_new_snippet(window, cx);
        }
    }

    pub fn select_snippet_item(&mut self, snippet_id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(snippet) = self.preferences.global_snippets.iter().find(|snippet| snippet.id == snippet_id).cloned() else {
            return;
        };
        self.snippet_dialog.selected_id = Some(snippet.id);
        self.snippet_dialog.error = None;
        self.snippet_dialog.prefix_input.update(cx, |input, cx| input.set_value(snippet.prefix, window, cx));
        self.snippet_dialog.body_input.update(cx, |input, cx| input.set_value(snippet.body, window, cx));
        cx.notify();
    }

    pub fn add_new_snippet(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.snippet_dialog.selected_id = None;
        self.snippet_dialog.error = None;
        self.snippet_dialog.prefix_input.update(cx, |input, cx| {
            input.set_value("", window, cx);
            input.focus(window, cx);
        });
        self.snippet_dialog.body_input.update(cx, |input, cx| input.set_value("", window, cx));
        cx.notify();
    }

    pub fn save_selected_snippet(&mut self, cx: &mut Context<Self>) {
        let selected_id = self.snippet_dialog.selected_id.clone();
        let prefix = self.snippet_dialog.prefix_input.read(cx).value().trim().to_owned();
        let body = self.snippet_dialog.body_input.read(cx).value().to_string();
        let mut chars = prefix.chars();
        let error = if !chars.next().is_some_and(|ch| ch.is_ascii_alphabetic() || ch == '_')
            || !chars.all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
        {
            Some("Use letters, numbers or underscores and start with a letter or underscore.")
        } else if body.trim().is_empty() {
            Some("Enter the SQL to insert.")
        } else if self.preferences.global_snippets.iter().any(|snippet| {
            selected_id.as_ref() != Some(&snippet.id) && snippet.prefix.eq_ignore_ascii_case(&prefix)
        }) {
            Some("This abbreviation is already used in this list.")
        } else {
            None
        };
        self.snippet_dialog.error = error.map(str::to_owned);
        if error.is_some() {
            cx.notify();
            return;
        }

        let snippets = &mut self.preferences.global_snippets;
        if let Some(snippet) = snippets.iter_mut().find(|snippet| selected_id.as_ref() == Some(&snippet.id)) {
            snippet.prefix = prefix;
            snippet.body = body;
        } else {
            let id = format!("snip-{}", Uuid::new_v4());
            snippets.push(SqlSnippet {
                id: id.clone(),
                label: prefix.clone(),
                prefix,
                description: String::new(),
                body,
            });
            self.snippet_dialog.selected_id = Some(id);
        }
        save_preferences(&self.preferences);
        self.set_notification("Saved SQL snippet".into(), cx);
    }

    pub fn delete_selected_snippet(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.snippet_dialog.selected_id.as_ref() else { return };
        self.preferences.global_snippets.retain(|snippet| &snippet.id != id);
        save_preferences(&self.preferences);
        self.snippets_changed(window, cx);
    }

    // =========================================================================
    // SQL Folder & File Export / Terminal
    // =========================================================================

    pub fn choose_and_load_sql_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.choosing_sql_folder {
            return;
        }
        self.choosing_sql_folder = true;
        let picker = sql_folder_picker(window);
        cx.spawn_in(window, async move |this, cx| {
            let selection = picker.pick_folder().await
                .map(|folder| save_sql_folder(folder.path())).transpose();
            let _ = this.update_in(cx, |this, window, cx| {
                this.choosing_sql_folder = false;
                match selection {
                    Ok(Some(folder)) => {
                        this.sql_folder_path = Some(folder);
                        this.sql_folder_relative.clear();
                        this.expanded_sql_folders.clear();
                        this.sql_folder_entries.clear();
                        this.sql_folder_search.update(cx, |input, cx| {
                            input.set_value("", window, cx);
                            input.focus(window, cx);
                        });
                        this.sql_files_open = true;
                        this.reload_sql_folder_entries(cx);
                    }
                    Ok(None) => cx.notify(),
                    Err(error) => this.set_notification(error, cx),
                }
            });
        }).detach();
        cx.notify();
    }

    fn open_sql_folder_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.sql_files_open {
            self.close_sql_folder_panel(window, cx);
        } else if self.sql_folder_path.is_none() {
            self.choose_and_load_sql_folder(window, cx);
        } else {
            self.sql_files_open = true;
            self.sql_folder_search.update(cx, |input, cx| input.focus(window, cx));
            cx.notify();
        }
    }

    fn close_sql_folder_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sql_files_open = false;
        self.focus_active_sql_editor(window, cx);
        cx.notify();
    }

    fn handle_sql_navigation_shortcut(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let key = event.keystroke.key.as_str();
        let modifiers = &event.keystroke.modifiers;
        if !(modifiers.platform || modifiers.control)
            || modifiers.alt || modifiers.shift
            || !matches!(key, "f" | "h" | "g")
        {
            return false;
        }
        let Some(editor) = self.active_results_tab()
            .and_then(|(_, tab)| self.sql_editors.get(&tab.id))
            .cloned()
        else {
            return false;
        };
        if event.is_held {
            return true;
        }
        if key == "g" {
            let input = cx.new(|cx| InputState::new(window, cx).placeholder("Line number"));
            input.update(cx, |input, cx| input.focus(window, cx));
            self.go_to_line = Some(GoToLineDialog { editor, input, error: false });
            cx.notify();
        } else {
            editor.update(cx, |state, cx| state.open_search(key == "h", window, cx));
        }
        true
    }

    fn dismiss_go_to_line(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(dialog) = self.go_to_line.take() {
            dialog.editor.update(cx, |editor, cx| editor.focus(window, cx));
            cx.notify();
        }
    }

    fn submit_go_to_line(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(dialog) = &mut self.go_to_line else {
            return;
        };
        let line_count = dialog.editor.read(cx).text().len_lines(ropey::LineType::LF);
        let line = dialog.input.read(cx).value().trim().parse::<u32>()
            .ok().filter(|line| *line > 0 && (*line as usize) <= line_count);
        if let Some(line) = line {
            let editor = dialog.editor.clone();
            self.go_to_line = None;
            editor.update(cx, |editor, cx| {
                editor.set_cursor_position(Position::new(line - 1, 0), window, cx);
            });
        } else {
            dialog.error = true;
        }
        cx.notify();
    }

    fn focus_active_sql_editor(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((_, tab)) = self.active_results_tab()
            && let Some(editor) = self.sql_editors.get(&tab.id)
        {
            editor.update(cx, |editor, cx| editor.focus(window, cx));
        }
    }

    fn refresh_sql_folder_branch(&mut self, folder: &std::path::Path) {
        match list_sql_folder(folder.to_owned()) {
            Ok(entries) => { self.sql_folder_entries.insert(folder.to_owned(), entries); }
            Err(_) => { self.sql_folder_entries.remove(folder); }
        }
    }

    pub fn reload_sql_folder_entries(&mut self, cx: &mut Context<Self>) {
        let root = sql_folder().ok().flatten();
        if root != self.sql_folder_path {
            self.sql_folder_relative.clear();
            self.expanded_sql_folders.clear();
        }
        self.sql_folder_path = root;
        self.sql_folder_entries.clear();
        if self.sql_folder_path.is_some() {
            self.refresh_sql_folder_branch(std::path::Path::new(""));
            for folder in self.expanded_sql_folders.clone() {
                self.refresh_sql_folder_branch(&folder);
            }
            self.expanded_sql_folders.retain(|folder| self.sql_folder_entries.contains_key(folder));
            if !self.sql_folder_relative.as_os_str().is_empty()
                && managed_entry_path(&self.sql_folder_relative).is_err()
            {
                self.sql_folder_relative.clear();
            }
        }
        cx.notify();
    }

    pub fn open_sql_folder_entry(
        &mut self,
        path: &std::path::Path,
        is_dir: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let path = path.to_owned();
        if is_dir {
            if self.expanded_sql_folders.remove(&path) {
                self.sql_folder_relative = path;
                cx.notify();
                return;
            }
            match list_sql_folder(path.clone()) {
                Ok(entries) => {
                    self.sql_folder_relative = path.clone();
                    self.expanded_sql_folders.insert(path.clone());
                    self.sql_folder_entries.insert(path, entries);
                    cx.notify();
                }
                Err(error) => self.set_notification(error, cx),
            }
            return;
        }
        self.sql_folder_relative = path.parent().unwrap_or(std::path::Path::new("")).to_owned();
        let Some(ws) = self.active_workspace() else {
            self.set_notification("Open a connection workspace to load SQL into a tab.".into(), cx);
            return;
        };
        let ws_id = ws.id.clone();
        let tab_ids: Vec<String> = ws.sql_tabs.iter().map(|t| t.id.clone()).collect();
        let file_path = self.sql_folder_path.as_ref().and_then(|root| root.join(&path).to_str().map(str::to_owned));
        if file_path.as_deref().is_some_and(|file| self.activate_open_sql_file(file, window, cx)) {
            return;
        }
        match read_sql_file(path, ws_id.clone(), tab_ids) {
            Ok(opened) => {
                self.open_sql_tab_with_content(&ws_id, opened.name, opened.sql, window, cx);
                if let Some(ws) = self.active_workspace_mut()
                    && let Some(tab) = ws.sql_tabs.iter_mut().find(|tab| Some(&tab.id) == ws.active_sql_tab_id.as_ref())
                {
                    tab.file_path = file_path;
                }
                self.persist_workspaces();
                self.focus_active_sql_editor(window, cx);
            }
            Err(err) => {
                self.set_notification(err, cx);
            }
        }
    }

    // =========================================================================
    // Custom Titlebar & Settings Menu
    // =========================================================================

    fn activate_open_sql_file(&mut self, file: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some((owner, group, tab)) = self.workspaces.iter().find_map(|ws| {
            let tab = ws.sql_tabs.iter().find(|tab| tab.file_path.as_deref() == Some(file))?;
            let group = ws.sql_layout.as_ref().and_then(|layout| layout.groups.iter()
                .find(|group| group.tab_ids.contains(&tab.id)));
            Some((ws.id.clone(), group.map_or("pane-default", |group| &group.id).to_owned(), tab.id.clone()))
        }) else {
            return false;
        };
        self.active_workspace_id = Some(owner);
        self.activate_sql_tab(&group, &tab, cx);
        self.focus_active_sql_editor(window, cx);
        true
    }
}

impl Render for MaxLearningApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = WorkspacePalette::from_dark(self.preferences.dark_mode);

        div()
            .id("max-learning-root")
            .size_full()
            .bg(palette.bg)
            .text_color(palette.text)
            .flex()
            .flex_col()
            .overflow_hidden()
            .on_mouse_move(
                cx.listener(|this, event: &gpui::MouseMoveEvent, window, cx| {
                    if this.resizing_results.is_none()
                        && this.resizing_sql_panes.is_none()
                        && this.resizing_stacked_result.is_none()
                        && this.dragging_stack_scroll.is_none()
                    {
                        return;
                    }
                    // Safety guard: if the left mouse button was released outside the window,
                    // immediately end any active splitter or scrollbar drag.
                    if event.pressed_button != Some(MouseButton::Left) {
                        this.finish_results_resize();
                        this.resizing_stacked_result = None;
                        this.dragging_stack_scroll = None;
                        this.finish_sql_pane_resize();
                        cx.notify();
                        return;
                    }
                    if let Some(resize) = &this.resizing_sql_panes {
                        let delta_x = f32::from(event.position.x) - resize.start_x;
                        let min = sql_workspace::SQL_PANE_MIN_RATIO;
                        let ratio = (resize.start_ratio + delta_x / resize.pane_width)
                            .clamp(min, 1.0 - min);
                        if let Some(layout) = this.workspaces.iter_mut()
                            .find(|ws| ws.id == resize.workspace_id)
                            .and_then(|ws| ws.sql_layout.as_mut())
                            .filter(|layout| layout.groups.len() == 2)
                            && (layout.split_ratio.unwrap_or(0.5) - ratio).abs()
                                * resize.pane_width >= 1.0
                        {
                            layout.split_ratio = Some(ratio);
                            cx.notify();
                        }
                    } else if let Some(resize) = &this.resizing_results {
                        let viewport_h = f32::from(window.viewport_size().height) - chrome::TASK_BAR_HEIGHT;
                        let next_h = (resize.start_height + resize.start_y - f32::from(event.position.y))
                            .clamp(100.0, (viewport_h - 120.0).max(200.0));
                        let (workspace, group) = (resize.workspace_id.clone(), resize.tab_id.clone());
                        let default_height = this.preferences.results_height;
                        if let Some(results) = this.tab_results_mut(&workspace, &group)
                            && (results.height.unwrap_or(default_height) - next_h).abs() >= 2.0
                        {
                            results.height = Some(next_h);
                            cx.notify();
                        }
                    } else if let Some(resize) = this.resizing_stacked_result.clone() {
                        let delta_y = f32::from(event.position.y) - resize.start_y;
                        let next_h = (resize.start_height + delta_y).clamp(54.0, 900.0);
                        if let Some(heights) =
                            this.stacked_result_heights.get_mut(&resize.result_key)
                            && let Some(slot) = heights.get_mut(resize.set_index)
                            && (*slot - next_h).abs() >= 2.0
                        {
                            *slot = next_h;
                            cx.notify();
                        }
                    } else if let Some(drag) = this.dragging_stack_scroll.clone() {
                        if let Some(handle) = this.sql_result_scrolls.get(&drag.result_key) {
                            let delta_y = f32::from(event.position.y) - drag.start_mouse_y;
                            let next_y = (drag.start_scroll_y
                                + (delta_y / drag.track_travel) * drag.max_scroll_y)
                                .clamp(0.0, drag.max_scroll_y);
                            let cur = handle.offset();
                            if (f32::from(cur.y) + next_y).abs() >= 1.0 {
                                handle.set_offset(gpui::point(cur.x, px(-next_y)));
                                cx.notify();
                            }
                        }
                    }
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.finish_sql_pane_resize();
                    let mut changed = false;
                    this.finish_results_resize();
                    if this.resizing_stacked_result.take().is_some() {
                        changed = true;
                    }
                    if this.dragging_stack_scroll.take().is_some() {
                        changed = true;
                    }
                    if changed {
                        cx.notify();
                    }
                }),
            )
            .on_action(cx.listener(|this, _: &RunSql, window, cx| {
                if this.shortcut_dialog.is_some()
                    || this.excel_import.is_some()
                    || this.go_to_line.is_some()
                    || this.rename_sql_tab.is_some()
                    || this.sql_folder_name_dialog.is_some()
                    || this.connection_dialog.open
                    || this.snippet_dialog.open
                    || this.confirm_action.is_some()
                {
                    return;
                }
                this.run_active_sql_query(window, cx);
            }))
            .capture_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if this.excel_import.is_some() {
                    if event.keystroke.key == "escape" {
                        this.excel_import = None;
                        this.focus_active_sql_editor(window, cx);
                        cx.notify();
                        cx.stop_propagation();
                        window.prevent_default();
                    }
                    return;
                }
                if this.go_to_line.is_some() {
                    match event.keystroke.key.as_str() {
                        "enter" => this.submit_go_to_line(window, cx),
                        "escape" => this.dismiss_go_to_line(window, cx),
                        _ => return,
                    }
                    cx.stop_propagation();
                    window.prevent_default();
                    return;
                }
                if this.sql_folder_name_dialog.is_some() {
                    match event.keystroke.key.as_str() {
                        "enter" => this.save_sql_folder_entry_name(window, cx),
                        "escape" => this.dismiss_sql_tab_rename(window, cx),
                        _ => return,
                    }
                    cx.stop_propagation();
                    window.prevent_default();
                    return;
                }
                if this.rename_sql_tab.is_some() {
                    match event.keystroke.key.as_str() {
                        "enter" => this.save_sql_tab_name(window, cx),
                        "escape" => this.dismiss_sql_tab_rename(window, cx),
                        _ => return,
                    }
                    cx.stop_propagation();
                    window.prevent_default();
                    return;
                }
                if this.snippet_dialog.open && event.keystroke.key == "escape" {
                    this.close_snippet_settings(window, cx);
                    cx.stop_propagation();
                    window.prevent_default();
                    return;
                }
                if this.connection_dialog.open && event.keystroke.key == "escape" {
                    this.dismiss_connection_dialog(cx);
                    cx.stop_propagation();
                    window.prevent_default();
                    return;
                }
                if this.connection_dialog.open
                    || this.snippet_dialog.open
                    || this.confirm_action.is_some()
                {
                    return;
                }
                if this.shortcut_dialog.is_some() {
                    if this.handle_shortcut_dialog_key(event, window, cx) {
                        cx.stop_propagation();
                        window.prevent_default();
                    }
                    return;
                }
                let key = event.keystroke.key.as_str();
                let modifiers = &event.keystroke.modifiers;
                if this.handle_task_shortcut(event, window, cx)
                    || this.handle_sql_navigation_shortcut(event, window, cx)
                {
                    cx.stop_propagation();
                    window.prevent_default();
                    return;
                }
                if (modifiers.platform || modifiers.control)
                    && !modifiers.alt && !modifiers.shift
                    && key == "w"
                {
                    if !event.is_held {
                        this.close_active_sql_tab(window, cx);
                    }
                    cx.stop_propagation();
                    window.prevent_default();
                } else if ((modifiers.platform || modifiers.control) && key == "enter") || key == "f5" {
                    this.run_active_sql_query(window, cx);
                    cx.stop_propagation();
                    window.prevent_default();
                }
            }))
            .child(self.render_sql_toolbar(palette))
            .child(
                div()
                    .flex_1()
                    .w_full()
                    .flex()
                    .overflow_hidden()
                    .child(self.render_sql_workspace(palette, window, cx))
                    .when(self.sql_files_open, |el| {
                        el.child(self.render_sql_files_panel(palette, cx))
                    }),
            )
            .child(self.render_task_bar(palette, cx))
            .when(self.snippet_dialog.open || self.shortcut_dialog.is_some(), |el| {
                el.child(self.render_input_settings(palette, cx))
            })
            .when(self.excel_import.is_some(), |el| el.child(self.render_excel_import(palette, cx)))
            .when(self.connection_dialog.open, |el| {
                el.child(self.render_connection_dialog(palette, window, cx))
            })
            .when_some(self.rename_sql_tab.as_ref(), |el, (_, _, input)| {
                el.child(self.render_rename_sql_tab(input, "Rename SQL tab", false, palette, cx))
            })
            .when_some(self.sql_folder_name_dialog.as_ref(), |el, (action, input)| {
                let title = match action {
                    SqlFolderNameAction::CreateFolder { .. } => "New folder",
                    SqlFolderNameAction::Rename { directory: true, .. } => "Rename folder",
                    SqlFolderNameAction::Rename { directory: false, .. } => "Rename SQL file",
                };
                el.child(self.render_rename_sql_tab(input, title, true, palette, cx))
            })
            .when_some(self.go_to_line.as_ref(), |el, dialog| {
                el.child(self.render_go_to_line_dialog(dialog, palette, cx))
            })
            .when_some(self.confirm_action.clone(), |el, confirm| {
                el.child(self.render_confirm_dialog(&confirm, palette, cx))
            })
            .when_some(self.notification.clone(), |el, msg| {
                el.child(
                    div()
                        .absolute()
                        .right(px(16.0))
                        .bottom(px(chrome::TASK_BAR_HEIGHT + 16.0))
                        .px(px(14.0))
                        .py(px(8.0))
                        .rounded(px(6.0))
                        .bg(palette.surface)
                        .border_1()
                        .border_color(palette.accent)
                        .shadow_lg()
                        .text_size(px(12.0))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(palette.text)
                        .child(msg),
                )
            })
    }
}

#[cfg(test)]
mod sql_tab_close_tests {
    use super::*;

    fn test_workspace() -> WorkspaceDefinition {
        let config = serde_json::from_value(serde_json::json!({
            "engine": "mssql", "host": "localhost", "port": 1433, "database": "master", "user": "sa"
        }))
        .unwrap();
        create_workspace_from_config("Test".into(), config, None)
    }

    #[test]
    fn reconnect_reuses_workspace_and_preserves_sql_tabs_and_database_selections() {
        let mut owner = test_workspace();
        owner.sql_tabs[0].sql = "SELECT N'Việt 😀';\nSELECT 2;".into();
        owner.sql_tabs[0].query_database = Some("analytics".into());
        let tabs = owner.sql_tabs.clone();
        let layout = owner.sql_layout.clone();
        let mut source = owner.source.clone();
        source.session_id = Some("reconnected-session".into());
        source.database_sessions.insert(source.config.database.clone(), "reconnected-session".into());
        owner.source.session_id = None;
        owner.source.database_sessions.clear();
        let workspaces = vec![owner.clone()];
        assert_eq!(workspaces.iter().filter(|ws| ws.is_connected()).count(), 0);
        assert_eq!(MaxLearningApp::connection_workspace_id(&workspaces, None, &source.config), Some(owner.id.clone()));
        MaxLearningApp::replace_workspace_connection(&mut owner, source, DatabaseSchema::default());
        assert!(owner.is_connected());
        assert_eq!(owner.sql_tabs, tabs);
        assert_eq!(owner.sql_layout, layout);
        let workspaces = vec![owner.clone()];
        assert_eq!(workspaces.iter().filter(|ws| ws.is_connected()).map(|ws| &ws.id).collect::<Vec<_>>(), [&owner.id]);
        let group = owner.sql_layout.as_ref().unwrap().groups[0].id.clone();
        assert_eq!(MaxLearningApp::new_sql_tab_target(&workspaces, &owner, &group), (None, "analytics".into()));
    }

    #[test]
    fn new_tab_inherits_the_target_panes_server_and_database_even_after_disconnect() {
        let mut owner = test_workspace();
        let mut other = test_workspace();
        other.source.config.database = "production".into();
        owner.sql_tabs[0].connection_id = Some(other.id.clone());
        owner.sql_tabs[0].query_database = Some("reporting".into());
        let second = SqlTab { id: "second-tab".into(), connection_id: None,
            query_database: Some("local-db".into()), ..owner.sql_tabs[0].clone() };
        owner.sql_tabs.push(second);
        owner.sql_layout.as_mut().unwrap().groups.push(SqlPaneGroup {
            id: "second-pane".into(), tab_ids: vec!["second-tab".into()], active_tab_id: "second-tab".into(), results: None,
        });
        owner.active_sql_tab_id = Some("second-tab".into());
        let group = owner.sql_layout.as_ref().unwrap().groups[0].id.clone();
        let workspaces = vec![owner.clone(), other.clone()];
        assert_eq!(MaxLearningApp::new_sql_tab_target(&workspaces, &owner, &group),
            (Some(other.id.clone()), "reporting".into()));
        assert_eq!(MaxLearningApp::new_sql_tab_target(&workspaces, &owner, "second-pane"),
            (None, "local-db".into()));
        owner.sql_tabs[0].query_database = None;
        let workspaces = vec![owner.clone(), other.clone()];
        assert_eq!(MaxLearningApp::new_sql_tab_target(&workspaces, &owner, &group),
            (Some(other.id.clone()), "production".into()));
        let mut changed_config = other.source.config.clone();
        changed_config.host = "another-server".into();
        assert!(MaxLearningApp::connection_workspace_id(&workspaces, None, &changed_config).is_none());
        assert_eq!(MaxLearningApp::connection_workspace_id(&workspaces, Some(&other.id), &changed_config), Some(other.id));
    }

    #[test]
    fn creating_a_tab_after_deleting_the_last_file_restores_a_valid_pane() {
        let mut workspace = test_workspace();
        let mut tab = workspace.sql_tabs.pop().unwrap();
        workspace.active_sql_tab_id = None;
        workspace.sql_layout.as_mut().unwrap().groups.clear();
        tab.id = "new-tab".into();
        MaxLearningApp::insert_sql_tab(&mut workspace, "pane-default", tab);
        let layout = workspace.sql_layout.as_ref().unwrap();
        assert_eq!(layout.active_group_id, "pane-default");
        assert_eq!(layout.groups[0].tab_ids, ["new-tab"]);
        assert_eq!(layout.groups[0].active_tab_id, "new-tab");
        assert_eq!(workspace.active_sql_tab_id.as_deref(), Some("new-tab"));
    }

    #[test]
    fn deleting_folder_closes_bound_tabs_and_repairs_panes_even_for_last_or_protected_tabs() {
        let mut workspace = test_workspace();
        let tab = workspace.sql_tabs[0].clone();
        workspace.sql_tabs[0].file_path = Some("/queries/reports/a.sql".into());
        workspace.sql_tabs[0].locked = true;
        workspace.sql_tabs[0].pinned = true;
        workspace.sql_tabs.push(SqlTab {
            id: "nested".into(), file_path: Some("/queries/reports/nested/b.sql".into()), ..tab.clone()
        });
        workspace.sql_tabs.push(SqlTab {
            id: "keep".into(), file_path: Some("/queries/reports-old/a.sql".into()), ..tab
        });
        workspace.sql_layout.as_mut().unwrap().groups.push(SqlPaneGroup {
            id: "second".into(), tab_ids: vec!["nested".into(), "keep".into()],
            active_tab_id: "nested".into(), results: None,
        });
        let removed = MaxLearningApp::remove_deleted_file_tabs(&mut workspace, std::path::Path::new("/queries/reports"));
        assert_eq!(removed.len(), 2);
        assert_eq!(workspace.sql_tabs.len(), 1);
        assert_eq!(workspace.active_sql_tab_id.as_deref(), Some("keep"));
        let layout = workspace.sql_layout.as_ref().unwrap();
        assert_eq!(layout.groups.len(), 1);
        assert_eq!(layout.groups[0].active_tab_id, "keep");
        assert_eq!(layout.active_group_id, "second");
        assert!(MaxLearningApp::remove_deleted_file_tabs(&mut workspace, std::path::Path::new("/queries/missing.sql")).is_empty());
        assert_eq!(MaxLearningApp::remove_deleted_file_tabs(&mut workspace, std::path::Path::new("/queries/reports-old/a.sql")), ["keep"]);
        assert!(workspace.sql_tabs.is_empty());
        assert!(workspace.active_sql_tab_id.is_none());
        assert!(workspace.sql_layout.as_ref().unwrap().groups.is_empty());
    }

    #[test]
    fn reopened_tab_keeps_its_sql_and_database_and_restores_its_position() {
        let mut workspace = test_workspace();
        let mut tab = workspace.sql_tabs[0].clone();
        tab.id = "report-tab".into();
        tab.sql = "SELECT N'Đã sửa';".into();
        tab.connection_id = Some("reporting-server".into());
        tab.query_database = Some("reporting".into());
        tab.file_path = Some("/queries/report.sql".into());
        let group = &mut workspace.sql_layout.as_mut().unwrap().groups[0];
        let group_id = group.id.clone();
        group.tab_ids.insert(0, tab.id.clone());
        workspace.sql_tabs.push(tab.clone());

        let (removed, position) = MaxLearningApp::remove_sql_tab(
            &mut workspace, &group_id, &tab.id, false,
        ).unwrap();
        ClosedSqlTab {
            workspace_id: workspace.id.clone(),
            group_id,
            position,
            tab: removed,
        }.restore(&mut workspace);

        assert_eq!(workspace.sql_tabs.last(), Some(&tab));
        assert_eq!(workspace.active_sql_tab_id.as_deref(), Some(tab.id.as_str()));
        assert_eq!(workspace.sql_layout.unwrap().groups[0].tab_ids[0], tab.id);
    }

    #[test]
    fn closing_a_panes_tabs_preserves_protected_tabs_and_the_last_tab_of_a_running_pane() {
        let mut workspace = test_workspace();
        let tab = workspace.sql_tabs[0].clone();
        let keep_id = tab.id.clone();
        let layout = workspace.sql_layout.as_mut().unwrap();
        let first_pane = layout.active_group_id.clone();

        for (id, pinned, locked) in [("pinned", true, false), ("locked", false, true), ("plain", false, false)] {
            workspace.sql_tabs.push(SqlTab { id: id.into(), pinned, locked, ..tab.clone() });
        }
        layout.groups.push(SqlPaneGroup {
            id: "second".into(),
            tab_ids: vec!["pinned".into(), "locked".into(), "plain".into()],
            active_tab_id: "plain".into(),
            results: Default::default(),
        });

        assert!(MaxLearningApp::remove_sql_tab(&mut workspace, "second", "pinned", false).is_none());
        assert!(MaxLearningApp::remove_sql_tab(&mut workspace, "second", "locked", false).is_none());
        assert!(MaxLearningApp::remove_sql_tab(&mut workspace, "second", "plain", false).is_some());

        workspace.sql_tabs.iter_mut().find(|tab| tab.id == "pinned").unwrap().pinned = false;
        workspace.sql_tabs.iter_mut().find(|tab| tab.id == "locked").unwrap().locked = false;
        assert!(MaxLearningApp::remove_sql_tab(&mut workspace, "second", "pinned", true).is_some());
        assert!(MaxLearningApp::remove_sql_tab(&mut workspace, "second", "locked", true).is_none());
        assert!(MaxLearningApp::remove_sql_tab(&mut workspace, "second", "locked", false).is_some());
        assert_eq!(workspace.sql_layout.as_ref().unwrap().groups.len(), 1);
        assert!(MaxLearningApp::remove_sql_tab(&mut workspace, &first_pane, &keep_id, false).is_none());
    }
}
