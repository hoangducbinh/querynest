mod connections;
mod files;
mod navigation;
mod queries;
mod runtime;
mod settings;
mod snippets;
mod tabs;
#[cfg(test)]
mod tests;
mod view;

pub use runtime::{spawn_tokio, tokio_runtime};

pub mod chrome;
pub mod dialogs;
mod excel_import;
mod explorer;
pub mod result_selection;
mod result_copy;
pub mod result_table;
mod sql_completion;
mod sql_diagnostics;
pub mod sql_workspace;
mod task_shortcuts;
pub mod theme;

use crate::database::mssql::{
    MsConfig, MsState, ms_cancel, ms_catalog, ms_connect, ms_databases, ms_disconnect,
    ms_open_database, ms_query_sets, ms_test_connection,
};
use crate::database::postgres::{
    PgConfig, PgState, pg_cancel, pg_catalog, pg_connect, pg_databases, pg_disconnect,
    pg_open_database, pg_query, pg_test_connection,
};
use crate::models::{
    ConnectionProfile, DatabaseSchema, DbEngine, RemoteConfig, SqlExecutionResult, SqlLayout,
    SqlPaneGroup, SqlResultSet, SqlSnippet, SqlTab, SqlTabResults, WorkspaceDefinition,
    WorkspaceSource,
};
use crate::sql::files::{
    SqlFolderEntry, clear_sql_folder, create_numbered_query_file, list_sql_folder, managed_entry_path,
    move_query_file, read_sql_file, rename_query_folder, save_sql_folder, sql_folder,
    sql_folder_picker, validated_folder_name, validated_tab_file_name,
};
use crate::sql::utils::{split_sql_statements, sql_may_change_schema};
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
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Instant,
};
use uuid::Uuid;

