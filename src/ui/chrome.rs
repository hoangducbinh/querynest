use super::task_shortcuts::TaskAction;
use super::theme::WorkspacePalette;
use super::{MaxLearningApp, SqlTabConnectionTarget};
use gpui::{
    Context, InteractiveElement, IntoElement, ParentElement, StatefulInteractiveElement, Styled,
    div, prelude::FluentBuilder, px,
};
use gpui_component::{
    Disableable, Icon, Sizable,
    button::{Button, ButtonVariants},
    menu::{DropdownMenu, PopupMenuItem},
};

pub(super) const TASK_BAR_HEIGHT: f32 = 26.0;
pub(super) const TOOLBAR_HEIGHT: f32 = 34.0;

fn compact_label(text: &str) -> String {
    if text.chars().count() <= 24 {
        text.into()
    } else {
        format!("{}…", text.chars().take(23).collect::<String>())
    }
}

fn icon(path: &'static str) -> Icon {
    Icon::empty().path(path).size(px(12.5))
}

impl MaxLearningApp {
    pub fn render_sql_toolbar(&self, p: WorkspacePalette) -> impl IntoElement {
        let active_tab = self.active_results_tab();
        let ws = match active_tab {
            Some((workspace, tab)) => self.sql_tab_connection(workspace, tab),
            None => self.active_workspace(),
        };
        let database = ws
            .map(|connection| {
                let default = connection.source.config.database.as_str();
                active_tab.map_or(default, |(_, tab)| tab.target_database(default))
            })
            .filter(|db| !db.is_empty());
        let window_title = active_tab.map(|(_, tab)| tab.name.clone());
        let connected = ws.is_some_and(|w| w.is_connected());
        let leading_inset = if cfg!(target_os = "macos") {
            76.0
        } else {
            12.0
        };

        div()
            .id("sql-toolbar")
            .on_click(|event, window, cx| {
                if event.click_count() == 2 {
                    window.zoom_window();
                    cx.stop_propagation();
                }
            })
            .h(px(TOOLBAR_HEIGHT))
            .flex_shrink_0()
            .px(px(12.0))
            .bg(p.header)
            .border_b_1()
            .border_color(p.line)
            .flex()
            .items_center()
            .child(div().flex_1().min_w(px(leading_inset)))
            .child(
                div()
                    .id("title-center")
                    .max_w(px(560.0))
                    .min_w_0()
                    .overflow_hidden()
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(px(6.0))
                    .text_size(px(12.5))
                    .map(|el| match ws {
                        Some(workspace) => el
                            .child(
                                div()
                                    .size(px(6.0))
                                    .flex_shrink_0()
                                    .rounded_full()
                                    .bg(if connected { p.green } else { p.muted }),
                            )
                            .child(
                                div()
                                    .max_w(px(180.0))
                                    .truncate()
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(p.text)
                                    .child(workspace.name.clone()),
                            )
                            .when_some(database, |el, db| {
                                el.child(div().flex_shrink_0().text_color(p.muted).child("·"))
                                    .child(
                                        div()
                                            .max_w(px(180.0))
                                            .truncate()
                                            .text_color(p.secondary)
                                            .child(db.to_owned()),
                                    )
                            })
                            .when_some(window_title, |el, title| {
                                el.child(div().flex_shrink_0().text_color(p.muted).child("—"))
                                    .child(
                                        div()
                                            .max_w(px(180.0))
                                            .truncate()
                                            .font_weight(gpui::FontWeight::MEDIUM)
                                            .text_color(p.text)
                                            .child(title),
                                    )
                            }),
                        None => el.child(
                            div()
                                .truncate()
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(p.secondary)
                                .child(window_title.unwrap_or_else(|| "Max Learning".into())),
                        ),
                    }),
            )
            .child(div().flex_1().min_w(px(leading_inset)))
    }

