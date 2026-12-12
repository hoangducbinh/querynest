//! Query execution, session cleanup, and cancellation.

use super::*;

impl MaxLearningApp {
    pub fn run_active_sql_query(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((ws, tab)) = self.active_results_tab() else {
            self.open_active_connection_settings(window, cx);
            return;
        };
        let ws_id = ws.id.clone();
        let tab_id = tab.id.clone();
        let group_id = ws
            .sql_layout
            .as_ref()
            .and_then(SqlLayout::active_pane)
            .map_or_else(|| "pane-default".into(), |pane| pane.id.clone());
        if self.sql_running_groups.contains(&group_id) {
            return;
        }
        let Some(target) = self.sql_tab_connection(ws, tab) else {
            self.set_notification(
                "The tab's connection was removed. Choose a connection for this tab.".into(),
                cx,
            );
            return;
        };
        let target_id = target.id.clone();
        let database = tab
            .target_database(&target.source.config.database)
            .to_owned();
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
        let cancel_flag = Arc::new(AtomicBool::new(false));
        let done_flag = Arc::new(AtomicBool::new(false));
        self.sql_running_groups.insert(group_id.clone());
        self.sql_running_started
            .insert(group_id.clone(), Instant::now());
        self.running_sql_controls.insert(
            group_id.clone(),
            RunningSqlControl {
                cancel: cancel_flag.clone(),
                done: done_flag.clone(),
            },
        );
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
                    pg_state.clone(),
                    ms_state.clone(),
                    base_session.clone(),
                    database.clone(),
                );
                spawn_tokio(async move {
                    let info = match engine {
                        DbEngine::Postgres => pg_open_database(&pg, base, database)
                            .await
                            .map_err(|e| e.message),
                        DbEngine::Mssql => ms_open_database(&ms, base, database)
                            .await
                            .map_err(|e| e.message),
                    }?;
                    info["sessionId"]
                        .as_str()
                        .filter(|id| !id.is_empty())
                        .map(|id| {
                            (
                                id.to_owned(),
                                Some(DatabaseSchema::from_catalog_json(&info["catalog"])),
                            )
                        })
                        .ok_or_else(|| "Database session unavailable.".to_owned())
                })
                .await
                .unwrap_or_else(|err| Err(err.to_string()))
            };
            let session_id = this
                .update_in(cx, |app, _, cx| {
                    let (session, schema) = match session {
                        Ok(session) => session,
                        Err(error) => {
                            done_flag.store(true, Ordering::SeqCst);
                            app.sql_running_groups.remove(&group_id);
                            app.sql_running_started.remove(&group_id);
                            app.running_sql_controls.remove(&group_id);
                            app.set_notification(format!("Could not open {database}: {error}"), cx);
                            return None;
                        }
                    };
                    let active_connection = app
                        .workspaces
                        .iter_mut()
                        .find(|ws| ws.id == target_id)
                        .filter(|ws| ws.source.session_id.as_ref() == Some(&base_session));
                    let Some(connection) = active_connection else {
                        if opened {
                            app.disconnect_sql_session(engine, session);
                        }
                        done_flag.store(true, Ordering::SeqCst);
                        app.sql_running_groups.remove(&group_id);
                        app.sql_running_started.remove(&group_id);
                        app.running_sql_controls.remove(&group_id);
                        app.set_notification(
                            "The connection changed. Run the query again.".into(),
                            cx,
                        );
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
                    if cancel_flag.load(Ordering::SeqCst) {
                        done_flag.store(true, Ordering::SeqCst);
                        app.sql_running_groups.remove(&group_id);
                        app.sql_running_started.remove(&group_id);
                        app.running_sql_controls.remove(&group_id);
                        app.set_notification("Query stopped.".into(), cx);
                        return None;
                    }
                    if app
                        .running_sql_targets
                        .values()
                        .any(|(kind, sid)| *kind == engine && sid == &session_id)
                    {
                        done_flag.store(true, Ordering::SeqCst);
                        app.sql_running_groups.remove(&group_id);
                        app.sql_running_started.remove(&group_id);
                        app.running_sql_controls.remove(&group_id);
                        app.set_notification(
                            "A query is already running on this database session.".into(),
                            cx,
                        );
                        return None;
                    }
                    app.running_sql_targets
                        .insert(group_id.clone(), (engine, session_id.clone()));
                    cx.notify();
                    Some(session_id)
                })
                .ok()
                .flatten();
            let Some(session_id) = session_id else {
                return;
            };
            let exec_cancel = cancel_flag.clone();
            let exec_done = done_flag.clone();
            let outcome: Result<SqlExecutionResult, String> = spawn_tokio(async move {
                let outcome = async {
                    let mut result_sets = Vec::new();
                    let mut messages = Vec::new();

                    match engine {
                        DbEngine::Postgres => {
                            for (idx, stmt) in statements.iter().enumerate() {
                                if exec_cancel.load(Ordering::SeqCst) {
                                    return Ok(SqlExecutionResult {
                                        columns: Vec::new(),
                                        column_types: Vec::new(),
                                        rows: Vec::new(),
                                        message: "Query stopped.".into(),
                                        messages,
                                        result_sets,
                                        is_error: true,
                                        duration_ms: started.elapsed().as_millis(),
                                    });
                                }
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
                                if exec_cancel.load(Ordering::SeqCst) {
                                    return Ok(SqlExecutionResult {
                                        columns: Vec::new(),
                                        column_types: Vec::new(),
                                        rows: Vec::new(),
                                        message: "Query stopped.".into(),
                                        messages,
                                        result_sets,
                                        is_error: true,
                                        duration_ms: started.elapsed().as_millis(),
                                    });
                                }
                                match ms_query_sets(&ms_state, session_id.clone(), batch.clone())
                                    .await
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
                }
                .await;
                exec_done.store(true, Ordering::SeqCst);
                outcome
            })
            .await
            .unwrap_or_else(|e| Err(e.to_string()));

            let _ = this.update_in(cx, |this, window, cx| {
                done_flag.store(true, Ordering::SeqCst);
                this.sql_running_groups.remove(&group_id);
                this.sql_running_started.remove(&group_id);
                this.running_sql_targets.remove(&group_id);
                this.running_sql_controls.remove(&group_id);
                if let Ok(exec_res) = outcome
                    && this
                        .workspaces
                        .iter()
                        .any(|workspace| workspace.sql_tabs.iter().any(|tab| tab.id == result_key))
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
                                    result_table::ResultTable::new(result, index)
                                        .with_sql_copy(engine, app.clone()),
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
                    if may_alter_schema
                        && this
                            .workspaces
                            .iter()
                            .any(|ws| ws.id == target_id && ws.source.config.database == database)
                    {
                        this.refresh_workspace_catalog(&target_id, cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn disconnect_sql_session(&self, engine: DbEngine, session_id: String) {
        let pg = self.pg_state.clone();
        let ms = self.ms_state.clone();
        spawn_tokio(async move {
            match engine {
                DbEngine::Postgres => {
                    let _ = pg_disconnect(&pg, session_id).await;
                }
                DbEngine::Mssql => {
                    let _ = ms_disconnect(&ms, session_id).await;
                }
            }
        });
    }

    pub(super) fn disconnect_workspace_sessions(
        &mut self,
        workspace_id: &str,
        cx: &mut Context<Self>,
    ) {
        let Some(ws) = self.workspaces.iter_mut().find(|ws| ws.id == workspace_id) else {
            return;
        };
        let engine = ws.source.kind;
        let sessions: HashSet<_> = ws
            .source
            .database_sessions
            .values()
            .chain(ws.source.session_id.iter())
            .cloned()
            .collect();
        if sessions.is_empty() {
            return;
        }
        if self
            .running_sql_targets
            .values()
            .any(|(kind, id)| *kind == engine && sessions.contains(id))
        {
            self.set_notification(
                "Stop the running query before disconnecting this server.".into(),
                cx,
            );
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

    pub(super) fn is_sql_cancelling(&self, group_id: &str) -> bool {
        self.running_sql_controls
            .get(group_id)
            .is_some_and(|control| control.cancel.load(Ordering::SeqCst))
    }

    pub(super) fn cancel_sql_query(&mut self, group_id: &str, cx: &mut Context<Self>) {
        let Some(control) = self.running_sql_controls.get(group_id).cloned() else {
            return;
        };
        control.cancel.store(true, Ordering::SeqCst);

        if let Some((engine, session_id)) = self.running_sql_targets.get(group_id).cloned() {
            let pg_state = self.pg_state.clone();
            let ms_state = self.ms_state.clone();
            let done = control.done;

            spawn_tokio(async move {
                let retry_delays_ms: &[u64] = match engine {
                    DbEngine::Postgres => &[150, 350, 600],
                    DbEngine::Mssql => &[100, 300],
                };
                for attempt in 0..=retry_delays_ms.len() {
                    if done.load(Ordering::SeqCst) {
                        break;
                    }
                    match engine {
                        DbEngine::Postgres => {
                            let _ = pg_cancel(&pg_state, session_id.clone()).await;
                        }
                        DbEngine::Mssql => {
                            let _ = ms_cancel(&ms_state, session_id.clone()).await;
                        }
                    }
                    if let Some(&delay) = retry_delays_ms.get(attempt) {
                        tokio::time::sleep(std::time::Duration::from_millis(delay)).await;
                    }
                }
            });
        }
        self.set_notification("Stopping query...".into(), cx);
    }
}