gpui::actions!(sql_workspace, [RunSql]);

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
            let original = layout
                .groups
                .iter()
                .position(|group| group.id == self.group_id);
            let index = original
                .or_else(|| {
                    layout
                        .groups
                        .iter()
                        .position(|group| group.id == layout.active_group_id)
                })
                .unwrap_or(0);
            let group = &mut layout.groups[index];
            let position = original.map_or(group.tab_ids.len(), |_| {
                self.position.min(group.tab_ids.len())
            });
            group.tab_ids.insert(position, id.clone());
            group.active_tab_id = id.clone();
            layout.active_group_id = group.id.clone();
        }
        workspace.active_sql_tab_id = Some(id);
        if workspace
            .sql_layout
            .as_ref()
            .is_some_and(|layout| !layout.groups.is_empty())
        {
            workspace.sql_tabs.push(self.tab);
        } else {
            workspace
                .sql_tabs
                .insert(self.position.min(workspace.sql_tabs.len()), self.tab);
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
    list_scroll: gpui::UniformListScrollHandle,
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

#[derive(Clone)]
struct RunningSqlControl {
    cancel: Arc<AtomicBool>,
    done: Arc<AtomicBool>,
}

pub struct MaxLearningApp {
    pub pg_state: PgState,
    pub ms_state: MsState,
    pub preferences: AppPreferences,
    excel_import: Option<excel_import::ExcelImportDialog>,
    result_copy: Option<result_copy::ResultCopyDialog>,
    pub workspaces: Vec<WorkspaceDefinition>,
    pub active_workspace_id: Option<String>,
    pub saved_connections: Vec<ConnectionProfile>,

    resizing_results: Option<ResultsPaneResize>,
    resizing_sql_panes: Option<SqlPaneResize>,
    pub resizing_stacked_result: Option<StackedResultResize>,
    pub dragging_stack_scroll: Option<StackScrollDrag>,
    connection_info_open: bool,
    explorer_open: bool,
    explorer_expanded: HashSet<String>,
    explorer_show_sql_files: bool,

    pub sql_folder_path: Option<PathBuf>,
    sql_folder_entries: HashMap<PathBuf, Vec<SqlFolderEntry>>,
    expanded_sql_folders: HashSet<PathBuf>,
    sql_file_move_pending: bool,
    sql_folder_relative: PathBuf,
    sql_folder_search: Entity<InputState>,
    choosing_sql_path: bool,
    task_chord: Option<std::time::Instant>,

    pub sql_editors: HashMap<String, Entity<InputState>>,
    sql_diagnostic_tasks: HashMap<String, gpui::Task<()>>,
    closed_sql_tabs: VecDeque<ClosedSqlTab>,
    pub sql_editor_subscriptions: HashMap<String, Subscription>,
    rename_sql_tab: Option<(String, String, Entity<InputState>)>,
    sql_folder_name_dialog: Option<(SqlFolderNameAction, Entity<InputState>)>,
    settings_page: Option<settings::SettingsPage>,
    settings_focus: gpui::FocusHandle,
    shortcut_dialog: Option<task_shortcuts::ShortcutDialog>,
    go_to_line: Option<GoToLineDialog>,
    pub sql_running_groups: HashSet<String>,
    pub sql_running_started: HashMap<String, Instant>,
    running_sql_targets: HashMap<String, (DbEngine, String)>,
    running_sql_controls: HashMap<String, RunningSqlControl>,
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

impl ConnectionDialogState {
    fn new(window: &mut Window, cx: &mut Context<MaxLearningApp>) -> Self {
        Self {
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
        }
    }
}

impl MaxLearningApp {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        sql_completion::register_sql_language();
        let mut preferences = load_preferences();
        sync_gpui_theme(&preferences, cx);
        let saved_connections = load_connections();
        let mut persisted = load_workspaces();
        migrate_workspace_snippets(&mut preferences, &mut persisted);

        let connection_dialog = ConnectionDialogState::new(window, cx);

        let snippet_dialog = SnippetSettingsDialogState {
            list_scroll: gpui::UniformListScrollHandle::new(),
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
            HashMap::from([(
                PathBuf::new(),
                list_sql_folder(PathBuf::new()).unwrap_or_default(),
            )])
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
            result_copy: None,
            workspaces: persisted.workspaces,
            active_workspace_id,
            saved_connections,
            resizing_results: None,
            resizing_sql_panes: None,
            resizing_stacked_result: None,
            dragging_stack_scroll: None,
            connection_info_open: false,
            explorer_open: false,
            explorer_expanded: HashSet::new(),
            explorer_show_sql_files: false,
            sql_folder_path,
            sql_folder_entries,
            expanded_sql_folders: HashSet::new(),
            sql_file_move_pending: false,
            sql_folder_relative: PathBuf::new(),
            sql_folder_search: cx
                .new(|cx| InputState::new(window, cx).placeholder("Find SQL files")),
            choosing_sql_path: false,
            task_chord: None,
            sql_editors: HashMap::new(),
            sql_diagnostic_tasks: HashMap::new(),
            closed_sql_tabs: VecDeque::new(),
            sql_editor_subscriptions: HashMap::new(),
            rename_sql_tab: None,
            sql_folder_name_dialog: None,
            settings_page: None,
            settings_focus: cx.focus_handle(),
            shortcut_dialog: None,
            go_to_line: None,
            sql_running_groups: HashSet::new(),
            sql_running_started: HashMap::new(),
            running_sql_targets: HashMap::new(),
            running_sql_controls: HashMap::new(),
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

        let snippet_filter = cx.subscribe(
            &app.snippet_dialog.filter,
            |_, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            },
        );
        app.sql_editor_subscriptions
            .insert("snippet-filter".into(), snippet_filter);
        let subscription = cx.subscribe(&app.sql_folder_search, |_, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        });
        app.sql_editor_subscriptions
            .insert("sql-folder-search".into(), subscription);
        let subscription = cx.subscribe(
            &app.connection_dialog.password_input,
            |app, _, event, cx| {
                if app.connection_dialog.open
                    && matches!(event, InputEvent::PressEnter { secondary: false })
                {
                    app.submit_dialog_connection(cx);
                }
            },
        );
        app.sql_editor_subscriptions
            .insert("connection-password".into(), subscription);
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
                    if let Some(tab) = this
                        .workspaces
                        .iter_mut()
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
        let Some(editor) = self.sql_editors.get(tab_id) else {
            return;
        };
        let Some(engine) = self.workspaces.iter().find_map(|workspace| {
            let tab = workspace.sql_tabs.iter().find(|tab| tab.id == tab_id)?;
            Some(
                self.sql_tab_connection(workspace, tab)
                    .unwrap_or(workspace)
                    .source
                    .kind,
            )
        }) else {
            return;
        };
        let text = editor.read(cx).text().clone();
        let editor = editor.downgrade();
        let executor = cx.background_executor().clone();
        let tab = tab_id.to_owned();
        let task = cx.spawn(async move |app, cx| {
            gpui::Timer::after(std::time::Duration::from_millis(350)).await;
            let (text, (syntax, names)) = executor
                .spawn(async move {
                    let analysis = sql_diagnostics::analyze_sql(&text, engine);
                    (text, analysis)
                })
                .await;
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
                })
                .ok()
                .flatten()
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

    fn clear_result_selections_except(
        &self,
        active_grid: Option<gpui::EntityId>,
        cx: &mut gpui::App,
    ) {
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
}
