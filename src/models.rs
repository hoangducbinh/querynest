use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::HashMap;

pub const CONNECTION_COLORS: &[(&str, &str)] = &[
    ("Red", "#ef4444"),
    ("Orange", "#f97316"),
    ("Amber", "#f59e0b"),
    ("Green", "#10b981"),
    ("Teal", "#14b8a6"),
    ("Blue", "#3b82f6"),
    ("Purple", "#8b5cf6"),
    ("Pink", "#ec4899"),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DbEngine {
    Postgres,
    Mssql,
}

impl DbEngine {
    pub fn label(&self) -> &'static str {
        match self {
            DbEngine::Postgres => "PostgreSQL",
            DbEngine::Mssql => "SQL Server",
        }
    }

    pub fn default_port(&self) -> u16 {
        match self {
            DbEngine::Postgres => 5432,
            DbEngine::Mssql => 1433,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteConfig {
    pub engine: DbEngine,
    pub host: String,
    pub port: u16,
    pub database: String,
    #[serde(default = "default_auth")]
    pub auth: String,
    pub user: String,
    #[serde(default = "default_ssl_mode")]
    pub ssl_mode: String,
    #[serde(default)]
    pub encrypt: bool,
    #[serde(default = "default_true")]
    pub trust_certificate: bool,
    #[serde(default)]
    pub read_only: bool,
}

fn default_auth() -> String {
    "sql".into()
}

fn default_ssl_mode() -> String {
    "disable".into()
}

fn default_true() -> bool {
    true
}

impl Default for RemoteConfig {
    fn default() -> Self {
        Self {
            engine: DbEngine::Postgres,
            host: "127.0.0.1".into(),
            port: 5432,
            database: "postgres".into(),
            auth: "sql".into(),
            user: "postgres".into(),
            ssl_mode: "disable".into(),
            encrypt: false,
            trust_certificate: true,
            read_only: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceSource {
    pub kind: DbEngine,
    pub config: RemoteConfig,
    #[serde(default)]
    pub session_id: Option<String>,
    #[serde(default)]
    pub server_version: Option<String>,
    #[serde(default)]
    pub available_databases: Vec<String>,
    #[serde(default)]
    pub database_sessions: HashMap<String, String>,
    #[serde(default)]
    pub color: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectionProfile {
    pub id: String,
    pub name: String,
    pub config: RemoteConfig,
    #[serde(default)]
    pub color: Option<String>,
    pub updated_at: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ColumnDefinition {
    pub id: String,
    pub name: String,
    #[serde(rename = "type")]
    pub data_type: String,
    #[serde(default = "default_true")]
    pub nullable: bool,
    #[serde(default)]
    pub default_value: String,
    #[serde(default)]
    pub primary_key: bool,
    #[serde(default)]
    pub generated: bool,
    #[serde(default)]
    pub read_only: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TableDefinition {
    pub id: String,
    #[serde(default)]
    pub schema: Option<String>,
    pub name: String,
    #[serde(default)]
    pub kind: Option<String>,
    #[serde(default)]
    pub columns: Vec<ColumnDefinition>,
    #[serde(default)]
    pub total_rows: Option<usize>,
}

impl TableDefinition {
    pub fn is_view(&self) -> bool {
        matches!(self.kind.as_deref(), Some("v" | "m" | "V"))
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RelationshipDefinition {
    pub id: String,
    pub source_table: String,
    pub source_columns: Vec<String>,
    pub target_table: String,
    pub target_columns: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FunctionDefinition {
    pub id: String,
    #[serde(default)]
    pub schema: Option<String>,
    pub name: String,
    pub kind: String,
    #[serde(default)]
    pub result_type: Option<String>,
    #[serde(default)]
    pub arguments: Option<String>,
    #[serde(default)]
    pub definition: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DatabaseSchema {
    #[serde(default)]
    pub schemas: Vec<String>,
    #[serde(default)]
    pub tables: Vec<TableDefinition>,
    #[serde(default)]
    pub relationships: Vec<RelationshipDefinition>,
    #[serde(default)]
    pub functions: Vec<FunctionDefinition>,
}

impl DatabaseSchema {
    pub fn from_catalog_json(catalog: &Value) -> Self {
        serde_json::from_value(catalog.clone()).unwrap_or_default()
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SqlTab {
    pub id: String,
    pub name: String,
    pub sql: String,
    #[serde(default)]
    pub locked: bool,
    #[serde(default)]
    pub pinned: bool,
    #[serde(default)]
    pub file_path: Option<String>,
    #[serde(default)]
    pub workspace_id: Option<String>,
    #[serde(default)]
    pub database: Option<String>,
    #[serde(default)]
    pub results: SqlTabResults,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connection_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub query_database: Option<String>,
}

impl SqlTab {
    pub(crate) fn target_database<'a>(&'a self, connection_database: &'a str) -> &'a str {
        self.query_database
            .as_deref()
            .or_else(|| {
                if self.connection_id.is_none() {
                    self.database.as_deref()
                } else {
                    None
                }
            })
            .unwrap_or(connection_database)
    }
}

#[cfg(test)]
mod sql_tab_tests {
    #[test]
    fn a_legacy_connection_override_uses_that_servers_default_database() {
        let mut tab: super::SqlTab = serde_json::from_str(
            r#"{"id":"tab","name":"Query","sql":"","database":"dev",
                "connectionId":"prod-connection"}"#,
        )
        .unwrap();
        assert_eq!(tab.target_database("prod"), "prod");
        tab.query_database = Some("reporting".into());
        assert_eq!(tab.target_database("prod"), "reporting");
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SqlPaneGroup {
    pub id: String,
    pub tab_ids: Vec<String>,
    pub active_tab_id: String,
    #[serde(default, skip_serializing)]
    pub results: Option<SqlTabResults>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct SqlTabResults {
    pub open: bool,
    pub height: Option<f32>,
}

impl Default for SqlTabResults {
    fn default() -> Self {
        Self {
            open: true,
            height: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SqlLayout {
    pub groups: Vec<SqlPaneGroup>,
    pub active_group_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub split_ratio: Option<f32>,
}

impl SqlLayout {
    pub(crate) fn active_pane(&self) -> Option<&SqlPaneGroup> {
        self.groups
            .iter()
            .find(|group| group.id == self.active_group_id)
            .or_else(|| self.groups.first())
    }

    pub(crate) fn remove_empty_panes(&mut self) {
        self.groups.retain(|group| !group.tab_ids.is_empty());
        if !self
            .groups
            .iter()
            .any(|group| group.id == self.active_group_id)
        {
            self.active_group_id = self
                .groups
                .first()
                .map(|group| group.id.clone())
                .unwrap_or_default();
        }
    }

    /// Keep the source pane available when splitting its only tab.
    pub(crate) fn split_tab_to_pane(
        &mut self,
        source_id: &str,
        tab_id: &str,
        destination_id: &str,
    ) -> bool {
        let source = self.groups.iter().position(|group| group.id == source_id);
        let empty_source = source.and_then(|index| {
            (self.groups[index].tab_ids.len() == 1).then(|| (index, self.groups[index].clone()))
        });
        if !self.move_tab_between_panes(source_id, tab_id, destination_id, None) {
            return false;
        }
        if let Some((index, mut group)) = empty_source {
            group.tab_ids.clear();
            group.active_tab_id.clear();
            group.results = None;
            self.groups.insert(index.min(self.groups.len()), group);
        }
        true
    }

    pub(crate) fn move_tab_between_panes(
        &mut self,
        source_id: &str,
        tab_id: &str,
        destination_id: &str,
        before_tab: Option<&str>,
    ) -> bool {
        if source_id == destination_id {
            return false;
        }
        let Some(source) = self.groups.iter().position(|group| group.id == source_id) else {
            return false;
        };
        let Some(destination) = self
            .groups
            .iter()
            .position(|group| group.id == destination_id)
        else {
            return false;
        };
        let Some(from) = self.groups[source]
            .tab_ids
            .iter()
            .position(|id| id == tab_id)
        else {
            return false;
        };
        let destination_tabs = &self.groups[destination].tab_ids;
        if destination_tabs.iter().any(|id| id == tab_id) {
            return false;
        }
        let to = match before_tab {
            Some(id) => {
                let Some(index) = destination_tabs.iter().position(|tab| tab == id) else {
                    return false;
                };
                index
            }
            None => destination_tabs.len(),
        };

        let source = &mut self.groups[source];
        let tab = source.tab_ids.remove(from);
        if source.active_tab_id == tab {
            source.active_tab_id = source
                .tab_ids
                .get(from)
                .or_else(|| source.tab_ids.last())
                .cloned()
                .unwrap_or_default();
        }

        let destination = &mut self.groups[destination];
        destination.active_tab_id = tab.clone();
        destination.tab_ids.insert(to, tab);
        self.active_group_id = destination_id.to_owned();
        self.remove_empty_panes();
        true
    }
}

#[cfg(test)]
mod sql_layout_tests {
    use super::{SqlLayout, SqlPaneGroup};

    #[test]
    fn splitting_only_tab_keeps_two_panes_without_creating_tabs() {
        let mut layout = SqlLayout {
            groups: vec![
                SqlPaneGroup {
                    id: "left".into(),
                    tab_ids: vec!["query".into()],
                    active_tab_id: "query".into(),
                    results: None,
                },
                SqlPaneGroup {
                    id: "right".into(),
                    tab_ids: vec![],
                    active_tab_id: String::new(),
                    results: None,
                },
            ],
            active_group_id: "left".into(),
            split_ratio: None,
        };
        assert!(layout.split_tab_to_pane("left", "query", "right"));
        assert_eq!(layout.groups.len(), 2);
        assert!(layout.groups[0].tab_ids.is_empty());
        assert_eq!(layout.groups[1].tab_ids, ["query"]);
        assert_eq!(layout.groups[1].active_tab_id, "query");
        assert_eq!(layout.active_group_id, "right");
    }

    #[test]
    fn moving_tabs_between_panes_preserves_order_and_closes_empty_panes() {
        let mut layout = SqlLayout {
            groups: vec![
                SqlPaneGroup {
                    id: "left".into(),
                    tab_ids: vec!["a".into(), "b".into()],
                    active_tab_id: "a".into(),
                    results: Default::default(),
                },
                SqlPaneGroup {
                    id: "right".into(),
                    tab_ids: vec!["c".into()],
                    active_tab_id: "c".into(),
                    results: Default::default(),
                },
            ],
            active_group_id: "left".into(),
            split_ratio: None,
        };

        assert!(!layout.move_tab_between_panes("left", "a", "right", Some("missing")));
        assert_eq!(layout.groups[0].tab_ids, ["a", "b"]);
        assert!(layout.move_tab_between_panes("left", "a", "right", Some("c")));
        assert_eq!(layout.groups[0].active_tab_id, "b");
        assert_eq!(layout.groups[1].tab_ids, ["a", "c"]);

        assert!(layout.move_tab_between_panes("left", "b", "right", None));
        assert_eq!(layout.groups.len(), 1);
        assert_eq!(layout.groups[0].tab_ids, ["a", "c", "b"]);
        assert_eq!(layout.groups[0].active_tab_id, "b");
        assert_eq!(layout.active_group_id, "right");

        assert!(!layout.move_tab_between_panes("right", "b", "left", None));
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SqlSnippet {
    pub id: String,
    pub prefix: String,
    pub label: String,
    pub description: String,
    pub body: String,
}

const LEGACY_TABLE_PREVIEW_SQL: &str = "SELECT *\nFROM table_name\nLIMIT 50;";

impl SqlSnippet {
    pub(crate) fn upgrade_dbforge_abbreviation(&mut self) {
        if self.id == "select-basic"
            && self.prefix.eq_ignore_ascii_case("ssf")
            && self.body == LEGACY_TABLE_PREVIEW_SQL
        {
            self.body = "SELECT * FROM ".into();
            self.description = "Start a SELECT query".into();
        }
    }

    pub(crate) fn body_for_engine(&self, engine: DbEngine) -> &str {
        if engine == DbEngine::Mssql
            && (self.id == "select-basic" || self.id.starts_with("select-basic-"))
            && self.body == LEGACY_TABLE_PREVIEW_SQL
        {
            "SELECT TOP (50) *\nFROM table_name;"
        } else {
            &self.body
        }
    }
}

pub fn default_sql_snippets() -> Vec<SqlSnippet> {
    vec![
        SqlSnippet {
            id: "select-basic".into(),
            prefix: "ssf".into(),
            label: "SELECT * FROM".into(),
            description: "Start a SELECT query".into(),
            body: "SELECT * FROM ".into(),
        },
        SqlSnippet {
            id: "add-column".into(),
            prefix: "addcolumn".into(),
            label: "ALTER TABLE ADD".into(),
            description: "Add a column to a table".into(),
            body: "ALTER TABLE table_name\nADD column_name varchar(100);".into(),
        },
        SqlSnippet {
            id: "select-where".into(),
            prefix: "sfw".into(),
            label: "SELECT ... WHERE".into(),
            description: "Filtered query".into(),
            body: "SELECT column_name\nFROM table_name\nWHERE condition;".into(),
        },
        SqlSnippet {
            id: "select-group".into(),
            prefix: "sfg".into(),
            label: "GROUP BY count".into(),
            description: "Aggregate rows by column".into(),
            body: "SELECT column_name, COUNT(*) AS total\nFROM table_name\nGROUP BY column_name\nORDER BY total DESC;".into(),
        },
        SqlSnippet {
            id: "select-join".into(),
            prefix: "sij".into(),
            label: "INNER JOIN".into(),
            description: "Join two related tables".into(),
            body: "SELECT a.*\nFROM first_table a\nINNER JOIN second_table b ON b.first_id = a.id;".into(),
        },
        SqlSnippet {
            id: "cte".into(),
            prefix: "cte".into(),
            label: "WITH CTE".into(),
            description: "Common table expression".into(),
            body: "WITH summary AS (\n  SELECT *\n  FROM table_name\n)\nSELECT *\nFROM summary;".into(),
        },
        SqlSnippet {
            id: "insert".into(),
            prefix: "ins".into(),
            label: "INSERT INTO".into(),
            description: "Insert a new record".into(),
            body: "INSERT INTO table_name (column_name)\nVALUES ('value');".into(),
        },
        SqlSnippet {
            id: "update".into(),
            prefix: "upd".into(),
            label: "UPDATE ... WHERE".into(),
            description: "Update matching rows".into(),
            body: "UPDATE table_name\nSET column_name = 'value'\nWHERE id = 1;".into(),
        },
        SqlSnippet {
            id: "delete".into(),
            prefix: "del".into(),
            label: "DELETE ... WHERE".into(),
            description: "Delete matching rows".into(),
            body: "DELETE FROM table_name\nWHERE id = 1;".into(),
        },
    ]
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SqlResultSet {
    pub columns: Vec<String>,
    #[serde(default)]
    pub column_types: Vec<String>,
    pub rows: Vec<Map<String, Value>>,
    #[serde(default)]
    pub affected_rows: u64,
    #[serde(default)]
    pub truncated: bool,
    #[serde(default)]
    pub sql: Option<String>,
    #[serde(default)]
    pub table_id: Option<String>,
    #[serde(default)]
    pub table_name: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SqlExecutionResult {
    pub columns: Vec<String>,
    pub column_types: Vec<String>,
    pub rows: Vec<Map<String, Value>>,
    pub message: String,
    pub messages: Vec<String>,
    pub result_sets: Vec<SqlResultSet>,
    pub is_error: bool,
    pub duration_ms: u128,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceDefinition {
    pub id: String,
    pub name: String,
    pub summary: String,
    pub source: WorkspaceSource,
    pub active_table_id: String,
    #[serde(default)]
    pub open_table_ids: Vec<String>,
    #[serde(default)]
    pub pinned_table_ids: Vec<String>,
    pub sql: String,
    #[serde(default)]
    pub sql_tabs: Vec<SqlTab>,
    #[serde(default)]
    pub active_sql_tab_id: Option<String>,
    #[serde(default)]
    pub sql_layout: Option<SqlLayout>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sql_snippets: Vec<SqlSnippet>,
    pub schema: DatabaseSchema,
    #[serde(default)]
    pub database_schemas: HashMap<String, DatabaseSchema>,
    pub updated_at: String,
}

impl WorkspaceDefinition {
    pub fn is_connected(&self) -> bool {
        self.source.session_id.is_some()
    }
}
