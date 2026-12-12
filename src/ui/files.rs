//! SQL folder browsing and filesystem operations.

use super::*;

impl MaxLearningApp {
    pub(super) fn open_sql_folder_name_dialog(
        &mut self,
        action: SqlFolderNameAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let name = match &action {
            SqlFolderNameAction::CreateFolder { .. } => String::new(),
            SqlFolderNameAction::Rename { relative, .. } => relative
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default(),
        };
        let input = cx.new(|cx| InputState::new(window, cx).default_value(name));
        self.sql_folder_name_dialog = Some((action, input.clone()));
        window.defer(cx, move |window, cx| {
            input.update(cx, |input, cx| input.focus(window, cx));
        });
        cx.notify();
    }

    pub(super) fn save_sql_folder_entry_name(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((action, input)) = &self.sql_folder_name_dialog else {
            return;
        };
        let name = input.read(cx).value().to_string();
        let result = match action {
            SqlFolderNameAction::CreateFolder { parent } => {
                let parent = parent.clone();
                self.create_sql_subfolder(&parent, &name)
            }
            SqlFolderNameAction::Rename {
                relative,
                directory,
            } => {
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

    pub(super) fn create_sql_subfolder(
        &self,
        parent: &std::path::Path,
        name: &str,
    ) -> Result<(), String> {
        let name = validated_folder_name(name)?;
        let parent = if parent.as_os_str().is_empty() {
            sql_folder()?.ok_or("Choose a SQL folder first.")?
        } else {
            managed_entry_path(parent)?
        };
        std::fs::create_dir(parent.join(name)).map_err(|error| error.to_string())
    }

    pub(super) fn rename_sql_folder_entry(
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

    pub(super) fn move_sql_folder_file(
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
            let destination =
                target_folder.join(source.file_name().ok_or("Invalid SQL file name.")?);
            Ok::<_, String>((source, destination))
        })();
        let (source, destination) = match resolve {
            Ok(paths) => paths,
            Err(error) => {
                self.set_notification(error, cx);
                return;
            }
        };
        if source == destination {
            return;
        }
        let bound = self
            .workspaces
            .iter()
            .flat_map(|ws| &ws.sql_tabs)
            .any(|tab| {
                tab.file_path
                    .as_deref()
                    .is_some_and(|path| std::path::Path::new(path) == source)
            });
        if bound {
            self.persist_workspaces();
        }
        self.sql_file_move_pending = true;
        let origin = relative
            .parent()
            .unwrap_or(std::path::Path::new(""))
            .to_owned();
        let folder = folder.to_owned();
        let root = self.sql_folder_path.clone();
        cx.spawn(async move |app, cx| {
            let result = spawn_tokio(async move {
                if bound {
                    crate::storage::flush_workspaces()?;
                }
                move_query_file(&source, &destination)?;
                Ok::<_, String>((source, destination))
            })
            .await
            .unwrap_or_else(|error| Err(error.to_string()));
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
        })
        .detach();
        cx.notify();
    }

    pub(super) fn delete_sql_folder_entry(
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
        let removed: HashSet<_> = self
            .workspaces
            .iter_mut()
            .flat_map(|workspace| Self::remove_deleted_file_tabs(workspace, &path))
            .collect();
        for id in &removed {
            self.sql_diagnostic_tasks.remove(id);
            self.sql_editors.remove(id);
            self.sql_editor_subscriptions.remove(id);
        }
        // Closed-tab history must not reopen deleted files or recreate them on save.
        self.closed_sql_tabs.retain(|closed| {
            !closed
                .tab
                .file_path
                .as_deref()
                .is_some_and(|file| std::path::Path::new(file).starts_with(&path))
        });
        self.prune_sql_results();
        self.persist_workspaces();
        self.reload_sql_folder_entries(cx);
        Ok(())
    }

    pub(super) fn remove_deleted_file_tabs(
        workspace: &mut WorkspaceDefinition,
        path: &std::path::Path,
    ) -> Vec<String> {
        let mut removed = Vec::new();
        workspace.sql_tabs.retain(|tab| {
            let deleted = tab
                .file_path
                .as_deref()
                .is_some_and(|file| std::path::Path::new(file).starts_with(path));
            if deleted {
                removed.push(tab.id.clone());
            }
            !deleted
        });
        if removed.is_empty() {
            return removed;
        }
        let remaining: HashSet<_> = workspace
            .sql_tabs
            .iter()
            .map(|tab| tab.id.as_str())
            .collect();
        if let Some(layout) = &mut workspace.sql_layout {
            for group in &mut layout.groups {
                group.tab_ids.retain(|id| remaining.contains(id.as_str()));
                if !group.tab_ids.contains(&group.active_tab_id) {
                    group.active_tab_id = group.tab_ids.first().cloned().unwrap_or_default();
                }
            }
            layout.remove_empty_panes();
        }
        if workspace
            .active_sql_tab_id
            .as_deref()
            .is_none_or(|id| !remaining.contains(id))
        {
            workspace.active_sql_tab_id = workspace
                .sql_layout
                .as_ref()
                .and_then(|layout| layout.active_pane())
                .map(|group| group.active_tab_id.clone())
                .or_else(|| workspace.sql_tabs.first().map(|tab| tab.id.clone()));
        }
        removed
    }

    pub(super) fn rebind_sql_folder_tabs(
        &mut self,
        source: &std::path::Path,
        destination: Option<&std::path::Path>,
        rename_tab: bool,
    ) {
        let mut changed = false;
        for tab in self.workspaces.iter_mut().flat_map(|ws| &mut ws.sql_tabs) {
            let Some(relative) = tab
                .file_path
                .as_deref()
                .and_then(|path| std::path::Path::new(path).strip_prefix(source).ok())
            else {
                continue;
            };
            changed = true;
            tab.file_path = destination.and_then(|path| {
                let path = if relative.as_os_str().is_empty() {
                    path.to_owned()
                } else {
                    path.join(relative)
                };
                path.to_str().map(str::to_owned)
            });
            if rename_tab
                && let Some(name) = destination
                    .and_then(|path| path.file_name())
                    .and_then(|name| name.to_str())
            {
                tab.name = name.to_owned();
            }
        }
        if changed {
            self.persist_workspaces();
        }
    }

    pub fn choose_and_load_sql_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.choosing_sql_path {
            return;
        }
        self.choosing_sql_path = true;
        let picker = sql_folder_picker(window);
        cx.spawn_in(window, async move |this, cx| {
            let selection = picker
                .pick_folder()
                .await
                .map(|folder| save_sql_folder(folder.path()))
                .transpose();
            let _ = this.update_in(cx, |this, window, cx| {
                this.choosing_sql_path = false;
                match selection {
                    Ok(Some(folder)) => this.load_sql_folder(folder, window, cx),
                    Ok(None) => cx.notify(),
                    Err(error) => this.set_notification(error, cx),
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn load_sql_folder(&mut self, folder: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        self.sql_folder_path = Some(folder);
        self.sql_folder_relative.clear();
        self.expanded_sql_folders.clear();
        self.sql_folder_entries.clear();
        self.sql_folder_search.update(cx, |input, cx| {
            input.set_value("", window, cx);
            input.focus(window, cx);
        });
        self.explorer_show_sql_files = true;
        self.explorer_open = true;
        self.connection_info_open = false;
        self.reload_sql_folder_entries(cx);
    }

    #[cfg(target_os = "macos")]
    pub(super) fn choose_sql_path(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.choosing_sql_path {
            return;
        }
        self.choosing_sql_path = true;
        let picker = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: true,
            multiple: false,
            prompt: Some("Open".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let selection = picker
                .await
                .map_err(|error| error.to_string())
                .and_then(|result| result.map_err(|error| error.to_string()))
                .map(|paths| paths.and_then(|paths| paths.into_iter().next()));
            let _ = this.update_in(cx, |this, window, cx| {
                this.choosing_sql_path = false;
                match selection {
                    Ok(Some(path)) if path.is_dir() => match save_sql_folder(&path) {
                        Ok(folder) => this.load_sql_folder(folder, window, cx),
                        Err(error) => this.set_notification(error, cx),
                    },
                    Ok(Some(path)) => match path.canonicalize() {
                        Ok(path) => this.open_sql_file(&path, window, cx),
                        Err(error) => this.set_notification(error.to_string(), cx),
                    },
                    Ok(None) => {}
                    Err(error) => this.set_notification(error, cx),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn choose_sql_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.choosing_sql_path {
            return;
        }
        self.choosing_sql_path = true;
        let mut picker = rfd::AsyncFileDialog::new()
            .set_parent(window)
            .set_title("Open SQL File")
            .add_filter("SQL files", &["sql", "SQL"]);
        if let Some(directory) = self
            .active_results_tab()
            .and_then(|(_, tab)| tab.file_path.as_deref())
            .and_then(|path| std::path::Path::new(path).parent())
            .or(self.sql_folder_path.as_deref())
        {
            picker = picker.set_directory(directory);
        }
        cx.spawn_in(window, async move |this, cx| {
            let selected = picker.pick_file().await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.choosing_sql_path = false;
                if let Some(file) = selected {
                    match file.path().canonicalize() {
                        Ok(path) => this.open_sql_file(&path, window, cx),
                        Err(error) => this.set_notification(error.to_string(), cx),
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn close_sql_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.sql_folder_path.is_none() || self.choosing_sql_path {
            return;
        }
        if let Err(error) = clear_sql_folder() {
            self.set_notification(error, cx);
            return;
        }
        self.sql_folder_path = None;
        self.sql_folder_relative.clear();
        self.expanded_sql_folders.clear();
        self.sql_folder_entries.clear();
        self.sql_folder_search
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.focus_active_sql_editor(window, cx);
        cx.notify();
    }

    pub(super) fn refresh_sql_folder_branch(&mut self, folder: &std::path::Path) {
        match list_sql_folder(folder.to_owned()) {
            Ok(entries) => {
                self.sql_folder_entries.insert(folder.to_owned(), entries);
            }
            Err(_) => {
                self.sql_folder_entries.remove(folder);
            }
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
            self.expanded_sql_folders
                .retain(|folder| self.sql_folder_entries.contains_key(folder));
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
        match managed_entry_path(&path) {
            Ok(path) => self.open_sql_file(&path, window, cx),
            Err(error) => self.set_notification(error, cx),
        }
    }

    fn open_sql_file(
        &mut self,
        path: &std::path::Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(file) = path.to_str() else {
            self.set_notification("Invalid SQL file path.".into(), cx);
            return;
        };
        if self.activate_open_sql_file(file, window, cx) {
            return;
        }
        // A previously closed tab may still have a write queued.
        let (name, sql) =
            match crate::storage::flush_workspaces().and_then(|()| read_sql_file(path)) {
                Ok(opened) => opened,
                Err(error) => {
                    self.set_notification(error, cx);
                    return;
                }
            };
        let workspace_id = if let Some(workspace) = self.active_workspace() {
            workspace.id.clone()
        } else {
            let mut workspace =
                create_workspace_from_config("Local SQL".into(), RemoteConfig::default(), None);
            workspace.sql.clear();
            workspace.sql_tabs.clear();
            workspace.active_sql_tab_id = None;
            workspace.sql_layout = None;
            let id = workspace.id.clone();
            self.workspaces.push(workspace);
            id
        };
        self.closed_sql_tabs
            .retain(|closed| closed.tab.file_path.as_deref() != Some(file));
        crate::storage::register_open_sql_file(file, &sql);
        self.open_sql_tab_with_content(&workspace_id, name, sql, file.to_owned(), window, cx);
        self.focus_active_sql_editor(window, cx);
    }

    pub(super) fn activate_open_sql_file(
        &mut self,
        file: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some((owner, group, tab)) = self.workspaces.iter().find_map(|ws| {
            let tab = ws
                .sql_tabs
                .iter()
                .find(|tab| tab.file_path.as_deref() == Some(file))?;
            let group = ws.sql_layout.as_ref().and_then(|layout| {
                layout
                    .groups
                    .iter()
                    .find(|group| group.tab_ids.contains(&tab.id))
            });
            Some((
                ws.id.clone(),
                group.map_or("pane-default", |group| &group.id).to_owned(),
                tab.id.clone(),
            ))
        }) else {
            return false;
        };
        self.active_workspace_id = Some(owner);
        self.activate_sql_tab(&group, &tab, cx);
        self.focus_active_sql_editor(window, cx);
        true
    }
}
