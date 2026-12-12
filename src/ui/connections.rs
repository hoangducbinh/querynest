//! Connection dialogs, profiles, and catalog lifecycle.

use super::*;

impl MaxLearningApp {
    pub(super) fn open_active_connection_settings(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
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
            None => self.open_new_connection_dialog(
                ConnectionDialogTarget::ConnectWorkspace,
                window,
                cx,
            ),
        }
    }

    pub(super) fn open_reconnect_dialog(
        &mut self,
        workspace_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_edit_workspace_connection_dialog(workspace_id, window, cx);
        self.connection_dialog.keep_active_workspace = true;
        let dialog = &self.connection_dialog;
        if dialog.engine != DbEngine::Mssql || dialog.auth != "windows" {
            dialog
                .password_input
                .update(cx, |input, cx| input.focus(window, cx));
        }
    }

    pub fn open_new_connection_dialog(
        &mut self,
        target: ConnectionDialogTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.connection_dialog = ConnectionDialogState::new(window, cx);
        self.connection_dialog.open = true;
        self.connection_dialog.target = target;
        cx.notify();
    }

    pub fn open_edit_workspace_connection_dialog(
        &mut self,
        workspace_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(ws) = self.workspaces.iter().find(|w| w.id == workspace_id) else {
            return;
        };
        let cfg = ws.source.config.clone();
        self.connection_dialog.sql_tab_target = None;
        self.connection_dialog.keep_active_workspace = false;
        self.connection_dialog.open = true;
        self.connection_dialog.options_open = false;
        self.connection_dialog.target = ConnectionDialogTarget::EditWorkspace;
        self.connection_dialog.editing_workspace_id = Some(ws.id.clone());
        self.connection_dialog.editing_profile_id = None;
        self.connection_dialog.engine = cfg.engine;
        self.connection_dialog.auth = cfg.auth;
        self.connection_dialog.ssl_mode = cfg.ssl_mode;
        self.connection_dialog.encrypt = cfg.encrypt;
        self.connection_dialog.trust_certificate = cfg.trust_certificate;
        self.connection_dialog.read_only = cfg.read_only;
        self.connection_dialog.color = ws.source.color.clone();
        self.connection_dialog.error = None;
        self.connection_dialog.notice = None;

        self.connection_dialog
            .name_input
            .update(cx, |i, cx| i.set_value(ws.name.clone(), window, cx));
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

    pub(super) fn read_dialog_remote_config(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Option<(String, RemoteConfig, String)> {
        let dlg = &self.connection_dialog;
        let name = dlg.name_input.read(cx).value().trim().to_string();
        let host = dlg.host_input.read(cx).value().trim().to_string();
        let port_text = dlg.port_input.read(cx).value();
        let Some(port) = connection_port(&port_text, dlg.engine) else {
            self.connection_dialog.notice = None;
            self.connection_dialog.error = Some("Enter a port between 1 and 65535.".into());
            cx.notify();
            return None;
        };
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
        Some((fallback_name, cfg, password))
    }

    pub(super) fn dismiss_connection_dialog(&mut self, cx: &mut Context<Self>) {
        if !self.connection_dialog.busy && !self.connection_dialog.testing {
            self.connection_dialog.open = false;
            cx.notify();
        }
    }

    pub fn test_dialog_connection(&mut self, cx: &mut Context<Self>) {
        if self.connection_dialog.testing || self.connection_dialog.busy {
            return;
        }
        let Some((_name, cfg, password)) = self.read_dialog_remote_config(cx) else {
            return;
        };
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
        let Some((name, cfg, password)) = self.read_dialog_remote_config(cx) else {
            return;
        };
        let color = self.connection_dialog.color.clone();
        let target = self.connection_dialog.target;
        let editing_ws_id = Self::connection_workspace_id(
            &self.workspaces,
            self.connection_dialog.editing_workspace_id.as_deref(),
            &cfg,
        );
        let sql_tab_target = self.connection_dialog.sql_tab_target.clone();
        let keep_query_workspace = self.connection_dialog.keep_active_workspace
            || self.active_results_tab().is_some_and(|(owner, tab)| {
                tab.connection_id.as_ref() == editing_ws_id.as_ref()
                    && editing_ws_id.as_ref().is_some_and(|id| id != &owner.id)
            });
        let editing_prof_id = self.connection_dialog.editing_profile_id.clone();

        if matches!(target, ConnectionDialogTarget::SaveProfileOnly) {
            let mut profiles = self.saved_connections.clone();
            if let Some(pid) = editing_prof_id {
                if let Some(p) = profiles.iter_mut().find(|p| p.id == pid) {
                    p.name = name;
                    p.config = cfg;
                    p.color = color;
                    p.updated_at = chrono::Utc::now().to_rfc3339();
                }
            } else {
                profiles.push(ConnectionProfile {
                    id: format!("conn-{}", Uuid::new_v4()),
                    name,
                    config: cfg,
                    color,
                    updated_at: chrono::Utc::now().to_rfc3339(),
                });
            }
            if let Err(error) = save_connections(&profiles) {
                self.connection_dialog.notice = None;
                self.connection_dialog.error = Some(format!("Could not save connection: {error}"));
                cx.notify();
                return;
            }
            self.saved_connections = profiles;
            self.connection_dialog.open = false;
            cx.notify();
            return;
        }

        if let Some(ws) = editing_ws_id
            .as_ref()
            .and_then(|id| self.workspaces.iter().find(|ws| &ws.id == id))
            && self.running_sql_targets.values().any(|(engine, session)| {
                *engine == ws.source.kind
                    && (ws.source.session_id.as_ref() == Some(session)
                        || ws.source.database_sessions.values().any(|id| id == session))
            })
        {
            self.connection_dialog.error =
                Some("Stop the running query before reconnecting this server.".into());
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
                                let (engine, previous_sessions) =
                                    Self::replace_workspace_connection(ws, source, schema);
                                for id in previous_sessions {
                                    this.disconnect_sql_session(engine, id);
                                }
                            }
                            edit_id
                        } else {
                            let mut ws = create_workspace_from_config(
                                name,
                                cfg.clone(),
                                source.color.clone(),
                            );
                            Self::replace_workspace_connection(&mut ws, source, schema);
                            let id = ws.id.clone();
                            this.workspaces.push(ws);
                            id
                        };
                        if let Some(tab) = sql_tab_target {
                            this.set_sql_tab_connection(
                                &tab.workspace_id,
                                &tab.group_id,
                                &tab.tab_id,
                                &ws_id,
                                None,
                                cx,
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
            ConfirmAction::DeleteSqlFolderEntry {
                relative,
                directory,
            } => {
                if let Err(error) = self.delete_sql_folder_entry(&relative, directory, cx) {
                    self.set_notification(error, cx);
                } else {
                    self.focus_active_sql_editor(window, cx);
                }
            }
        }
    }
}

fn connection_port(input: &str, engine: DbEngine) -> Option<u16> {
    match input.trim() {
        "" => Some(engine.default_port()),
        port => port.parse().ok().filter(|&port| port > 0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_blank_ports_use_the_engine_default() {
        assert_eq!(connection_port(" ", DbEngine::Mssql), Some(1433));
        assert_eq!(connection_port("", DbEngine::Postgres), Some(5432));
        assert_eq!(connection_port(" 65535 ", DbEngine::Postgres), Some(65535));
        for invalid in ["0", "-1", "65536", "abc"] {
            assert_eq!(connection_port(invalid, DbEngine::Mssql), None);
        }
    }
}
