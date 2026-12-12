//! SQL tabs, pane layout, and tab result state.

use super::*;

impl MaxLearningApp {
    pub(super) fn active_results_tab(&self) -> Option<(&WorkspaceDefinition, &SqlTab)> {
        let ws = self.active_workspace()?;
        let tab = if let Some(pane) = ws.sql_layout.as_ref().and_then(SqlLayout::active_pane) {
            pane.tab_ids
                .iter()
                .find(|id| **id == pane.active_tab_id)
                .or_else(|| pane.tab_ids.first())
                .and_then(|id| ws.sql_tabs.iter().find(|tab| &tab.id == id))
        } else {
            ws.sql_tabs
                .iter()
                .find(|tab| Some(&tab.id) == ws.active_sql_tab_id.as_ref())
                .or_else(|| ws.sql_tabs.first())
        }?;
        Some((ws, tab))
    }

    pub(super) fn active_results_open(&self) -> bool {
        self.active_results_tab()
            .is_some_and(|(_, tab)| tab.results.open)
    }

    pub(super) fn sql_tab_connection<'a>(
        &'a self,
        workspace: &'a WorkspaceDefinition,
        tab: &SqlTab,
    ) -> Option<&'a WorkspaceDefinition> {
        match tab.connection_id.as_deref() {
            Some(id) => self.workspaces.iter().find(|ws| ws.id == id),
            None => Some(workspace),
        }
    }

    pub(super) fn set_sql_tab_connection(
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
        let Some(tab) = self
            .workspaces
            .iter_mut()
            .find(|ws| ws.id == workspace_id)
            .and_then(|ws| ws.sql_tabs.iter_mut().find(|tab| tab.id == tab_id))
        else {
            return;
        };
        let target = (connection_id != workspace_id).then(|| connection_id.to_owned());
        let database = database
            .unwrap_or_else(|| {
                if tab.connection_id == target {
                    tab.target_database(&default_database)
                } else {
                    &default_database
                }
            })
            .to_owned();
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

    pub(super) fn open_connection_for_sql_tab(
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
            if !self
                .saved_connections
                .iter()
                .any(|profile| profile.id == profile_id)
            {
                return;
            }
            self.open_saved_connection_profile(profile_id, window, cx);
        } else {
            self.open_new_connection_dialog(ConnectionDialogTarget::ConnectWorkspace, window, cx);
        }
        self.connection_dialog.sql_tab_target = Some(tab);
    }

    pub(super) fn toggle_active_results(&mut self, cx: &mut Context<Self>) {
        let Some((ws, tab)) = self.active_results_tab() else {
            return;
        };
        let (workspace_id, tab_id) = (ws.id.clone(), tab.id.clone());
        if let Some(results) = self.tab_results_mut(&workspace_id, &tab_id) {
            results.open = !results.open;
            self.persist_workspaces();
            cx.notify();
        }
    }

    pub(super) fn tab_results_mut(
        &mut self,
        workspace_id: &str,
        tab_id: &str,
    ) -> Option<&mut SqlTabResults> {
        self.workspaces
            .iter_mut()
            .find(|ws| ws.id == workspace_id)?
            .sql_tabs
            .iter_mut()
            .find(|tab| tab.id == tab_id)
            .map(|tab| &mut tab.results)
    }

    pub(super) fn finish_results_resize(&mut self) {
        if let Some(resize) = self.resizing_results.take()
            && self
                .tab_results_mut(&resize.workspace_id, &resize.tab_id)
                .and_then(|results| results.height)
                .is_some_and(|height| height != resize.start_height)
        {
            self.persist_workspaces();
        }
    }

    pub(super) fn prune_sql_results(&mut self) {
        let tabs: HashSet<String> = self
            .workspaces
            .iter()
            .flat_map(|w| w.sql_tabs.iter().map(|t| t.id.clone()))
            .collect();
        self.sql_results.retain(|id, _| tabs.contains(id));
        self.sql_result_tables.retain(|id, _| tabs.contains(id));
        self.sql_result_scrolls.retain(|id, _| tabs.contains(id));
        self.stacked_result_heights
            .retain(|id, _| tabs.contains(id));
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
    pub(super) fn replace_workspace_connection(
        workspace: &mut WorkspaceDefinition,
        source: WorkspaceSource,
        schema: DatabaseSchema,
    ) -> (DbEngine, HashSet<String>) {
        let previous_engine = workspace.source.kind;
        let previous_sessions = workspace
            .source
            .database_sessions
            .values()
            .chain(workspace.source.session_id.iter())
            .cloned()
            .collect();
        if workspace.source.config != source.config {
            workspace.database_schemas.clear();
        }
        if workspace.active_table_id.is_empty()
            && let Some(table) = schema.tables.first()
        {
            workspace.active_table_id = table.id.clone();
            workspace.open_table_ids = vec![table.id.clone()];
        }
        workspace
            .database_schemas
            .insert(source.config.database.clone(), schema.clone());
        workspace.schema = schema;
        workspace.source = source;
        (previous_engine, previous_sessions)
    }

    pub(super) fn connection_workspace_id(
        workspaces: &[WorkspaceDefinition],
        editing_id: Option<&str>,
        config: &RemoteConfig,
    ) -> Option<String> {
        editing_id.map(str::to_owned).or_else(|| {
            workspaces
                .iter()
                .find(|workspace| workspace.source.config == *config)
                .map(|workspace| workspace.id.clone())
        })
    }

    pub(super) fn new_sql_tab_target(
        workspaces: &[WorkspaceDefinition],
        workspace: &WorkspaceDefinition,
        group_id: &str,
    ) -> (Option<String>, String) {
        let active_id = workspace
            .sql_layout
            .as_ref()
            .and_then(|layout| layout.groups.iter().find(|group| group.id == group_id))
            .map(|group| group.active_tab_id.as_str())
            .or(workspace.active_sql_tab_id.as_deref());
        let active = active_id.and_then(|id| workspace.sql_tabs.iter().find(|tab| tab.id == id));
        let connection_id = active.and_then(|tab| tab.connection_id.clone());
        let connection = connection_id
            .as_deref()
            .and_then(|id| workspaces.iter().find(|workspace| workspace.id == id))
            .unwrap_or(workspace);
        let database = active.map_or(connection.source.config.database.as_str(), |tab| {
            tab.target_database(&connection.source.config.database)
        });
        (connection_id, database.to_owned())
    }

    pub(super) fn insert_sql_tab(workspace: &mut WorkspaceDefinition, group_id: &str, tab: SqlTab) {
        let id = tab.id.clone();
        workspace.sql_tabs.push(tab);
        workspace.active_sql_tab_id = Some(id.clone());
        let layout = workspace.sql_layout.get_or_insert_with(|| SqlLayout {
            groups: Vec::new(),
            active_group_id: group_id.to_owned(),
            split_ratio: None,
        });
        if !layout.groups.iter().any(|group| group.id == group_id) {
            layout.groups.push(SqlPaneGroup {
                id: group_id.to_owned(),
                tab_ids: Vec::new(),
                active_tab_id: String::new(),
                results: None,
            });
        }
        layout.active_group_id = group_id.to_owned();
        let group = layout
            .groups
            .iter_mut()
            .find(|group| group.id == group_id)
            .unwrap();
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

    pub(super) fn add_sql_tab_to_group_for_database(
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
        let (connection_id, inherited_database) =
            Self::new_sql_tab_target(&self.workspaces, ws, group_id);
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
                Err(error) => {
                    self.set_notification(format!("Could not create SQL file: {error}"), cx)
                }
            }
        }
        let created_file = file_path.is_some();
        let Some(ws) = self.active_workspace_mut() else {
            return;
        };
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
            .and_then(SqlLayout::active_pane)
            .map(|pane| pane.id.clone())
            .unwrap_or_else(|| "pane-default".into());
        self.add_sql_tab_to_group_for_database(&group_id, None, window, cx);
    }

    pub(super) fn open_sql_tab_with_content(
        &mut self,
        workspace_id: &str,
        title: String,
        sql: String,
        file_path: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.active_workspace_id = Some(workspace_id.to_string());
        let Some(ws) = self.workspaces.iter().find(|w| w.id == workspace_id) else {
            return;
        };
        let group_id = ws
            .sql_layout
            .as_ref()
            .and_then(|layout| layout.active_pane())
            .map_or("pane-default", |group| group.id.as_str())
            .to_owned();
        let (connection_id, db) = Self::new_sql_tab_target(&self.workspaces, ws, &group_id);
        let ws = self
            .workspaces
            .iter_mut()
            .find(|ws| ws.id == workspace_id)
            .unwrap();
        let new_id = format!("sql-{}", Uuid::new_v4());
        let tab = SqlTab {
            id: new_id.clone(),
            name: title,
            sql,
            locked: false,
            pinned: false,
            file_path: Some(file_path),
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

    pub(super) fn open_rename_sql_tab(
        &mut self,
        tab_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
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

    pub(super) fn finish_sql_pane_resize(&mut self) {
        if let Some(resize) = self.resizing_sql_panes.take()
            && self.workspaces.iter().any(|ws| {
                ws.id == resize.workspace_id
                    && ws
                        .sql_layout
                        .as_ref()
                        .and_then(|layout| layout.split_ratio)
                        .is_some_and(|ratio| ratio != resize.start_ratio)
            })
        {
            self.persist_workspaces();
        }
    }

    pub(super) fn save_sql_tab_name(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((workspace_id, tab_id, input)) = &self.rename_sql_tab else {
            return;
        };
        let (workspace_id, tab_id, name) = (
            workspace_id.clone(),
            tab_id.clone(),
            input.read(cx).value().to_string(),
        );
        let (name, _) = match validated_tab_file_name(&name) {
            Ok(name) => name,
            Err(error) => {
                self.set_notification(error, cx);
                return;
            }
        };
        if let Err(error) = self.rename_sql_tab_file(&workspace_id, &tab_id, name, cx) {
            self.set_notification(error, cx);
            return;
        }
        self.dismiss_sql_tab_rename(window, cx);
    }

    pub(super) fn rename_sql_tab_file(
        &mut self,
        workspace_id: &str,
        tab_id: &str,
        name: &str,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let (_, file_name) = validated_tab_file_name(name)?;
        let (workspace_index, tab_index) = self
            .workspaces
            .iter()
            .enumerate()
            .find(|(_, workspace)| workspace.id == workspace_id)
            .and_then(|(workspace_index, workspace)| {
                workspace
                    .sql_tabs
                    .iter()
                    .position(|tab| tab.id == tab_id)
                    .map(|tab_index| (workspace_index, tab_index))
            })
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

    pub(super) fn dismiss_sql_tab_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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

    pub(super) fn duplicate_sql_tab(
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
        let source_stem = source
            .name
            .rsplit_once('.')
            .filter(|(_, ext)| ext.eq_ignore_ascii_case("sql"))
            .map_or(source.name.as_str(), |(stem, _)| stem);
        let stem: String = source_stem
            .chars()
            .filter(char::is_ascii_alphanumeric)
            .take(180)
            .collect();
        let stem = if stem.is_empty() { "Query" } else { &stem };
        let mut title = format!("{stem}Copy.sql");
        let mut number = 2;
        while ws
            .sql_tabs
            .iter()
            .any(|tab| tab.name.eq_ignore_ascii_case(&title))
        {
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

    pub(super) fn move_sql_tab(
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

    pub(super) fn split_sql_tab(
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
        if ws
            .sql_layout
            .as_ref()
            .is_none_or(|layout| layout.groups.is_empty())
        {
            let tab_ids: Vec<_> = ws.sql_tabs.iter().map(|tab| tab.id.clone()).collect();
            if !tab_ids.iter().any(|id| id == tab_id) {
                return;
            }
            ws.sql_layout = Some(SqlLayout {
                groups: vec![SqlPaneGroup {
                    id: source_id.to_owned(),
                    active_tab_id: ws
                        .active_sql_tab_id
                        .clone()
                        .unwrap_or_else(|| tab_id.to_owned()),
                    tab_ids,
                    results: Default::default(),
                }],
                active_group_id: source_id.to_owned(),
                split_ratio: None,
            });
        }
        let Some(layout) = self
            .active_workspace_mut()
            .and_then(|ws| ws.sql_layout.as_mut())
        else {
            return;
        };
        if !layout
            .groups
            .iter()
            .any(|group| group.id == source_id && group.tab_ids.iter().any(|id| id == tab_id))
        {
            return;
        }
        let destination_id =
            if let Some(group) = layout.groups.iter().find(|group| group.id != source_id) {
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
        let Some(ws) = self.active_workspace_mut() else {
            return;
        };
        let Some(layout) = ws.sql_layout.as_mut() else {
            return;
        };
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

    pub(super) fn move_sql_tab_to_pane(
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

    pub(super) fn close_active_sql_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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

    pub(super) fn close_sql_tab(
        &mut self,
        group_id: &str,
        tab_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_sql_tabs(group_id, &[tab_id], window, cx);
    }

    pub(super) fn close_sql_tabs(
        &mut self,
        group_id: &str,
        tab_ids: &[&str],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let active_id = self.active_results_tab().map(|(_, tab)| tab.id.clone());
        if self.pending_sql_save.is_some()
            && self.active_workspace().is_some_and(|ws| {
                ws.sql_tabs
                    .iter()
                    .any(|tab| tab.file_path.is_some() && tab_ids.contains(&tab.id.as_str()))
            })
        {
            self.persist_workspaces();
        }
        let running = self.sql_running_groups.contains(group_id);
        let Some(ws) = self.active_workspace_mut() else {
            return;
        };
        let workspace_id = ws.id.clone();
        let closed: Vec<_> = tab_ids
            .iter()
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
                tab.query_database = Some(
                    tab.target_database(&connection.source.config.database)
                        .to_owned(),
                );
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

    pub(super) fn reopen_closed_sql_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(mut closed) = self.closed_sql_tabs.pop_back() else {
            return;
        };
        if let Some(file) = closed.tab.file_path.as_deref() {
            if self.activate_open_sql_file(file, window, cx) {
                return;
            }
            if !std::path::Path::new(file).is_file() {
                closed.tab.file_path = None;
            }
        }
        let Some(workspace) = self
            .workspaces
            .iter_mut()
            .find(|ws| ws.id == closed.workspace_id)
        else {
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

    pub(super) fn remove_sql_tab(
        ws: &mut WorkspaceDefinition,
        group_id: &str,
        tab_id: &str,
        running: bool,
    ) -> Option<(SqlTab, usize)> {
        let index = ws.sql_tabs.iter().position(|tab| tab.id == tab_id)?;
        if ws.sql_tabs.len() == 1 && ws.sql_tabs[index].file_path.is_none() {
            return None;
        }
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
                group.active_tab_id = group
                    .tab_ids
                    .get(position)
                    .or_else(|| group.tab_ids.last())
                    .cloned()
                    .unwrap_or_default();
            }
            layout.remove_empty_panes();
            next_tab = layout
                .groups
                .iter()
                .find(|group| group.id == layout.active_group_id)
                .map(|group| group.active_tab_id.clone());
        }
        let tab = ws.sql_tabs.remove(index);
        if ws.active_sql_tab_id.as_deref() == Some(tab_id) {
            ws.active_sql_tab_id = next_tab.or_else(|| {
                ws.sql_tabs
                    .get(index)
                    .or_else(|| ws.sql_tabs.last())
                    .map(|tab| tab.id.clone())
            });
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
            let Some(tab_id) = ws.active_sql_tab_id.clone() else {
                return;
            };
            let group_id = ws
                .sql_layout
                .as_ref()
                .and_then(SqlLayout::active_pane)
                .map(|group| group.id.clone())
                .unwrap_or_else(|| "pane-default".into());
            self.split_sql_tab(&group_id, &tab_id, window, cx);
        }
    }
}
