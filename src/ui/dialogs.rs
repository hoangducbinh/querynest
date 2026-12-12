use crate::models::{CONNECTION_COLORS, DbEngine};
use crate::ui::theme::{MODAL_SCRIM, WorkspacePalette, modal_surface, parse_hex_color};
use crate::ui::{ConfirmAction, ConnectionDialogTarget, GoToLineDialog, MaxLearningApp};
use gpui::{
    Context, InteractiveElement, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, Window, div, prelude::FluentBuilder, px, rgba,
};
use gpui_component::{
    Disableable, Icon, Sizable,
    button::{Button, ButtonCustomVariant, ButtonVariants},
    checkbox::Checkbox,
    input::Input,
    menu::{DropdownMenu, PopupMenuItem},
    scroll::ScrollableElement,
};

impl MaxLearningApp {
    pub(super) fn render_rename_sql_tab(
        &self,
        input: &gpui::Entity<gpui_component::input::InputState>,
        title: &'static str,
        folder_entry: bool,
        palette: WorkspacePalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        div()
            .id("rename-sql-tab-dialog")
            .absolute()
            .inset_0()
            .occlude()
            .bg(rgba(MODAL_SCRIM))
            .flex()
            .items_center()
            .justify_center()
            .child(
                modal_surface(palette)
                    .w(px(400.0))
                    .max_w(gpui::relative(0.92))
                    .p(px(22.0))
                    .flex()
                    .flex_col()
                    .gap(px(16.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_size(px(16.0))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(palette.text)
                                    .child(title),
                            )
                            .child(
                                Button::new("close-tab-rename")
                                    .ghost()
                                    .xsmall()
                                    .icon(Icon::empty().path("icons/close.svg").size(px(13.0)))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.dismiss_sql_tab_rename(window, cx);
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(6.0))
                            .child(super::theme::text_field(input))
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .text_color(palette.muted)
                                    .child("Use letters A–Z and digits 0–9 only, without spaces."),
                            ),
                    )
                    .child(
                        div()
                            .pt(px(2.0))
                            .flex()
                            .justify_end()
                            .gap(px(8.0))
                            .child(
                                Button::new("cancel-tab-rename")
                                    .ghost()
                                    .small()
                                    .h(px(30.0))
                                    .px(px(12.0))
                                    .label("Cancel")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.dismiss_sql_tab_rename(window, cx);
                                    })),
                            )
                            .child(
                                Button::new("save-tab-name")
                                    .primary()
                                    .small()
                                    .h(px(30.0))
                                    .px(px(14.0))
                                    .label(if title == "New folder" {
                                        "Create"
                                    } else {
                                        "Save"
                                    })
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        if folder_entry {
                                            this.save_sql_folder_entry_name(window, cx);
                                        } else {
                                            this.save_sql_tab_name(window, cx);
                                        }
                                    })),
                            ),
                    ),
            )
    }

    pub(super) fn render_go_to_line_dialog(
        &self,
        dialog: &GoToLineDialog,
        palette: WorkspacePalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let line_count = dialog.editor.read(cx).text().len_lines(ropey::LineType::LF);
        div()
            .id("go-to-line-backdrop")
            .absolute()
            .inset_0()
            .occlude()
            .bg(rgba(MODAL_SCRIM))
            .flex()
            .items_center()
            .justify_center()
            .child(
                modal_surface(palette)
                    .w(px(380.0))
                    .max_w(gpui::relative(0.92))
                    .p(px(22.0))
                    .flex()
                    .flex_col()
                    .gap(px(14.0))
                    .text_size(px(13.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_size(px(16.0))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .child("Go to Line"),
                            )
                            .child(
                                Button::new("close-go-to-line")
                                    .ghost()
                                    .xsmall()
                                    .icon(Icon::empty().path("icons/close.svg").size(px(13.0)))
                                    .on_click(cx.listener(|app, _, window, cx| {
                                        app.dismiss_go_to_line(window, cx)
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(6.0))
                            .child(super::theme::text_field(&dialog.input))
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .text_color(if dialog.error {
                                        palette.danger
                                    } else {
                                        palette.muted
                                    })
                                    .child(format!(
                                        "Enter a line number between 1 and {line_count}."
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .pt(px(2.0))
                            .flex()
                            .justify_end()
                            .gap(px(8.0))
                            .child(
                                Button::new("cancel-go-to-line")
                                    .ghost()
                                    .small()
                                    .h(px(30.0))
                                    .px(px(12.0))
                                    .label("Cancel")
                                    .on_click(cx.listener(|app, _, window, cx| {
                                        app.dismiss_go_to_line(window, cx)
                                    })),
                            )
                            .child(
                                Button::new("submit-go-to-line")
                                    .primary()
                                    .small()
                                    .h(px(30.0))
                                    .px(px(16.0))
                                    .label("Go")
                                    .on_click(cx.listener(|app, _, window, cx| {
                                        app.submit_go_to_line(window, cx)
                                    })),
                            ),
                    ),
            )
    }

    pub fn render_connection_dialog(
        &self,
        palette: WorkspacePalette,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let dlg = &self.connection_dialog;
        let is_pg = dlg.engine == DbEngine::Postgres;
        let integrated_auth = !is_pg && dlg.auth == "windows";
        let profile_only = matches!(dlg.target, ConnectionDialogTarget::SaveProfileOnly);
        let pending = dlg.busy || dlg.testing;
        let title = match dlg.target {
            ConnectionDialogTarget::ConnectWorkspace => "Connect to Server",
            ConnectionDialogTarget::EditWorkspace => "Server Connection",
            ConnectionDialogTarget::SaveProfileOnly if dlg.editing_profile_id.is_some() => {
                "Edit Registered Server"
            }
            ConnectionDialogTarget::SaveProfileOnly => "Register Server",
        };
        let control_height = px(32.0);
        let font_size = px(13.0);

        let divider = palette.subtle_line;
        let button_style = ButtonCustomVariant::new(cx)
            .color(palette.surface.into())
            .foreground(palette.text.into())
            .border(palette.input_border.into())
            .hover(palette.header.into())
            .active(palette.hover.into());
        let button_label = |text: &'static str| {
            div()
                .text_size(font_size)
                .text_color(if pending { palette.muted } else { palette.text })
                .child(text)
        };
        let row = |label, control: gpui::AnyElement| {
            div()
                .flex()
                .items_center()
                .gap(px(12.0))
                .child(
                    div()
                        .w(px(114.0))
                        .flex_shrink_0()
                        .text_size(px(12.5))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(palette.secondary)
                        .child(label),
                )
                .child(div().flex_1().min_w_0().child(control))
        };
        let field = |input| {
            super::theme::text_field(input)
                .text_size(font_size)
                .disabled(pending)
                .into_any_element()
        };
        let select =
            |id,
             current: &str,
             options: &'static [(&'static str, &'static str)],
             apply: fn(&mut Self, &str, &mut Window, &mut Context<Self>)| {
                let label = options
                    .iter()
                    .find(|(value, _)| *value == current)
                    .map_or_else(|| current.to_owned(), |(_, label)| (*label).to_owned());
                let view = cx.weak_entity();
                let current = current.to_owned();
                Button::new(id)
                    .custom(button_style)
                    .small()
                    .h(control_height)
                    .pl(px(10.0))
                    .pr(px(28.0))
                    .relative()
                    .w_full()
                    .justify_start()
                    .disabled(pending)
                    .child(
                        div()
                            .text_size(font_size)
                            .text_color(if pending { palette.muted } else { palette.text })
                            .child(label),
                    )
                    .child(
                        Icon::empty()
                            .path("icons/chevron-down.svg")
                            .size(px(12.0))
                            .text_color(palette.secondary)
                            .absolute()
                            .right(px(10.0))
                            .top(px(10.0)),
                    )
                    .dropdown_menu(move |mut menu, _, _| {
                        for &(value, label) in options {
                            let view = view.clone();
                            let label = if value == current {
                                format!("✓ {label}")
                            } else {
                                label.to_owned()
                            };
                            menu = menu.item(PopupMenuItem::new(label).on_click(
                                move |_, window, cx| {
                                    let _ = view.update(cx, |app, cx| {
                                        apply(app, value, window, cx);
                                        cx.notify();
                                    });
                                },
                            ));
                        }
                        menu
                    })
                    .into_any_element()
            };
        let engine = select(
            "connection-engine",
            if is_pg { "postgres" } else { "mssql" },
            &[("mssql", "SQL Server"), ("postgres", "PostgreSQL")],
            |app, value, window, cx| {
                let engine = if value == "mssql" {
                    DbEngine::Mssql
                } else {
                    DbEngine::Postgres
                };
                if app.connection_dialog.engine != engine {
                    app.set_dialog_engine(engine, window, cx);
                }
            },
        );
        let auth = select(
            "connection-auth",
            &dlg.auth,
            &[
                ("sql", "SQL Server Authentication"),
                ("windows", "Windows Authentication"),
            ],
            |app, value, _, _| app.connection_dialog.auth = value.into(),
        );
        let ssl = select(
            "connection-ssl",
            &dlg.ssl_mode,
            &[
                ("disable", "Disable"),
                ("require", "Require"),
                ("verify-full", "Verify full"),
            ],
            |app, value, _, _| app.connection_dialog.ssl_mode = value.into(),
        );

        div()
            .id("connection-dialog-backdrop")
            .absolute()
            .inset_0()
            .occlude()
            .bg(rgba(MODAL_SCRIM))
            .flex()
            .items_center()
            .justify_center()
            .child(
                modal_surface(palette)
                    .id("connection-dialog-card")
                    .w(px(520.0))
                    .max_w(gpui::relative(0.94))
                    .max_h(gpui::relative(0.92))
                    .font_family(gpui_component::Theme::global(cx).font_family.clone())
                    .text_size(font_size)
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .child(
                        div()
                            .h(px(46.0))
                            .flex_shrink_0()
                            .px(px(18.0))
                            .border_b_1()
                            .border_color(divider)
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_size(px(16.0))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .child(title),
                            )
                            .child(
                                Button::new("close-conn-dialog")
                                    .ghost()
                                    .xsmall()
                                    .disabled(pending)
                                    .icon(Icon::empty().path("icons/close.svg").size(px(13.0)))
                                    .tooltip("Close")
                                    .on_click(cx.listener(|app, _, _, cx| {
                                        app.dismiss_connection_dialog(cx)
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .id("connection-fields")
                            .min_h_0()
                            .overflow_y_scroll()
                            .px(px(18.0))
                            .py(px(14.0))
                            .flex()
                            .flex_col()
                            .gap(px(10.0))
                            .child(row("Server type", engine))
                            .child(row("Server name", field(&dlg.host_input)))
                            .when(!is_pg, |form| form.child(row("Authentication", auth)))
                            .when(!integrated_auth, |form| {
                                form.child(row("User name", field(&dlg.user_input)))
                                    .child(row(
                                        if profile_only {
                                            "Test password"
                                        } else {
                                            "Password"
                                        },
                                        field(&dlg.password_input),
                                    ))
                            })
                            .child(row("Database", field(&dlg.database_input)))
                            .when(profile_only, |form| {
                                form.child(row("Connection name", field(&dlg.name_input)))
                            })
                            .when(dlg.options_open, |form| {
                                form.child(
                                    div()
                                        .mt(px(4.0))
                                        .pt(px(12.0))
                                        .border_t_1()
                                        .border_color(divider)
                                        .flex()
                                        .flex_col()
                                        .gap(px(10.0))
                                        .when(!profile_only, |options| {
                                            options.child(row(
                                                "Connection name",
                                                field(&dlg.name_input),
                                            ))
                                        })
                                        .child(row("Port", field(&dlg.port_input)))
                                        .child(row(
                                            "Connection color",
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap(px(5.0))
                                                .children(CONNECTION_COLORS.iter().enumerate().map(
                                                    |(idx, (name, color))| {
                                                        let selected =
                                                            dlg.color.as_deref() == Some(*color);
                                                        Button::new(("conn-color-swatch", idx))
                                                            .ghost()
                                                            .with_size(px(20.0))
                                                            .disabled(pending)
                                                            .tooltip(*name)
                                                            .child(
                                                                div()
                                                                    .size(px(13.0))
                                                                    .rounded_full()
                                                                    .bg(parse_hex_color(Some(
                                                                        color,
                                                                    )))
                                                                    .border_1()
                                                                    .border_color(if selected {
                                                                        palette.text
                                                                    } else {
                                                                        palette.line
                                                                    }),
                                                            )
                                                            .on_click(cx.listener(
                                                                move |app, _, _, cx| {
                                                                    app.connection_dialog.color =
                                                                        Some((*color).to_owned());
                                                                    if let Some(ws_id) = app
                                                                        .connection_dialog
                                                                        .editing_workspace_id
                                                                        .clone()
                                                                    {
                                                                        app.set_workspace_color(
                                                                            &ws_id,
                                                                            Some(
                                                                                (*color).to_owned(),
                                                                            ),
                                                                            cx,
                                                                        );
                                                                    }
                                                                    cx.notify();
                                                                },
                                                            ))
                                                    },
                                                ))
                                                .into_any_element(),
                                        ))
                                        .when(is_pg, |options| options.child(row("SSL mode", ssl)))
                                        .when(!is_pg, |options| {
                                            options
                                                .child(
                                                    Checkbox::new("connection-encrypt")
                                                        .label("Require encryption")
                                                        .small()
                                                        .text_size(font_size)
                                                        .checked(dlg.encrypt)
                                                        .disabled(pending)
                                                        .on_click(cx.listener(
                                                            |app, checked: &bool, _, cx| {
                                                                app.connection_dialog.encrypt =
                                                                    *checked;
                                                                cx.notify();
                                                            },
                                                        )),
                                                )
                                                .child(
                                                    Checkbox::new("connection-trust")
                                                        .label("Trust server certificate")
                                                        .small()
                                                        .text_size(font_size)
                                                        .checked(dlg.trust_certificate)
                                                        .disabled(pending)
                                                        .on_click(cx.listener(
                                                            |app, checked: &bool, _, cx| {
                                                                app.connection_dialog
                                                                    .trust_certificate = *checked;
                                                                cx.notify();
                                                            },
                                                        )),
                                                )
                                        })
                                        .child(
                                            Checkbox::new("connection-read-only")
                                                .label("Read-only connection")
                                                .small()
                                                .text_size(font_size)
                                                .checked(dlg.read_only)
                                                .disabled(pending)
                                                .on_click(cx.listener(
                                                    |app, checked: &bool, _, cx| {
                                                        app.connection_dialog.read_only = *checked;
                                                        cx.notify();
                                                    },
                                                )),
                                        ),
                                )
                            })
                            .when_some(dlg.error.clone(), |form, error| {
                                form.child(
                                    div()
                                        .px(px(12.0))
                                        .py(px(9.0))
                                        .rounded(px(8.0))
                                        .bg(palette.error_bg)
                                        .border_1()
                                        .border_color(palette.error_line)
                                        .text_size(px(12.0))
                                        .text_color(palette.danger)
                                        .child(error),
                                )
                            })
                            .when_some(dlg.notice.clone(), |form, notice| {
                                form.child(
                                    div()
                                        .px(px(12.0))
                                        .py(px(9.0))
                                        .rounded(px(8.0))
                                        .bg(palette.added_bg)
                                        .border_1()
                                        .border_color(palette.green)
                                        .text_size(px(12.0))
                                        .text_color(palette.green)
                                        .child(notice),
                                )
                            }),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .px(px(18.0))
                            .py(px(10.0))
                            .border_t_1()
                            .border_color(divider)
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .child(
                                Button::new("connection-options")
                                    .ghost()
                                    .small()
                                    .h(control_height)
                                    .child(
                                        div()
                                            .text_size(font_size)
                                            .text_color(palette.text)
                                            .child("Options"),
                                    )
                                    .icon(
                                        Icon::empty()
                                            .path(if dlg.options_open {
                                                "icons/chevron-down.svg"
                                            } else {
                                                "icons/chevron-right.svg"
                                            })
                                            .size(px(12.0)),
                                    )
                                    .on_click(cx.listener(|app, _, _, cx| {
                                        app.connection_dialog.options_open =
                                            !app.connection_dialog.options_open;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("btn-test-conn")
                                    .ghost()
                                    .small()
                                    .disabled(pending)
                                    .h(control_height)
                                    .child(button_label(if dlg.testing {
                                        "Testing…"
                                    } else {
                                        "Test"
                                    }))
                                    .on_click(
                                        cx.listener(|app, _, _, cx| app.test_dialog_connection(cx)),
                                    ),
                            )
                            .child(div().flex_1())
                            .child(
                                Button::new("btn-cancel-conn")
                                    .custom(button_style)
                                    .small()
                                    .h(control_height)
                                    .disabled(pending)
                                    .child(button_label("Cancel"))
                                    .on_click(cx.listener(|app, _, _, cx| {
                                        app.dismiss_connection_dialog(cx)
                                    })),
                            )
                            .child(
                                Button::new("btn-submit-conn")
                                    .primary()
                                    .small()
                                    .disabled(pending)
                                    .h(control_height)
                                    .shadow_none()
                                    .label(if dlg.busy {
                                        "Connecting…"
                                    } else if profile_only {
                                        "Save"
                                    } else {
                                        "Connect"
                                    })
                                    .on_click(cx.listener(|app, _, _, cx| {
                                        app.submit_dialog_connection(cx)
                                    })),
                            ),
                    ),
            )
    }

    pub fn render_snippet_settings_content(
        &self,
        palette: WorkspacePalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let dialog = &self.snippet_dialog;
        let query = dialog.filter.read(cx).value().trim().to_lowercase();
        let snippets: Vec<_> = self
            .preferences
            .global_snippets
            .iter()
            .enumerate()
            .filter(|(_, snippet)| {
                snippet.prefix.to_lowercase().contains(&query)
                    || snippet.label.to_lowercase().contains(&query)
                    || snippet.description.to_lowercase().contains(&query)
            })
            .map(|(index, _)| index)
            .collect();
        let is_editing = dialog.selected_id.is_some();

        div()
            .flex_1()
            .min_h_0()
            .flex()
            .p(px(14.0))
            .gap(px(12.0))
            .child(
                div()
                    .w(px(260.0))
                    .max_w(gpui::relative(0.32))
                    .bg(palette.header)
                    .rounded(px(6.0))
                    .flex_shrink_0()
                    .p(px(8.0))
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .min_h_0()
                    .overflow_hidden()
                    .child(
                        div()
                            .flex()
                            .flex_shrink_0()
                            .items_center()
                            .gap(px(4.0))
                            .child(
                                div()
                                    .min_w_0()
                                    .flex_1()
                                    .child(super::theme::text_field(&dialog.filter)),
                            )
                            .child(
                                Button::new("new-snippet")
                                    .ghost()
                                    .small()
                                    .flex_shrink_0()
                                    .icon(Icon::empty().path("icons/plus.svg").size(px(15.0)))
                                    .tooltip("New snippet")
                                    .on_click(cx.listener(|app, _, window, cx| {
                                        app.add_new_snippet(window, cx)
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .relative()
                            .flex_1()
                            .min_h_0()
                            .overflow_hidden()
                            .child(if snippets.is_empty() {
                                div().p(px(8.)).text_color(palette.muted)
                                    .child(if query.is_empty() { "No snippets" } else { "No matching snippets" })
                                    .into_any_element()
                            } else {
                                gpui::uniform_list("snippet-list", snippets.len(), cx.processor(move |app, range: std::ops::Range<usize>, _, cx| {
                                    range.filter_map(|row| {
                                        let snippet = app.preferences.global_snippets.get(*snippets.get(row)?)?;
                                        let id = snippet.id.clone();
                                        let selected = app.snippet_dialog.selected_id.as_ref() == Some(&id);
                                        Some(div().id(SharedString::from(id.clone())).w_full().h(px(42.)).mr(px(8.)).px(px(8.))
                                            .flex().flex_col().justify_center().rounded(px(4.)).cursor_pointer()
                                            .when(selected, |row| row.bg(palette.accent_soft))
                                            .when(!selected, |row| row.hover(|s| s.bg(palette.hover)))
                                            .child(div().truncate().text_size(px(12.)).text_color(palette.text)
                                                .font_family(gpui_component::Theme::global(cx).mono_font_family.clone())
                                                .child(snippet.prefix.clone()))
                                            .when(!snippet.label.eq_ignore_ascii_case(&snippet.prefix), |row| {
                                                row.child(div().truncate().text_xs().text_color(palette.secondary).child(snippet.label.clone()))
                                            })
                                            .on_click(cx.listener(move |app, _, window, cx| app.select_snippet_item(&id, window, cx))))
                                    }).collect::<Vec<_>>()
                                })).size_full().track_scroll(dialog.list_scroll.clone()).into_any_element()
                            })
                            .vertical_scrollbar(&dialog.list_scroll),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .p(px(14.0))
                    .rounded(px(6.0))
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(8.0))
                            .child(div().text_color(palette.text).child("Abbreviation"))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(palette.muted)
                                    .child("Type it, then press Space"),
                            ),
                    )
                    .child(
                        super::theme::text_field(&dialog.prefix_input)
                            .font_family(gpui_component::Theme::global(cx).mono_font_family.clone())
                            .shadow_none(),
                    )
                    .child(div().text_color(palette.muted).child("SQL"))
                    .child(
                        div()
                            .flex_1()
                            .min_h_0()
                            .overflow_hidden()
                            .border_1()
                            .border_color(palette.line)
                            .rounded(px(6.0))
                            .child(
                                Input::new(&dialog.body_input)
                                    .when(
                                        self.preferences.theme == crate::appearance::ThemeChoice::CementGray,
                                        |input| input.highlight_theme(gpui_component::Theme::global(cx).highlight_theme.clone()),
                                    )
                                    .h_full()
                                    .bordered(false)
                                    .rounded_none()
                                    .shadow_none(),
                            ),
                    )
                    .when_some(dialog.error.clone(), |el, error| {
                        el.child(
                            div()
                                .text_size(px(11.5))
                                .text_color(palette.danger)
                                .child(error),
                        )
                    })
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .when(is_editing, |buttons| {
                                buttons.child(
                                    Button::new("delete-snippet")
                                        .danger()
                                        .ghost()
                                        .small()
                                        .h(px(28.0))
                                        .px(px(10.0))
                                        .label("Delete")
                                        .on_click(cx.listener(|app, _, window, cx| {
                                            app.delete_selected_snippet(window, cx)
                                        })),
                                )
                            })
                            .child(div().flex_1())
                            .child(
                                Button::new("save-snippet")
                                    .primary()
                                    .small()
                                    .h(px(28.0))
                                    .px(px(14.0))
                                    .label("Save")
                                    .on_click(
                                        cx.listener(|app, _, _, cx| app.save_selected_snippet(cx)),
                                    ),
                            ),
                    ),
            )
    }

    pub fn render_confirm_dialog(
        &self,
        confirm: &ConfirmAction,
        palette: WorkspacePalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let ConfirmAction::DeleteSqlFolderEntry {
            relative,
            directory,
        } = confirm;
        let (title, message, label, icon) = if *directory {
            (
                "Delete folder?",
                "This permanently deletes the folder and everything inside it.",
                "Delete folder",
                "icons/folder.svg",
            )
        } else {
            (
                "Delete file?",
                "This permanently deletes the file from disk.",
                "Delete file",
                "icons/file-code.svg",
            )
        };
        let name = relative
            .file_name()
            .unwrap_or(relative.as_os_str())
            .to_string_lossy()
            .into_owned();
        let parent = relative
            .parent()
            .filter(|path| !path.as_os_str().is_empty());
        let action_clone = confirm.clone();

        div()
            .id("confirm-dialog-backdrop")
            .occlude()
            .absolute()
            .inset_0()
            .bg(rgba(MODAL_SCRIM))
            .flex()
            .items_center()
            .justify_center()
            .child(
                modal_surface(palette)
                    .w(px(430.0))
                    .max_w(gpui::relative(0.92))
                    .p(px(22.0))
                    .flex()
                    .flex_col()
                    .gap(px(14.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(10.0))
                            .child(
                                div()
                                    .size(px(32.0))
                                    .rounded(px(8.0))
                                    .bg(palette.error_bg)
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(
                                        Icon::empty()
                                            .path("icons/trash-2.svg")
                                            .size(px(15.0))
                                            .text_color(palette.danger),
                                    ),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .text_size(px(16.0))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(palette.text)
                                    .child(SharedString::from(title)),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(13.0))
                            .text_color(palette.secondary)
                            .child(SharedString::from(message)),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(10.0))
                            .px(px(12.0))
                            .py(px(10.0))
                            .rounded(px(7.0))
                            .bg(palette.header)
                            .child(
                                Icon::empty()
                                    .path(icon)
                                    .size(px(16.0))
                                    .text_color(palette.secondary),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .gap(px(3.0))
                                    .child(
                                        div()
                                            .text_size(px(13.0))
                                            .font_weight(gpui::FontWeight::MEDIUM)
                                            .text_color(palette.text)
                                            .child(name),
                                    )
                                    .when_some(parent, |el, path| {
                                        el.child(
                                            div()
                                                .text_size(px(12.0))
                                                .text_color(palette.secondary)
                                                .child(path.display().to_string()),
                                        )
                                    }),
                            ),
                    )
                    .child(
                        div()
                            .pt(px(6.0))
                            .flex()
                            .justify_end()
                            .gap(px(8.0))
                            .child(
                                Button::new("confirm-cancel-btn")
                                    .ghost()
                                    .small()
                                    .h(px(30.0))
                                    .px(px(12.0))
                                    .label("Cancel")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.confirm_action = None;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("confirm-accept-btn")
                                    .danger()
                                    .small()
                                    .h(px(30.0))
                                    .px(px(14.0))
                                    .label(SharedString::from(label))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.execute_confirmed_action(
                                            action_clone.clone(),
                                            window,
                                            cx,
                                        );
                                    })),
                            ),
                    ),
            )
    }
}
