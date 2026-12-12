use super::{MaxLearningApp, theme::WorkspacePalette};
use gpui::{
    Context, InteractiveElement, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, div, prelude::FluentBuilder, px,
};

use gpui_component::{
    Icon, Selectable, Sizable,
    button::{Button, ButtonVariants},
};

impl MaxLearningApp {
    pub(super) fn render_explorer(
        &self,
        palette: WorkspacePalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        div()
            .id("object-tree")
            .w(px(264.0))
            .max_w(gpui::relative(0.36))
            .h_full()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .overflow_hidden()
            .bg(palette.sidebar)
            .text_color(palette.text)
            .text_size(px(12.0))
            .border_r_1()
            .border_color(palette.line)
            .child(
                super::theme::panel_header(palette)
                    .child(
                        Icon::empty()
                            .path("icons/catalog-table.svg")
                            .size(px(15.0))
                            .text_color(palette.accent),
                    )
                    .child(
                        div()
                            .flex_1()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child("Object Explorer"),
                    )
                    .child(
                        Button::new("close-object-explorer")
                            .ghost()
                            .xsmall()
                            .icon(Icon::empty().path("icons/close.svg").size(px(13.0)))
                            .tooltip("Close Object Explorer")
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.explorer_open = false;
                                cx.notify();
                            })),
                    ),
            )
            .child(
                div()
                    .flex()
                    .gap(px(4.0))
                    .p(px(6.0))
                    .border_b_1()
                    .border_color(palette.line)
                    .children([("Database Objects", false), ("SQL Files", true)].map(
                        |(label, show_sql_files)| {
                            Button::new(label)
                                .ghost()
                                .small()
                                .flex_1()
                                .label(label)
                                .selected(self.explorer_show_sql_files == show_sql_files)
                                .on_click(cx.listener(move |app, _, _, cx| {
                                    app.explorer_show_sql_files = show_sql_files;
                                    cx.notify();
                                }))
                        },
                    )),
            )
            .child(if self.explorer_show_sql_files {
                self.render_sql_files_panel(palette, cx).into_any_element()
            } else {
                self.render_database_objects(palette, cx).into_any_element()
            })
    }

    fn render_database_objects(
        &self,
        palette: WorkspacePalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let tab = self.active_results_tab();
        let connection = match tab {
            Some((workspace, tab)) => self.sql_tab_connection(workspace, tab),
            None => self.active_workspace(),
        };
        let panel = div().flex_1().min_h_0().flex().flex_col().overflow_hidden();
        let empty_state = |message: &'static str| {
            div()
                .p(px(24.0))
                .flex()
                .flex_col()
                .items_center()
                .gap(px(12.0))
                .child(
                    Icon::empty()
                        .path("icons/catalog-table.svg")
                        .size(px(28.0))
                        .text_color(palette.muted),
                )
                .child(
                    div()
                        .text_size(px(12.0))
                        .text_color(palette.secondary)
                        .child(message),
                )
        };
        let Some(ws) = connection.filter(|ws| ws.is_connected()) else {
            return panel.child(empty_state("Connect to a database to browse its objects."));
        };
        let default = ws.source.config.database.as_str();
        let db = tab.map_or(default, |(_, tab)| tab.target_database(default));
        let panel = panel.child(
            div()
                .m(px(10.0))
                .p(px(10.0))
                .rounded(px(8.0))
                .bg(palette.header)
                .border_1()
                .border_color(palette.subtle_line)
                .flex()
                .flex_col()
                .gap(px(3.0))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(7.0))
                        .child(div().size(px(6.0)).rounded_full().bg(palette.green))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .child(ws.name.clone()),
                        ),
                )
                .child(
                    div()
                        .pl(px(13.0))
                        .truncate()
                        .text_size(px(11.0))
                        .text_color(palette.muted)
                        .child(db.to_owned()),
                ),
        );
        let catalog = if db == default {
            Some(&ws.schema)
        } else {
            ws.database_schemas.get(db)
        };
        let Some(catalog) = catalog else {
            return panel.child(empty_state("Catalog not loaded for this database."));
        };
        let mut body = div()
            .id("object-tree-scroll")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px(px(8.0))
            .pb(px(12.0));
        let branch = |key: String,
                      label: String,
                      depth: f32,
                      count: Option<usize>,
                      cx: &mut Context<Self>| {
            let open = self.explorer_expanded.contains(&key);
            let row = div()
                .id(SharedString::from(key.clone()))
                .h(px(28.0))
                .rounded(px(6.0))
                .pl(px(6.0 + depth))
                .pr(px(8.0))
                .flex()
                .items_center()
                .gap(px(7.0))
                .when(depth == 0.0, |row| {
                    row.mt(px(4.0)).font_weight(gpui::FontWeight::MEDIUM)
                })
                .cursor_pointer()
                .hover(|s| s.bg(palette.hover))
                .child(
                    Icon::empty()
                        .path(if open {
                            "icons/chevron-down.svg"
                        } else {
                            "icons/chevron-right.svg"
                        })
                        .size(px(10.0))
                        .flex_shrink_0()
                        .text_color(palette.muted),
                )
                .child(
                    Icon::empty()
                        .path(if depth > 0.0 {
                            "icons/catalog-table.svg"
                        } else {
                            "icons/folder.svg"
                        })
                        .size(px(14.0))
                        .flex_shrink_0()
                        .text_color(if open {
                            palette.accent
                        } else {
                            palette.secondary
                        }),
                )
                .child(div().flex_1().min_w_0().truncate().child(label))
                .when_some(count, |row, count| {
                    row.child(
                        div()
                            .px(px(5.0))
                            .rounded(px(4.0))
                            .bg(palette.header)
                            .text_size(px(10.0))
                            .text_color(palette.muted)
                            .child(count.to_string()),
                    )
                })
                .on_click(cx.listener(move |app, _, _, cx| {
                    if !app.explorer_expanded.remove(&key) {
                        app.explorer_expanded.insert(key.clone());
                    }
                    cx.notify();
                }));
            (row, open)
        };
        let leaf = |text: String| {
            div()
                .ml(px(24.0))
                .pl(px(12.0))
                .pr(px(8.0))
                .py(px(5.0))
                .border_l_1()
                .border_color(palette.subtle_line)
                .overflow_hidden()
                .text_size(px(12.))
                .text_color(palette.secondary)
                .child(text)
        };
        for group in [
            "Schemas",
            "Tables",
            "Views",
            "Functions",
            "Procedures",
            "Foreign keys",
        ] {
            let key = format!("{:?}", (&ws.id, db, group));
            let total = match group {
                "Schemas" => catalog.schemas.len(),
                "Tables" => catalog.tables.iter().filter(|t| !t.is_view()).count(),
                "Views" => catalog.tables.iter().filter(|t| t.is_view()).count(),
                "Functions" => catalog
                    .functions
                    .iter()
                    .filter(|f| f.kind != "procedure")
                    .count(),
                "Procedures" => catalog
                    .functions
                    .iter()
                    .filter(|f| f.kind == "procedure")
                    .count(),
                _ => catalog.relationships.len(),
            };
            let (row, open) = branch(key.clone(), group.into(), 0., Some(total), cx);
            body = body.child(row);
            if !open {
                continue;
            }
            let mut count = 0;
            match group {
                "Schemas" => {
                    for schema in &catalog.schemas {
                        body = body.child(leaf(schema.clone()));
                        count += 1;
                    }
                }
                "Tables" | "Views" => {
                    for table in catalog
                        .tables
                        .iter()
                        .filter(|t| t.is_view() == (group == "Views"))
                    {
                        let name = table
                            .schema
                            .as_ref()
                            .map_or_else(|| table.name.clone(), |s| format!("{s}.{}", table.name));
                        let (row, open) =
                            branch(format!("{key}/{}", table.id), name, 12., None, cx);
                        body = body.child(row);
                        count += 1;
                        if open {
                            for col in &table.columns {
                                body = body.child(leaf(format!(
                                    "{}  ·  {}{}",
                                    col.name,
                                    col.data_type,
                                    if col.primary_key { "  ·  PK" } else { "" }
                                )));
                            }
                        }
                    }
                }
                "Functions" | "Procedures" => {
                    for f in catalog
                        .functions
                        .iter()
                        .filter(|f| (f.kind == "procedure") == (group == "Procedures"))
                    {
                        let name = f
                            .schema
                            .as_ref()
                            .map_or_else(|| f.name.clone(), |s| format!("{s}.{}", f.name));
                        body = body.child(leaf(format!(
                            "{}{}{}",
                            name,
                            f.arguments
                                .as_ref()
                                .map(|a| format!("({a})"))
                                .unwrap_or_default(),
                            f.result_type
                                .as_ref()
                                .map(|r| format!(" → {r}"))
                                .unwrap_or_default()
                        )));
                        count += 1;
                    }
                }
                _ => {
                    for r in &catalog.relationships {
                        body = body.child(leaf(format!(
                            "{} ({}) → {} ({})",
                            r.source_table,
                            r.source_columns.join(", "),
                            r.target_table,
                            r.target_columns.join(", ")
                        )));
                        count += 1;
                    }
                }
            }
            if count == 0 {
                body = body.child(leaf("No objects".into()));
            }
        }
        panel.child(body)
    }
}
