use crate::models::{
    ConnectionProfile, DbEngine, RemoteConfig, SqlLayout, SqlPaneGroup, SqlSnippet, SqlTab,
    WorkspaceDefinition, WorkspaceSource, default_sql_snippets,
};
use crate::sql::files::{app_config_dir, atomic_write, sync_query_file};
use serde::{Deserialize, Serialize};
use std::{collections::HashMap, fs, path::PathBuf};
use uuid::Uuid;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppPreferences {
    #[serde(default)]
    pub theme: crate::appearance::ThemeChoice,
    #[serde(skip)]
    pub appearance: crate::appearance::Appearance,
    pub editor_font_size: f32,
    pub sidebar_width: f32,
    pub results_height: f32,
    pub snippets_enabled: bool,
    pub global_snippets: Vec<SqlSnippet>,
    #[serde(default)]
    dbforge_snippets_seeded: bool,
    #[serde(default)]
    pub task_shortcuts: HashMap<String, String>,
}

impl Default for AppPreferences {
    fn default() -> Self {
        Self {
            theme: Default::default(),
            appearance: Default::default(),
            editor_font_size: 14.0,
            sidebar_width: 272.0,
            results_height: 300.0,
            snippets_enabled: true,
            global_snippets: default_sql_snippets(),
            dbforge_snippets_seeded: true,
            task_shortcuts: HashMap::new(),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PersistedWorkspaces {
    pub workspaces: Vec<WorkspaceDefinition>,
    pub active_workspace_id: Option<String>,
}

fn storage_file(name: &str) -> Result<PathBuf, String> {
    Ok(app_config_dir()?.join(name))
}

pub fn load_preferences() -> AppPreferences {
    let Ok(path) = storage_file("preferences.json") else {
        return AppPreferences::default();
    };
    let Ok(bytes) = fs::read(path) else {
        return AppPreferences::default();
    };
    let mut preferences: AppPreferences = serde_json::from_slice(&bytes).unwrap_or_default();
    preferences.appearance = preferences.theme.appearance();
    if !preferences.editor_font_size.is_finite() {
        preferences.editor_font_size = 14.0;
    }
    preferences.editor_font_size = preferences.editor_font_size.clamp(8.0, 40.0);
    preferences
}

pub fn save_preferences(prefs: &AppPreferences) {
    let _ = write_preferences(prefs);
}

pub(crate) fn write_preferences(prefs: &AppPreferences) -> Result<(), String> {
    let bytes = serde_json::to_vec_pretty(prefs).map_err(|error| error.to_string())?;
    atomic_write(storage_file("preferences.json")?, &bytes)
}

pub(crate) fn migrate_workspace_snippets(
    prefs: &mut AppPreferences,
    persisted: &mut PersistedWorkspaces,
) {
    let has_legacy_workspace_snippets = persisted
        .workspaces
        .iter()
        .any(|workspace| !workspace.sql_snippets.is_empty());
    if !has_legacy_workspace_snippets && prefs.dbforge_snippets_seeded {
        return;
    }
    if !prefs.dbforge_snippets_seeded {
        for snippet in &mut prefs.global_snippets {
            snippet.upgrade_dbforge_abbreviation();
        }
    }
    for snippet in persisted
        .workspaces
        .iter()
        .flat_map(|workspace| &workspace.sql_snippets)
    {
        let mut snippet = snippet.clone();
        snippet.upgrade_dbforge_abbreviation();
        merge_snippet(&mut prefs.global_snippets, &snippet);
    }
    if !prefs.dbforge_snippets_seeded {
        upgrade_dbforge_snippets(prefs);
    }
    if let Err(error) = write_preferences(prefs) {
        eprintln!("Could not migrate SQL snippets: {error}");
        return;
    }
    if has_legacy_workspace_snippets {
        for workspace in &mut persisted.workspaces {
            workspace.sql_snippets.clear();
        }
        save_workspaces(
            &persisted.workspaces,
            persisted.active_workspace_id.as_deref(),
        );
    }
}

fn upgrade_dbforge_snippets(prefs: &mut AppPreferences) {
    for snippet in default_sql_snippets()
        .into_iter()
        .filter(|snippet| matches!(snippet.prefix.as_str(), "ssf" | "addcolumn"))
    {
        if !prefs
            .global_snippets
            .iter()
            .any(|existing| existing.prefix.eq_ignore_ascii_case(&snippet.prefix))
        {
            merge_snippet(&mut prefs.global_snippets, &snippet);
        }
    }
    prefs.dbforge_snippets_seeded = true;
}

fn merge_snippet(shared: &mut Vec<SqlSnippet>, snippet: &SqlSnippet) {
    let mut prefix = snippet.prefix.clone();
    let mut suffix = 2;
    while let Some(existing) = shared
        .iter()
        .find(|existing| existing.prefix.eq_ignore_ascii_case(&prefix))
    {
        if existing.body == snippet.body {
            return;
        }
        prefix = format!("{}_{suffix}", snippet.prefix);
        suffix += 1;
    }
    let mut entry = snippet.clone();
    entry.prefix = prefix;
    if shared.iter().any(|existing| existing.id == entry.id) {
        entry.id = format!("{}-{}", entry.id, Uuid::new_v4());
    }
    shared.push(entry);
}

pub fn load_connections() -> Vec<ConnectionProfile> {
    let Ok(path) = storage_file("connections.json") else {
        return Vec::new();
    };
    let Ok(bytes) = fs::read(path) else {
        return Vec::new();
    };
    serde_json::from_slice(&bytes).unwrap_or_default()
}

pub fn save_connections(profiles: &[ConnectionProfile]) -> Result<(), String> {
    let bytes = serde_json::to_vec_pretty(profiles).map_err(|error| error.to_string())?;
    atomic_write(storage_file("connections.json")?, &bytes)
}

pub fn load_workspaces() -> PersistedWorkspaces {
    let Ok(path) = storage_file("workspaces.json") else {
        return PersistedWorkspaces {
            workspaces: Vec::new(),
            active_workspace_id: None,
        };
    };
    let Ok(bytes) = fs::read(path) else {
        return PersistedWorkspaces {
            workspaces: Vec::new(),
            active_workspace_id: None,
        };
    };
    let mut persisted: PersistedWorkspaces =
        serde_json::from_slice(&bytes).unwrap_or(PersistedWorkspaces {
            workspaces: Vec::new(),
            active_workspace_id: None,
        });
    // Live sockets are per-process; clear transient session IDs on startup
    for ws in &mut persisted.workspaces {
        ws.source.session_id = None;
        ws.source.database_sessions.clear();
        if let Some(layout) = &mut ws.sql_layout {
            for pane in &mut layout.groups {
                if let Some(results) = pane.results.take() {
                    for tab in &mut ws.sql_tabs {
                        if pane.tab_ids.contains(&tab.id) {
                            tab.results = results.clone();
                        }
                    }
                }
            }
        }
        // Empty panes are intentional when the only tab is split into another pane.
    }
    persisted
}

enum WorkspaceWrite {
    OpenFile { path: String, sql: String },
    Save(PersistedWorkspaces),
    Flush(std::sync::mpsc::Sender<Result<(), String>>),
}

/// One writer preserves save order while serialization and fsync stay off the UI thread.
struct WorkspaceWriter(std::sync::mpsc::Sender<WorkspaceWrite>);

impl WorkspaceWriter {
    fn new(path: PathBuf) -> Self {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut last_result = Ok(());
            let mut synced_files: HashMap<String, String> = fs::read(&path)
                .ok()
                .and_then(|bytes| serde_json::from_slice::<PersistedWorkspaces>(&bytes).ok())
                .into_iter()
                .flat_map(|snapshot| snapshot.workspaces)
                .flat_map(|workspace| workspace.sql_tabs)
                .filter_map(|tab| tab.file_path.map(|path| (path, tab.sql)))
                .collect();
            for command in rx {
                match command {
                    WorkspaceWrite::OpenFile { path, sql } => {
                        synced_files.insert(path, sql);
                    }
                    WorkspaceWrite::Save(mut payload) => {
                        for ws in &mut payload.workspaces {
                            ws.source.session_id = None;
                            ws.source.database_sessions.clear();
                            for tab in &ws.sql_tabs {
                                let Some(file) = &tab.file_path else { continue };
                                if !std::path::Path::new(file).is_absolute() {
                                    continue;
                                }
                                let previous =
                                    synced_files.get(file).map(String::as_str).unwrap_or("");
                                if previous == tab.sql {
                                    continue;
                                }
                                match sync_query_file(
                                    std::path::Path::new(file),
                                    previous,
                                    &tab.sql,
                                ) {
                                    Ok(()) => {
                                        synced_files.insert(file.clone(), tab.sql.clone());
                                    }
                                    Err(error) => eprintln!("Could not save {file}: {error}"),
                                }
                            }
                        }
                        last_result = serde_json::to_vec(&payload)
                            .map_err(|error| error.to_string())
                            .and_then(|bytes| atomic_write(path.clone(), &bytes));
                        if let Err(error) = &last_result {
                            eprintln!("Could not save SQL workspace: {error}");
                        }
                    }
                    WorkspaceWrite::Flush(reply) => {
                        let _ = reply.send(last_result.clone());
                    }
                }
            }
        });
        Self(tx)
    }

    fn save(&self, payload: PersistedWorkspaces) {
        let _ = self.0.send(WorkspaceWrite::Save(payload));
    }

    fn flush(&self) -> Result<(), String> {
        let (tx, rx) = std::sync::mpsc::channel();
        self.0
            .send(WorkspaceWrite::Flush(tx))
            .map_err(|e| e.to_string())?;
        rx.recv().map_err(|e| e.to_string())?
    }
}

fn workspace_writer() -> Option<&'static WorkspaceWriter> {
    static WRITER: std::sync::OnceLock<Option<WorkspaceWriter>> = std::sync::OnceLock::new();
    WRITER
        .get_or_init(|| {
            storage_file("workspaces.json")
                .ok()
                .map(WorkspaceWriter::new)
        })
        .as_ref()
}

