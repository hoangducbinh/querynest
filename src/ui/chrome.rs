use super::task_shortcuts::TaskAction;
use super::theme::WorkspacePalette;
use super::{MaxLearningApp, SqlTabConnectionTarget};
use gpui::{
    Context, InteractiveElement, IntoElement, ParentElement, StatefulInteractiveElement, Styled,
    div, prelude::FluentBuilder, px,
};
use gpui_component::{
    Disableable, Icon, Selectable, Sizable,
    button::{Button, ButtonVariants},
    menu::{DropdownMenu, PopupMenuItem},
};

pub(super) const TASK_BAR_HEIGHT: f32 = 26.0;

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
        let leading_inset = if cfg!(target_os = "macos") { 76.0 } else { 12.0 };

        div()
            .id("sql-toolbar")
            .on_click(|event, window, cx| {
                if event.click_count() == 2 {
                    window.zoom_window();
                    cx.stop_propagation();
                }
            })
            .h(px(34.0))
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
                    .text_size(px(12.0))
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

    pub fn render_task_bar(&self, p: WorkspacePalette, cx: &mut Context<Self>) -> impl IntoElement {
        let workspace = self.active_workspace();
        let active_tab = self.active_results_tab();
        let results_open = self.active_results_open();
        let split = workspace
            .and_then(|ws| ws.sql_layout.as_ref())
            .is_some_and(|layout| layout.groups.len() > 1);

        let task_button = |action: TaskAction, image, label, cx: &mut Context<Self>| {
            Button::new(action.id())
                .ghost()
                .xsmall()
                .icon(icon(image))
                .tooltip(self.task_shortcut_tooltip(action, label))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.run_task_action(action, window, cx);
                }))
        };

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
                None => bar.child(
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
                                .text_size(px(11.0))
                                .text_color(p.secondary)
                                .child(div().size(px(5.0)).rounded_full().bg(p.muted))
                                .child("Connect server…"),
                        ),
                ),
            })
            .child(
                div()
                    .w(px(1.0))
                    .h(px(12.0))
                    .mx(px(5.0))
                    .flex_shrink_0()
                    .bg(p.line),
            )
            .child(
                task_button(
                    TaskAction::Split,
                    "icons/columns-2.svg",
                    if split {
                        "Merge SQL panes"
                    } else {
                        "Split SQL editor"
                    },
                    cx,
                )
                .selected(split)
                .disabled(workspace.is_none()),
            )
            .child(
                task_button(
                    TaskAction::Results,
                    "icons/panel-bottom.svg",
                    if results_open {
                        "Hide results"
                    } else {
                        "Show results"
                    },
                    cx,
                )
                .selected(results_open)
                .disabled(active_tab.is_none()),
            )
            .child(
                task_button(
                    TaskAction::Files,
                    "icons/folder-open.svg",
                    if self.sql_files_open {
                        "Hide SQL Folder"
                    } else {
                        "Open SQL Folder"
                    },
                    cx,
                )
                .selected(self.sql_files_open),
            )
            .child(
                Button::new("import-excel").ghost().xsmall()
                    .icon(icon("icons/file-spreadsheet.svg"))
                    .tooltip("Import Excel → INSERT / UPDATE SQL")
                    .disabled(workspace.is_none() || self.excel_import.is_some())
                    .on_click(cx.listener(|app, _, window, cx| app.open_excel_import(window, cx))),
            )
            .child(div().flex_1())
            .child(
                task_button(
                    TaskAction::Shortcuts,
                    "icons/keyboard.svg",
                    "Input settings",
                    cx,
                )
                .selected(self.shortcut_dialog.is_some() || self.snippet_dialog.open),
            )
            .child(task_button(
                TaskAction::Appearance,
                if p.is_dark {
                    "icons/sun.svg"
                } else {
                    "icons/moon.svg"
                },
                if p.is_dark {
                    "Switch to light theme"
                } else {
                    "Switch to dark theme"
                },
                cx,
            ))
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
        let name = target.filter(|ws| ws.is_connected())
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
                    .text_size(px(11.0))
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
                                    &owner_id,
                                    &group_id,
                                    &tab_id,
                                    &select_id,
                                    None,
                                    cx,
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
        let connection = self.sql_tab_connection(workspace, tab).filter(|ws| ws.is_connected());
        let current = connection
            .map(|server| tab.target_database(&server.source.config.database).to_owned());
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
                    .text_size(px(11.0))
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