    pub(super) fn render_connection_info(&self, p: WorkspacePalette) -> impl IntoElement {
        let tab = self.active_results_tab();
        let connection = match tab {
            Some((workspace, tab)) => self.sql_tab_connection(workspace, tab),
            None => self.active_workspace(),
        };
        let panel = div()
            .id("connection-info-panel")
            .w(px(264.0))
            .max_w(gpui::relative(0.36))
            .flex_shrink_0()
            .h_full()
            .overflow_y_scroll()
            .bg(p.sidebar)
            .border_r_1()
            .border_color(p.line)
            .p(px(14.0))
            .flex()
            .flex_col()
            .gap(px(12.0))
            .child(
                div()
                    .text_size(px(14.0))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child("Connection details"),
            );
        let Some(connection) = connection else {
            return panel.child(
                div()
                    .text_color(p.muted)
                    .child("Choose a connection to see its details."),
            );
        };
        let config = &connection.source.config;
        let database = tab.map_or(config.database.as_str(), |(_, tab)| {
            tab.target_database(&config.database)
        });
        let row =
            |label, value: String| {
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .child(
                        div()
                            .text_size(px(11.0))
                            .text_color(p.secondary)
                            .child(label),
                    )
                    .child(div().text_size(px(13.0)).text_color(p.text).child(
                        if value.is_empty() {
                            "—".into()
                        } else {
                            value
                        },
                    ))
            };
        panel
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(3.0))
                    .child(connection.name.clone())
                    .child(
                        div()
                            .text_size(px(12.0))
                            .text_color(if connection.is_connected() {
                                p.green
                            } else {
                                p.muted
                            })
                            .child(if connection.is_connected() {
                                "Connected"
                            } else {
                                "Disconnected"
                            }),
                    ),
            )
            .child(row("Engine", config.engine.label().into()))
            .child(row("Host", config.host.clone()))
            .child(row("Port", config.port.to_string()))
            .child(row("Database", database.into()))
            .child(row("User", config.user.clone()))
            .child(row(
                "Read-only mode",
                if config.read_only { "On" } else { "Off" }.into(),
            ))
            .map(|panel| match config.engine {
                crate::models::DbEngine::Postgres => {
                    panel.child(row("SSL mode", config.ssl_mode.clone()))
                }
                crate::models::DbEngine::Mssql => panel
                    .child(row("Authentication", config.auth.clone()))
                    .child(row(
                        "Request encryption",
                        if config.encrypt { "Yes" } else { "No" }.into(),
                    ))
                    .child(row(
                        "Trust server certificate",
                        if config.trust_certificate {
                            "Yes"
                        } else {
                            "No"
                        }
                        .into(),
                    )),
            })
    }

    pub fn render_task_bar(&self, p: WorkspacePalette, cx: &mut Context<Self>) -> impl IntoElement {
        let workspace = self.active_workspace();
        let active_tab = self.active_results_tab();
        let results_open = self.active_results_open();
        let split = workspace
            .and_then(|ws| ws.sql_layout.as_ref())
            .is_some_and(|layout| layout.groups.len() > 1);

        div()
            .id("workspace-task-bar")
            .h(px(TASK_BAR_HEIGHT))
            .flex_shrink_0()
            .px(px(14.0))
            .bg(p.header)
            .border_t_1()
            .border_color(p.line)
            .flex()
            .items_center()
            .gap(px(4.0))
            .map(|bar| match active_tab {
                Some((workspace, tab)) => bar
                    .child(self.render_tab_connection_picker(workspace, tab, p, cx))
                    .child(self.render_tab_database_picker(workspace, tab, p, cx)),
                None => {
                    bar.child(
                        Button::new("connection")
                            .ghost()
                            .xsmall()
                            .tooltip(self.task_shortcut_tooltip(
                                TaskAction::Connection,
                                "Connection settings",
                            ))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.run_task_action(TaskAction::Connection, window, cx);
                            }))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(5.0))
                                    .text_size(px(12.5))
                                    .text_color(p.secondary)
                                    .child(div().size(px(5.0)).rounded_full().bg(p.muted))
                                    .child("Connect server…"),
                            ),
                    )
                }
            })
            .child(div().flex_1())
            .child({
                use crate::appearance::ThemeChoice;
                let view = cx.weak_entity();
                let current = self.preferences.theme;
                let explorer_open = self.explorer_open;
                let files_open = self.sql_files_open;
                let has_active_tab = active_tab.is_some();
                let connection_info_open = self.connection_info_open;
                let has_workspace = workspace.is_some();
                let can_import = has_workspace && self.excel_import.is_none();
                Button::new("settings")
                    .ghost()
                    .xsmall()
                    .icon(icon("icons/settings.svg"))
                    .tooltip("Settings")
                    .dropdown_menu(move |menu, window, cx| {
                        let explorer = view.clone();
                        let results = view.clone();
                        let files = view.clone();
                        let details = view.clone();
                        let panes = view.clone();
                        let import = view.clone();
                        let settings = view.clone();
                        let view = view.clone();
                        menu.item(
                            PopupMenuItem::new("Object Explorer")
                                .icon(icon("icons/catalog-table.svg"))
                                .checked(explorer_open)
                                .on_click(move |_, _, cx| {
                                    let _ = explorer.update(cx, |app, cx| {
                                        app.explorer_open = !app.explorer_open;
                                        app.connection_info_open = false;
                                        cx.notify();
                                    });
                                }),
                        )
                        .item(
                            PopupMenuItem::new(if results_open {
                                "Hide results"
                            } else {
                                "Show results"
                            })
                            .icon(icon("icons/panel-bottom.svg"))
                            .checked(results_open)
                            .disabled(!has_active_tab)
                            .on_click(move |_, window, cx| {
                                let _ = results.update(cx, |app, cx| {
                                    app.run_task_action(TaskAction::Results, window, cx);
                                });
                            }),
                        )
                        .item(
                            PopupMenuItem::new(if files_open {
                                "Hide SQL Folder"
                            } else {
                                "Open SQL Folder"
                            })
                            .icon(icon("icons/folder-open.svg"))
                            .checked(files_open)
                            .on_click(move |_, window, cx| {
                                let _ = files.update(cx, |app, cx| {
                                    app.run_task_action(TaskAction::Files, window, cx);
                                });
                            }),
                        )
                        .item(
                            PopupMenuItem::new("Connection details")
                                .icon(icon("icons/info.svg"))
                                .checked(connection_info_open)
                                .on_click(move |_, _, cx| {
                                    let _ = details.update(cx, |app, cx| {
                                        app.connection_info_open = !app.connection_info_open;
                                        app.explorer_open = false;
                                        cx.notify();
                                    });
                                }),
                        )
                        .item(
                            PopupMenuItem::new(if split {
                                "Merge SQL panes"
                            } else {
                                "Split SQL editor"
                            })
                            .icon(icon("icons/columns-2.svg"))
                            .checked(split)
                            .disabled(!has_workspace)
                            .on_click(move |_, window, cx| {
                                let _ = panes.update(cx, |app, cx| {
                                    app.run_task_action(TaskAction::Split, window, cx);
                                });
                            }),
                        )
                        .item(
                            PopupMenuItem::new("Import Excel → INSERT / UPDATE SQL")
                                .icon(icon("icons/file-spreadsheet.svg"))
                                .disabled(!can_import)
                                .on_click(move |_, window, cx| {
                                    let import = import.clone();
                                    window.defer(cx, move |window, cx| {
                                        let _ = import.update(cx, |app, cx| {
                                            app.open_excel_import(window, cx);
                                        });
                                    });
                                }),
                        )
                        .separator()
                        .item(PopupMenuItem::new("Input settings").on_click(
                            move |_, window, cx| {
                                let _ = settings.update(cx, |app, cx| {
                                    app.run_task_action(TaskAction::Shortcuts, window, cx)
                                });
                            },
                        ))
                        .submenu(
                            "Theme",
                            window,
                            cx,
                            move |mut menu, _, _| {
                                for (choice, label) in ThemeChoice::OPTIONS {
                                    let view = view.clone();
                                    menu = menu.item(
                                        PopupMenuItem::new(label)
                                            .checked(current == choice)
                                            .on_click(move |_, _, cx| {
                                                let _ = view.update(cx, |app, cx| {
                                                    app.preferences.theme = choice;
                                                    app.preferences.appearance =
                                                        choice.appearance();
                                                    crate::storage::save_preferences(
                                                        &app.preferences,
                                                    );
                                                    super::theme::sync_gpui_theme(
                                                        &app.preferences,
                                                        cx,
                                                    );
                                                    cx.refresh_windows();
                                                });
                                            }),
                                    );
                                }
                                menu
                            },
                        )
                    })
            })
    }

    fn render_tab_connection_picker(
        &self,
        workspace: &crate::models::WorkspaceDefinition,
        tab: &crate::models::SqlTab,
        palette: WorkspacePalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let group_id = workspace
            .sql_layout
            .as_ref()
            .and_then(crate::models::SqlLayout::active_pane)
            .map_or_else(|| "pane-default".into(), |group| group.id.clone());
        let running = self.sql_running_groups.contains(&group_id);
        let target = self.sql_tab_connection(workspace, tab);
        let current_id = target.map(|ws| ws.id.clone());
        let current_connected = target.is_some_and(|ws| ws.is_connected());
        let choices: Vec<_> = self
            .workspaces
            .iter()
            .filter(|ws| ws.is_connected())
            .map(|ws| (ws.id.clone(), ws.name.clone()))
            .collect();
        let saved: Vec<_> = self
            .saved_connections
            .iter()
            .filter(|profile| {
                !self
                    .workspaces
                    .iter()
                    .any(|ws| ws.source.config == profile.config)
            })
            .map(|profile| {
                (
                    profile.id.clone(),
                    format!("{} · {}", profile.name, profile.config.database),
                )
            })
            .collect();
        let (owner_id, tab_id) = (workspace.id.clone(), tab.id.clone());
        let view = cx.weak_entity();
        let name = target
            .filter(|ws| ws.is_connected())
            .map_or_else(|| "Choose connection".into(), |ws| compact_label(&ws.name));
        let status_color = if current_connected {
            palette.green
        } else {
            palette.muted
        };

        Button::new("tab-connection")
            .ghost()
            .xsmall()
            .flex_shrink_0()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(5.0))
                    .text_size(px(12.5))
                    .child(div().size(px(5.5)).rounded_full().bg(status_color))
                    .child(
                        div()
                            .max_w(px(160.0))
                            .truncate()
                            .text_color(palette.text)
                            .child(name),
                    )
                    .child(
                        icon("icons/chevron-down.svg")
                            .size(px(9.5))
                            .text_color(palette.muted),
                    ),
            )
            .disabled(running)
            .dropdown_menu_with_anchor(gpui::Corner::BottomLeft, move |mut menu, _, _| {
                for (id, label) in &choices {
                    let is_current = current_id.as_ref() == Some(id);
                    let item_label = if is_current {
                        format!("✓ {label}")
                    } else {
                        label.clone()
                    };
                    let (select_view, owner_id, group_id, tab_id, select_id) = (
                        view.clone(),
                        owner_id.clone(),
                        group_id.clone(),
                        tab_id.clone(),
                        id.clone(),
                    );
                    menu = menu.item(PopupMenuItem::new(item_label).on_click(move |_, _, cx| {
                        if !is_current {
                            let _ = select_view.update(cx, |app, cx| {
                                app.set_sql_tab_connection(
                                    &owner_id, &group_id, &tab_id, &select_id, None, cx,
                                );
                            });
                        }
                    }));
                }

                let target_ref = SqlTabConnectionTarget {
                    workspace_id: owner_id.clone(),
                    group_id: group_id.clone(),
                    tab_id: tab_id.clone(),
                };
                if !saved.is_empty() {
                    menu = menu.item(PopupMenuItem::separator());
                    for (id, label) in &saved {
                        let (view, target_ref, profile_id) =
                            (view.clone(), target_ref.clone(), id.clone());
                        menu = menu.item(PopupMenuItem::new(label.clone()).on_click(
                            move |_, window, cx| {
                                let (view, target_ref, profile_id) =
                                    (view.clone(), target_ref.clone(), profile_id.clone());
                                window.defer(cx, move |window, cx| {
                                    let _ = view.update(cx, |this, cx| {
                                        this.open_connection_for_sql_tab(
                                            target_ref,
                                            Some(&profile_id),
                                            window,
                                            cx,
                                        );
                                    });
                                });
                            },
                        ));
                    }
                }

                menu = menu.item(PopupMenuItem::separator());
                if let Some(id) = &current_id {
                    let (edit_view, edit_id) = (view.clone(), id.clone());
                    menu = menu.item(
                        PopupMenuItem::new("Connection settings…")
                            .icon(icon("icons/plug.svg"))
                            .on_click(move |_, window, cx| {
                                let (view, id) = (edit_view.clone(), edit_id.clone());
                                window.defer(cx, move |window, cx| {
                                    let _ = view.update(cx, |app, cx| {
                                        app.open_edit_workspace_connection_dialog(&id, window, cx);
                                        app.connection_dialog.keep_active_workspace = true;
                                    });
                                });
                            }),
                    );
                    let (session_view, session_id) = (view.clone(), id.clone());
                    let session_label = if current_connected {
                        "Disconnect"
                    } else {
                        "Reconnect…"
                    };
                    menu = menu.item(
                        PopupMenuItem::new(session_label)
                            .icon(icon(if current_connected {
                                "icons/unplug.svg"
                            } else {
                                "icons/plug.svg"
                            }))
                            .on_click(move |_, window, cx| {
                                let (view, id) = (session_view.clone(), session_id.clone());
                                window.defer(cx, move |window, cx| {
                                    let _ = view.update(cx, |app, cx| {
                                        if current_connected {
                                            app.disconnect_workspace_sessions(&id, cx);
                                        } else {
                                            app.open_reconnect_dialog(&id, window, cx);
                                        }
                                    });
                                });
                            }),
                    );
                }

                let (new_view, new_target) = (view.clone(), target_ref);
                menu.item(
                    PopupMenuItem::new("New connection…").on_click(move |_, window, cx| {
                        let (view, target) = (new_view.clone(), new_target.clone());
                        window.defer(cx, move |window, cx| {
                            let _ = view.update(cx, |this, cx| {
                                this.open_connection_for_sql_tab(target, None, window, cx);
                            });
                        });
                    }),
                )
            })
    }

    fn render_tab_database_picker(
        &self,
        workspace: &crate::models::WorkspaceDefinition,
        tab: &crate::models::SqlTab,
        palette: WorkspacePalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let group_id = workspace
            .sql_layout
            .as_ref()
            .and_then(crate::models::SqlLayout::active_pane)
            .map_or_else(|| "pane-default".into(), |group| group.id.clone());
        let connection = self
            .sql_tab_connection(workspace, tab)
            .filter(|ws| ws.is_connected());
        let current = connection.map(|server| {
            tab.target_database(&server.source.config.database)
                .to_owned()
        });
        let mut databases = Vec::new();
        if let Some(server) = connection {
            databases.clone_from(&server.source.available_databases);
            databases.extend([
                server.source.config.database.clone(),
                current.clone().unwrap_or_default(),
            ]);
            databases.retain(|name| !name.is_empty());
            databases.sort_unstable();
            databases.dedup();
        }
        let label = current
            .as_deref()
            .filter(|name| !name.is_empty())
            .map(compact_label)
            .unwrap_or_else(|| "Database".into());
        let connection_id = connection.map(|server| server.id.clone());
        let (owner_id, tab_id) = (workspace.id.clone(), tab.id.clone());
        let view = cx.weak_entity();

        Button::new("tab-database")
            .ghost()
            .xsmall()
            .min_w_0()
            .disabled(databases.is_empty() || self.sql_running_groups.contains(&group_id))
            .child(
                div()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(4.5))
                    .text_size(px(12.5))
                    .child(
                        icon("icons/database.svg")
                            .size(px(11.5))
                            .text_color(palette.secondary),
                    )
                    .child(
                        div()
                            .max_w(px(150.0))
                            .truncate()
                            .text_color(palette.text)
                            .child(label),
                    )
                    .child(
                        icon("icons/chevron-down.svg")
                            .size(px(9.5))
                            .text_color(palette.muted),
                    ),
            )
            .dropdown_menu_with_anchor(gpui::Corner::BottomLeft, move |mut menu, _, _| {
                let Some(connection_id) = &connection_id else {
                    return menu;
                };
                for database in &databases {
                    let selected = current.as_ref() == Some(database);
                    let label = if selected {
                        format!("✓ {database}")
                    } else {
                        database.clone()
                    };
                    let (view, owner_id, group_id, tab_id, connection_id, database) = (
                        view.clone(),
                        owner_id.clone(),
                        group_id.clone(),
                        tab_id.clone(),
                        connection_id.clone(),
                        database.clone(),
                    );
                    menu = menu.item(PopupMenuItem::new(label).on_click(move |_, _, cx| {
                        let _ = view.update(cx, |app, cx| {
                            app.set_sql_tab_connection(
                                &owner_id,
                                &group_id,
                                &tab_id,
                                &connection_id,
                                Some(&database),
                                cx,
                            );
                        });
                    }));
                }
                menu
            })
    }
}