pub fn save_workspaces(workspaces: &[WorkspaceDefinition], active_workspace_id: Option<&str>) {
    if let Some(writer) = workspace_writer() {
        writer.save(PersistedWorkspaces {
            workspaces: workspaces.to_vec(),
            active_workspace_id: active_workspace_id.map(str::to_owned),
        });
    }
}

pub(crate) fn register_open_sql_file(path: &str, sql: &str) {
    if let Some(writer) = workspace_writer() {
        let _ = writer.0.send(WorkspaceWrite::OpenFile {
            path: path.to_owned(),
            sql: sql.to_owned(),
        });
    }
}

pub fn flush_workspaces() -> Result<(), String> {
    workspace_writer().map_or(Ok(()), WorkspaceWriter::flush)
}

pub fn create_workspace_from_config(
    name: String,
    config: RemoteConfig,
    color: Option<String>,
) -> WorkspaceDefinition {
    let ws_id = format!("ws-{}", Uuid::new_v4());
    let tab_id = format!("sql-{}", Uuid::new_v4());
    let group_id = format!("pane-{}", Uuid::new_v4());
    let initial_sql = match config.engine {
        DbEngine::Postgres => {
            "SELECT current_database() AS database, current_user AS user, version();\n".to_string()
        }
        DbEngine::Mssql => {
            "SELECT DB_NAME() AS [database], SYSTEM_USER AS [user], @@VERSION AS [version];\n"
                .to_string()
        }
    };
    let tab = SqlTab {
        id: tab_id.clone(),
        name: "Query1.sql".into(),
        sql: initial_sql.clone(),
        locked: false,
        pinned: false,
        file_path: None,
        results: Default::default(),
        connection_id: None,
        query_database: None,
        workspace_id: Some(ws_id.clone()),
        database: Some(config.database.clone()),
    };
    let layout = SqlLayout {
        groups: vec![SqlPaneGroup {
            id: group_id.clone(),
            tab_ids: vec![tab_id.clone()],
            active_tab_id: tab_id.clone(),
            results: Default::default(),
        }],
        active_group_id: group_id,
        split_ratio: None,
    };
    WorkspaceDefinition {
        id: ws_id,
        name,
        summary: format!(
            "{} · {}:{}/{}",
            config.engine.label(),
            config.host,
            config.port,
            config.database
        ),
        source: WorkspaceSource {
            kind: config.engine,
            config: config.clone(),
            session_id: None,
            server_version: None,
            available_databases: vec![config.database.clone()],
            database_sessions: HashMap::new(),
            color: color.or_else(|| Some("#3b82f6".into())),
        },
        active_table_id: String::new(),
        open_table_ids: Vec::new(),
        pinned_table_ids: Vec::new(),
        sql: initial_sql,
        sql_tabs: vec![tab],
        active_sql_tab_id: Some(tab_id),
        sql_layout: Some(layout),
        sql_snippets: Vec::new(),
        schema: Default::default(),
        database_schemas: HashMap::new(),
        updated_at: chrono::Utc::now().to_rfc3339(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dbforge_snippets_respect_existing_custom_abbreviations() {
        let mut prefs = AppPreferences::default();
        prefs
            .global_snippets
            .retain(|snippet| snippet.prefix == "ssf");
        prefs.global_snippets[0].body = "SELECT 1;".into();
        prefs.dbforge_snippets_seeded = false;
        upgrade_dbforge_snippets(&mut prefs);

        assert_eq!(prefs.global_snippets[0].body, "SELECT 1;");
        assert!(
            prefs
                .global_snippets
                .iter()
                .any(|snippet| snippet.prefix == "addcolumn")
        );
        assert!(prefs.dbforge_snippets_seeded);
    }

    #[test]
    fn merging_workspace_snippets_keeps_conflicting_bodies_and_can_be_retried() {
        let mut shared = default_sql_snippets();
        let mut legacy = shared[0].clone();
        legacy.prefix.make_ascii_uppercase();
        merge_snippet(&mut shared, &legacy);
        let original_count = shared.len();

        legacy.body = "SELECT 1;".into();
        merge_snippet(&mut shared, &legacy);
        merge_snippet(&mut shared, &legacy);
        assert_eq!(shared.len(), original_count + 1);
        let migrated = shared.last().unwrap();
        assert_eq!(migrated.prefix, "SSF_2");
        assert_eq!(migrated.body, legacy.body);
        assert_ne!(migrated.id, legacy.id);
    }

    #[test]
    fn preferences_load_legacy_result_layout() {
        let parsed: AppPreferences = serde_json::from_str(
            r#"{"darkMode":false,"editorFontSize":14.0,"sidebarWidth":272.0,"resultsHeight":300.0,"resultsStacked":false,"snippetsEnabled":true,"globalSnippets":[]}"#,
        )
        .unwrap();
        assert_eq!(parsed.results_height, 300.0);
        assert_eq!(parsed.appearance, crate::appearance::Appearance::default());
        let saved = serde_json::to_value(&parsed).unwrap();
        assert!(saved.get("darkMode").is_none());
        assert!(saved.get("appearance").is_none());
    }

    #[test]
    fn only_editor_size_survives_preferences_round_trip() {
        let preferences = AppPreferences {
            appearance: crate::appearance::Appearance {
                code_font: "Menlo".into(),
                ..crate::appearance::ThemeChoice::Dracula.appearance()
            },
            editor_font_size: 17.0,
            ..AppPreferences::default()
        };
        let restored: AppPreferences =
            serde_json::from_slice(&serde_json::to_vec(&preferences).unwrap()).unwrap();
        assert_eq!(restored.appearance, Default::default());
        assert_eq!(restored.editor_font_size, 17.0);
    }

    #[test]
    fn opening_an_external_sql_file_registers_its_contents_before_the_first_edit() {
        let dir = std::env::temp_dir().join(format!("gpui-open-{}", Uuid::new_v4()));
        fs::create_dir(&dir).unwrap();
        let dir = dir.canonicalize().unwrap();
        let file = dir.join("Standalone.SQL");
        fs::write(&file, "SELECT 1;").unwrap();

        let (name, sql) = crate::sql::files::read_sql_file(&file).unwrap();
        let writer = WorkspaceWriter::new(dir.join("workspaces.json"));
        let mut workspace = create_workspace_from_config("QA".into(), RemoteConfig::default(), None);
        let path = file.to_str().unwrap().to_owned();
        writer
            .0
            .send(WorkspaceWrite::OpenFile {
                path: path.clone(),
                sql,
            })
            .unwrap();
        workspace.sql_tabs[0].name = name;
        workspace.sql_tabs[0].file_path = Some(path);
        workspace.sql_tabs[0].sql = "SELECT 2;".into();
        writer.save(PersistedWorkspaces {
            active_workspace_id: Some(workspace.id.clone()),
            workspaces: vec![workspace],
        });
        writer.flush().unwrap();
        assert_eq!(fs::read_to_string(file).unwrap(), "SELECT 2;");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn background_writer_keeps_latest_sql_and_removes_live_sessions() {
        let path = std::env::temp_dir().join(format!("gpui-save-{}.json", Uuid::new_v4()));
        let writer = WorkspaceWriter::new(path.clone());
        let mut ws = create_workspace_from_config("QA".into(), RemoteConfig::default(), None);
        ws.source.session_id = Some("live-session".into());
        ws.source
            .database_sessions
            .insert("qa".into(), "live-context".into());
        for sql in ["SELECT 1;", "SELECT 'Tiếng Việt 😀';"] {
            ws.sql_tabs[0].sql = sql.into();
            writer.save(PersistedWorkspaces {
                workspaces: vec![ws.clone()],
                active_workspace_id: Some(ws.id.clone()),
            });
        }
        writer.flush().unwrap();
        let saved: PersistedWorkspaces = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(
            saved.workspaces[0].sql_tabs[0].sql,
            "SELECT 'Tiếng Việt 😀';"
        );
        assert_eq!(saved.active_workspace_id.as_deref(), Some(ws.id.as_str()));
        assert!(saved.workspaces[0].source.session_id.is_none());
        assert!(saved.workspaces[0].source.database_sessions.is_empty());
        fs::remove_file(path).unwrap();
    }
}
