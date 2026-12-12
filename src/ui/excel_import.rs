use super::MaxLearningApp;
use crate::{
    models::{DbEngine, SqlTab, TableDefinition},
    sql::excel_import::{
        CellValue, ColumnMapping, ExcelSheet, SqlImportOptions, SqlMode, generate_sql, read_sheet,
    },
    ui::theme::WorkspacePalette,
};
use gpui::{
    AppContext, Context, Entity, InteractiveElement, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, Subscription, Window, div, prelude::FluentBuilder, px,
};
use gpui_component::{
    Disableable, Icon, Selectable, Sizable,
    button::{Button, ButtonVariants},
    checkbox::Checkbox,
    input::{Input, InputEvent, InputState},
    menu::{DropdownMenu, PopupMenuItem},
};
use std::{path::PathBuf, sync::Arc};

const IMPORT_CARD_RADIUS: f32 = 6.0;

struct ImportColumn {
    target: Entity<InputState>,
    include: bool,
    key: bool,
    as_text: bool,
}

pub(super) struct ExcelImportDialog {
    id: String,
    workspace_id: String,
    group_id: String,
    connection_id: Option<String>,
    database: String,
    connection_name: String,
    engine: DbEngine,
    tables: Arc<Vec<TableDefinition>>,
    path: Option<PathBuf>,
    sheet_names: Vec<String>,
    sheet: Option<Arc<ExcelSheet>>,
    schema: Entity<InputState>,
    table: Entity<InputState>,
    columns: Vec<ImportColumn>,
    mode: SqlMode,
    preview: Option<Entity<InputState>>,
    subscriptions: Vec<Subscription>,
    busy: bool,
    revision: u64,
    error: Option<String>,
}

impl ExcelImportDialog {
    fn invalidate(&mut self) {
        self.revision += 1;
        self.preview = None;
        self.error = None;
    }
}

impl MaxLearningApp {
    pub(super) fn open_excel_import(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(owner) = self.active_workspace() else {
            return;
        };
        let group_id = owner
            .sql_layout
            .as_ref()
            .and_then(|layout| layout.active_pane())
            .map_or("pane-default", |group| group.id.as_str())
            .to_owned();
        let tab = owner
            .sql_tabs
            .iter()
            .find(|tab| Some(&tab.id) == owner.active_sql_tab_id.as_ref());
        let connection = tab
            .and_then(|tab| self.sql_tab_connection(owner, tab))
            .unwrap_or(owner);
        let database = tab
            .map_or(connection.source.config.database.as_str(), |tab| {
                tab.target_database(&connection.source.config.database)
            })
            .to_owned();
        let catalog = if database == connection.source.config.database {
            Some(&connection.schema)
        } else {
            connection.database_schemas.get(&database)
        };
        let tables = catalog
            .into_iter()
            .flat_map(|schema| &schema.tables)
            .filter(|table| !table.is_view())
            .cloned()
            .collect();
        let schema = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Schema")
                .default_value(if connection.source.kind == DbEngine::Mssql {
                    "dbo"
                } else {
                    "public"
                })
        });
        let table = cx.new(|cx| InputState::new(window, cx).placeholder("Destination table"));
        let mut dialog = ExcelImportDialog {
            id: uuid::Uuid::new_v4().to_string(),
            workspace_id: owner.id.clone(),
            group_id,
            connection_id: (connection.id != owner.id).then(|| connection.id.clone()),
            database,
            connection_name: connection.name.clone(),
            engine: connection.source.kind,
            tables: Arc::new(tables),
            path: None,
            sheet_names: Vec::new(),
            sheet: None,
            schema: schema.clone(),
            table: table.clone(),
            columns: Vec::new(),
            mode: SqlMode::Insert,
            preview: None,
            subscriptions: Vec::new(),
            busy: false,
            revision: 0,
            error: None,
        };
        for input in [schema, table] {
            dialog
                .subscriptions
                .push(cx.subscribe(&input, |app, _, event: &InputEvent, cx| {
                    if matches!(event, InputEvent::Change)
                        && let Some(dialog) = &mut app.excel_import
                    {
                        dialog.invalidate();
                        cx.notify();
                    }
                }));
        }
        self.excel_import = Some(dialog);
        cx.notify();
        self.choose_excel_file(window, cx);
    }

    fn choose_excel_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(dialog) = &mut self.excel_import else {
            return;
        };
        if dialog.busy {
            return;
        }
        dialog.busy = true;
        let id = dialog.id.clone();
        let picker = rfd::AsyncFileDialog::new()
            .set_parent(window)
            .set_title("Import Excel → SQL")
            .add_filter("Excel workbook", &["xlsx", "xls", "xlsb", "xlsm"]);
        cx.spawn_in(window, async move |app, cx| {
            let file = picker.pick_file().await;
            let _ = app.update_in(cx, |app, window, cx| {
                let Some(dialog) = app.excel_import.as_mut().filter(|dialog| dialog.id == id)
                else {
                    return;
                };
                dialog.busy = false;
                if let Some(file) = file {
                    dialog.path = Some(file.path().to_owned());
                    app.load_excel_sheet(None, window, cx);
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn load_excel_sheet(
        &mut self,
        name: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(dialog) = &mut self.excel_import else {
            return;
        };
        let Some(path) = dialog.path.clone() else {
            return;
        };
        dialog.invalidate();
        dialog.busy = true;
        dialog.columns.clear();
        let (id, revision) = (dialog.id.clone(), dialog.revision);
        let executor = cx.background_executor().clone();
        cx.spawn_in(window, async move |app, cx| {
            let (names, result) = executor
                .spawn(async move {
                    let names = crate::sql::excel_import::sheet_names(&path).unwrap_or_default();
                    let result = read_sheet(&path, name.as_deref());
                    (names, result)
                })
                .await;
            let _ = app.update_in(cx, |app, window, cx| {
                let Some(dialog) = app
                    .excel_import
                    .as_mut()
                    .filter(|dialog| dialog.id == id && dialog.revision == revision)
                else {
                    return;
                };
                dialog.busy = false;
                dialog.sheet_names = names;
                match result {
                    Ok(sheet) => {
                        dialog.sheet = Some(Arc::new(sheet));
                        app.map_excel_columns(window, cx);
                    }
                    Err(error) => {
                        dialog.sheet = None;
                        dialog.error = Some(error);
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn map_excel_columns(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(dialog) = &mut self.excel_import else {
            return;
        };
        let Some(sheet) = dialog.sheet.clone() else {
            return;
        };
        dialog.invalidate();
        // Schema/table subscriptions stay alive; old column subscriptions are dropped.
        dialog.subscriptions.truncate(2);
        let table_name = dialog.table.read(cx).value();
        let schema_name = dialog.schema.read(cx).value();
        let table = dialog.tables.iter().find(|table| {
            table.name == table_name.as_str()
                && table.schema.as_deref().unwrap_or("") == schema_name.as_str()
        });
        dialog.columns = sheet
            .headers
            .iter()
            .map(|header| {
                let column = table.and_then(|table| {
                    table
                        .columns
                        .iter()
                        .find(|column| column.name.eq_ignore_ascii_case(header))
                });
                let target = cx.new(|cx| {
                    InputState::new(window, cx).default_value(
                        column
                            .map_or(header.as_str(), |column| column.name.as_str())
                            .to_owned(),
                    )
                });
                dialog.subscriptions.push(cx.subscribe(
                    &target,
                    |app, _, event: &InputEvent, cx| {
                        if matches!(event, InputEvent::Change)
                            && let Some(dialog) = &mut app.excel_import
                        {
                            dialog.invalidate();
                            cx.notify();
                        }
                    },
                ));
                ImportColumn {
                    target,
                    key: column.is_some_and(|column| column.primary_key),
                    include: table.is_none()
                        || column.is_some_and(|column| !column.generated && !column.read_only),
                    as_text: false,
                }
            })
            .collect();
        cx.notify();
    }

    fn preview_excel_sql(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(dialog) = &mut self.excel_import else {
            return;
        };
        if dialog.busy {
            return;
        }
        let Some(sheet) = dialog.sheet.clone() else {
            return;
        };
        let options = SqlImportOptions {
            engine: dialog.engine,
            mode: dialog.mode,
            schema: dialog.schema.read(cx).value().to_string(),
            table: dialog.table.read(cx).value().to_string(),
            columns: dialog
                .columns
                .iter()
                .enumerate()
                .map(|(source, column)| ColumnMapping {
                    source,
                    target: column.target.read(cx).value().to_string(),
                    include: column.include,
                    key: column.key,
                    as_text: column.as_text,
                })
                .collect(),
        };
        dialog.invalidate();
        dialog.busy = true;
        let (id, revision) = (dialog.id.clone(), dialog.revision);
        let executor = cx.background_executor().clone();
        cx.spawn_in(window, async move |app, cx| {
            let result = executor
                .spawn(async move { generate_sql(&sheet, &options) })
                .await;
            let _ = app.update_in(cx, |app, window, cx| {
                let Some(dialog) = app
                    .excel_import
                    .as_mut()
                    .filter(|dialog| dialog.id == id && dialog.revision == revision)
                else {
                    return;
                };
                dialog.busy = false;
                match result {
                    Ok(sql) => {
                        dialog.preview = Some(cx.new(|cx| {
                            InputState::new(window, cx)
                                .code_editor("sql")
                                .line_number(true)
                                .searchable(true)
                                .default_value(sql)
                        }))
                    }
                    Err(error) => dialog.error = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn open_excel_sql_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(dialog) = &self.excel_import else {
            return;
        };
        let Some(preview) = &dialog.preview else {
            return;
        };
        let sql = preview.read(cx).text().to_string();
        let workspace_id = dialog.workspace_id.clone();
        let group_id = dialog.group_id.clone();
        let Some(workspace) = self.workspaces.iter_mut().find(|ws| ws.id == workspace_id) else {
            return;
        };
        let tab = SqlTab {
            id: format!("sql-{}", uuid::Uuid::new_v4()),
            name: "Excel import.sql".into(),
            sql,
            locked: false,
            pinned: false,
            file_path: None,
            results: Default::default(),
            workspace_id: Some(workspace_id.clone()),
            database: Some(dialog.database.clone()),
            connection_id: dialog.connection_id.clone(),
            query_database: Some(dialog.database.clone()),
        };
        Self::insert_sql_tab(workspace, &group_id, tab);
        self.active_workspace_id = Some(workspace_id);
        self.excel_import = None;
        self.ensure_sql_editors_for_all_tabs(window, cx);
        self.focus_active_sql_editor(window, cx);
        self.persist_workspaces();
        cx.notify();
    }

    pub(super) fn render_excel_import(
        &self,
        palette: WorkspacePalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let dialog = self.excel_import.as_ref().unwrap();
        let busy = dialog.busy;
        let sheets = dialog.sheet_names.clone();
        let tables = dialog.tables.clone();
        let file_label = dialog
            .path
            .as_ref()
            .and_then(|path| path.file_name())
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| "Choose Excel workbook".into());
        let sheet_label = dialog
            .sheet
            .as_ref()
            .map_or("Select worksheet".into(), |sheet| sheet.name.clone());
        let selected = dialog
            .columns
            .iter()
            .filter(|column| column.include)
            .count();
        let keys = dialog
            .columns
            .iter()
            .filter(|column| column.include && column.key)
            .count();
        let row_count = dialog.sheet.as_ref().map_or(0, |sheet| sheet.rows.len());
        let ready = dialog.preview.is_some();
        let view = cx.weak_entity();
        let table_view = view.clone();
        let icon = |name: &'static str| Icon::empty().path(name).size(px(15.0));
        let caption = |text: &'static str| {
            div()
                .text_size(px(10.5))
                .text_color(palette.muted)
                .font_weight(gpui::FontWeight::MEDIUM)
                .child(text)
        };
        let chip = |text: String| {
            div()
                .px(px(4.0))
                .py(px(3.0))
                .text_size(px(10.5))
                .text_color(palette.secondary)
                .child(text)
        };
        let section = |number: &'static str, title: &'static str| {
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(
                    div()
                        .size(px(21.0))
                        .text_color(palette.muted)
                        .text_size(px(10.0))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(number),
                )
                .child(
                    div()
                        .text_size(px(12.5))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .child(title),
                )
        };
        let card = || {
            div()
                .flex_1()
                .min_w_0()
                .p(px(14.0))
                .rounded(px(IMPORT_CARD_RADIUS))
                .border_1()
                .border_color(palette.line)
                .bg(palette.surface)
                .flex()
                .flex_col()
                .gap(px(10.0))
        };

        let source = card()
            .child(section("01", "Source workbook"))
            .child(
                Button::new("excel-file")
                    .small()
                    .w_full()
                    .h(px(34.0))
                    .icon(icon("icons/file-spreadsheet.svg").text_color(palette.secondary))
                    .child(div().flex_1().min_w_0().truncate().child(file_label))
                    .disabled(busy)
                    .on_click(cx.listener(|app, _, window, cx| app.choose_excel_file(window, cx))),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .child(caption("WORKSHEET"))
                    .child(
                        Button::new("excel-sheet")
                            .ghost()
                            .small()
                            .flex_1()
                            .min_w_0()
                            .child(div().flex_1().truncate().child(sheet_label))
                            .icon(icon("icons/chevron-down.svg"))
                            .disabled(busy || sheets.is_empty())
                            .dropdown_menu(move |mut menu, _, _| {
                                for name in &sheets {
                                    let (app, name) = (view.clone(), name.clone());
                                    menu = menu.item(PopupMenuItem::new(name.clone()).on_click(
                                        move |_, window, cx| {
                                            let _ = app.update(cx, |app, cx| {
                                                app.load_excel_sheet(Some(name.clone()), window, cx)
                                            });
                                        },
                                    ));
                                }
                                menu
                            }),
                    )
                    .when(dialog.sheet.is_some(), |row| {
                        row.child(chip(format!("{row_count} rows")))
                    }),
            );

        let destination = card()
            .child(
                div()
                    .flex()
                    .justify_between()
                    .items_center()
                    .child(section("02", "SQL destination"))
                    .child(
                        Button::new("excel-tables")
                            .ghost()
                            .xsmall()
                            .label("Browse tables")
                            .icon(icon("icons/database.svg"))
                            .disabled(busy || tables.is_empty())
                            .dropdown_menu(move |mut menu, _, _| {
                                for table in tables.iter() {
                                    let (app, schema, name) = (
                                        table_view.clone(),
                                        table.schema.clone().unwrap_or_default(),
                                        table.name.clone(),
                                    );
                                    let label = if schema.is_empty() {
                                        name.clone()
                                    } else {
                                        format!("{schema}.{name}")
                                    };
                                    menu = menu.item(PopupMenuItem::new(label).on_click(
                                        move |_, window, cx| {
                                            let _ = app.update(cx, |app, cx| {
                                                if let Some(dialog) = &mut app.excel_import {
                                                    dialog.schema.update(cx, |input, cx| {
                                                        input.set_value(schema.clone(), window, cx)
                                                    });
                                                    dialog.table.update(cx, |input, cx| {
                                                        input.set_value(name.clone(), window, cx)
                                                    });
                                                }
                                                app.map_excel_columns(window, cx);
                                            });
                                        },
                                    ));
                                }
                                menu
                            }),
                    ),
            )
            .child(
                div()
                    .flex()
                    .gap(px(8.0))
                    .child(
                        div()
                            .w(px(115.0))
                            .flex_shrink_0()
                            .flex()
                            .flex_col()
                            .gap(px(4.0))
                            .child(caption("SCHEMA"))
                            .child(super::theme::text_field(&dialog.schema).disabled(busy)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(4.0))
                            .child(caption("TABLE"))
                            .child(super::theme::text_field(&dialog.table).disabled(busy)),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(caption("OPERATION"))
                    .child(
                        div()
                            .flex()
                            .gap(px(3.0))
                            .p(px(2.0))
                            .rounded(px(3.0))
                            .bg(palette.header)
                            .children(
                                [(SqlMode::Insert, "INSERT"), (SqlMode::Update, "UPDATE")]
                                    .into_iter()
                                    .map(|(mode, label)| {
                                        Button::new(SharedString::from(format!(
                                            "excel-mode-{label}"
                                        )))
                                        .ghost()
                                        .xsmall()
                                        .px(px(14.0))
                                        .label(label)
                                        .selected(dialog.mode == mode)
                                        .disabled(busy)
                                        .on_click(
                                            cx.listener(move |app, _, _, cx| {
                                                if let Some(dialog) = &mut app.excel_import {
                                                    dialog.mode = mode;
                                                    dialog.invalidate();
                                                    cx.notify();
                                                }
                                            }),
                                        )
                                    }),
                            ),
                    )
                    .child(div().flex_1())
                    .child(div().text_size(px(10.5)).text_color(palette.muted).child(
                        if dialog.mode == SqlMode::Update {
                            "Match rows by key"
                        } else {
                            "Add new rows"
                        },
                    )),
            );

        let mapping = div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .rounded(px(IMPORT_CARD_RADIUS))
            .border_1()
            .border_color(palette.line)
            .overflow_hidden()
            .bg(palette.surface)
            .child(
                div()
                    .px(px(14.0))
                    .py(px(12.0))
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(section("03", "Column mapping"))
                    .child(chip(format!("{selected} selected"))),
            )
            .child(
                div()
                    .px(px(12.0))
                    .py(px(8.0))
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .bg(palette.header)
                    .child(div().w(px(22.0)).flex_shrink_0())
                    .child(div().flex_1().min_w_0().child(caption("EXCEL COLUMN")))
                    .child(div().flex_1().min_w_0().child(caption("SQL COLUMN")))
                    .child(div().w(px(42.0)).flex_shrink_0().child(caption("KEY")))
                    .child(div().w(px(42.0)).flex_shrink_0().child(caption("TEXT"))),
            )
            .child(
                div()
                    .id("excel-mappings")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .when(dialog.columns.is_empty(), |panel| {
                        panel.child(
                            div()
                                .p(px(28.0))
                                .flex()
                                .flex_col()
                                .items_center()
                                .gap(px(10.0))
                                .child(
                                    icon("icons/file-spreadsheet.svg")
                                        .size(px(28.0))
                                        .text_color(palette.muted),
                                )
                                .child(
                                    div()
                                        .text_size(px(12.0))
                                        .text_color(palette.secondary)
                                        .child("Your columns will appear here"),
                                )
                                .child(
                                    div()
                                        .text_size(px(11.0))
                                        .text_color(palette.muted)
                                        .child("Choose a workbook and worksheet to get started."),
                                ),
                        )
                    })
                    .children(dialog.columns.iter().enumerate().map(|(index, column)| {
                        let sheet = dialog.sheet.as_ref().unwrap();
                        let sample = match sheet.rows.first().and_then(|(_, row)| row.get(index)) {
                            None | Some(CellValue::Empty) => "NULL".into(),
                            Some(CellValue::Text(value)) if value.is_empty() => "Empty text".into(),
                            Some(
                                CellValue::Text(value)
                                | CellValue::Number(value)
                                | CellValue::DateTime(value),
                            ) => value
                                .chars()
                                .take(60)
                                .map(|ch| if ch.is_whitespace() { ' ' } else { ch })
                                .collect::<String>(),
                            Some(CellValue::Bool(value)) => value.to_string(),
                        };
                        let check = |kind: usize, checked: bool| {
                            Checkbox::new(SharedString::from(format!("excel-{index}-{kind}")))
                                .small()
                                .checked(checked)
                                .disabled(busy || (kind != 0 && !column.include))
                                .on_click(cx.listener(move |app, checked: &bool, _, cx| {
                                    if let Some(dialog) = &mut app.excel_import {
                                        let column = &mut dialog.columns[index];
                                        match kind {
                                            0 => column.include = *checked,
                                            1 => column.key = *checked,
                                            _ => column.as_text = *checked,
                                        }
                                        dialog.invalidate();
                                        cx.notify();
                                    }
                                }))
                        };
                        div()
                            .id(("excel-map", index))
                            .px(px(12.0))
                            .py(px(10.0))
                            .border_b_1()
                            .border_color(palette.subtle_line)
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .when(index % 2 == 1, |row| row.bg(palette.header))
                            .child(
                                div()
                                    .w(px(22.0))
                                    .flex_shrink_0()
                                    .child(check(0, column.include)),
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
                                            .truncate()
                                            .text_size(px(12.0))
                                            .font_weight(gpui::FontWeight::MEDIUM)
                                            .text_color(if column.include {
                                                palette.text
                                            } else {
                                                palette.muted
                                            })
                                            .child(sheet.headers[index].clone()),
                                    )
                                    .child(
                                        div()
                                            .truncate()
                                            .text_size(px(10.5))
                                            .text_color(palette.muted)
                                            .child(sample),
                                    ),
                            )
                            .child(
                                div().flex_1().min_w_0().child(
                                    super::theme::text_field(&column.target)
                                        .disabled(busy || !column.include),
                                ),
                            )
                            .child(
                                div()
                                    .w(px(42.0))
                                    .flex_shrink_0()
                                    .child(check(1, column.key)),
                            )
                            .child(
                                div()
                                    .w(px(42.0))
                                    .flex_shrink_0()
                                    .child(check(2, column.as_text)),
                            )
                    })),
            )
            .child(
                div()
                    .px(px(14.0))
                    .py(px(9.0))
                    .border_t_1()
                    .border_color(palette.line)
                    .text_size(px(10.5))
                    .text_color(palette.muted)
                    .child(if dialog.mode == SqlMode::Update {
                        "Key columns form WHERE; other selected columns form SET."
                    } else {
                        "Uncheck a column to skip it. Text forces a quoted value."
                    }),
            );

        let preview = div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .rounded(px(IMPORT_CARD_RADIUS))
            .border_1()
            .border_color(palette.line)
            .overflow_hidden()
            .bg(palette.surface)
            .child(
                div()
                    .px(px(14.0))
                    .py(px(12.0))
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .child(icon("icons/file-code.svg").text_color(palette.secondary))
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .child("SQL preview"),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(10.5))
                            .text_color(if ready {
                                palette.secondary
                            } else {
                                palette.muted
                            })
                            .child(if ready {
                                "Ready to review"
                            } else {
                                "Awaiting preview"
                            }),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .border_t_1()
                    .border_color(palette.line)
                    .child(if let Some(preview) = &dialog.preview {
                        Input::new(preview)
                            .when(
                                self.preferences.theme == crate::appearance::ThemeChoice::CementGray,
                                |input| input.highlight_theme(gpui_component::Theme::global(cx).highlight_theme.clone()),
                            )
                            .h_full()
                            .bordered(false)
                            .rounded_none()
                            .font_family(gpui_component::Theme::global(cx).mono_font_family.clone())
                            .text_size(px(12.0))
                            .into_any_element()
                    } else {
                        div()
                            .size_full()
                            .p(px(28.0))
                            .flex()
                            .flex_col()
                            .items_center()
                            .justify_center()
                            .gap(px(12.0))
                            .child(
                                div()
                                    .size(px(36.0))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(
                                        icon("icons/file-code.svg")
                                            .size(px(26.0))
                                            .text_color(palette.secondary),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(px(15.0))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .child("SQL preview"),
                            )
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .text_color(palette.muted)
                                    .child("Map your columns, then generate a SQL preview."),
                            )
                            .child(
                                div()
                                    .text_size(px(11.0))
                                    .text_color(palette.muted)
                                    .child("You can edit the script before opening it in a tab."),
                            )
                            .into_any_element()
                    }),
            )
            .child(
                div()
                    .px(px(14.0))
                    .py(px(9.0))
                    .border_t_1()
                    .border_color(palette.line)
                    .text_size(px(10.5))
                    .text_color(palette.muted)
                    .child("Generated SQL is editable. Nothing runs automatically."),
            );

        div().id("excel-import-modal").absolute().inset_0().occlude()
            .child(div().absolute().top(px(super::chrome::TOOLBAR_HEIGHT)).bottom(px(super::chrome::TASK_BAR_HEIGHT))
                .left_0().right_0().bg(palette.surface)
                .text_color(palette.text).flex().flex_col().overflow_hidden()
                .child(div().px(px(20.0)).py(px(12.0)).border_b_1().border_color(palette.line).flex().items_center().gap(px(12.0))
                    .child(div().size(px(34.0)).rounded(px(7.0)).bg(palette.accent_soft).flex().items_center().justify_center()
                        .child(icon("icons/file-spreadsheet.svg").size(px(18.0)).text_color(palette.accent)))
                    .child(div().flex_1().min_w_0().flex().flex_col().gap(px(4.0))
                        .child(div().text_size(px(19.0)).font_weight(gpui::FontWeight::SEMIBOLD).child("Import Excel"))
                        .child(div().text_size(px(11.5)).text_color(palette.muted).child("Turn spreadsheet rows into INSERT or UPDATE statements.")))
                    .child(chip(dialog.engine.label().into()))
                    .child(Button::new("excel-close").ghost().small().icon(icon("icons/close.svg")).tooltip("Close import · Esc")
                        .on_click(cx.listener(|app, _, window, cx| { app.excel_import = None; app.focus_active_sql_editor(window, cx); cx.notify(); }))))
                .child(div().px(px(20.0)).pt(px(14.0)).pb(px(10.0)).flex().items_center().gap(px(6.0))
                    .child(icon("icons/database.svg").size(px(12.0)).text_color(palette.muted))
                    .child(div().text_size(px(11.0)).text_color(palette.secondary).truncate().child(dialog.connection_name.clone()))
                    .child(div().text_size(px(11.0)).text_color(palette.muted).child("/"))
                    .child(div().text_size(px(11.0)).text_color(palette.secondary).truncate().child(dialog.database.clone()))
                    )
                .child(div().px(px(20.0)).pb(px(14.0)).flex().gap(px(12.0)).child(source).child(destination))
                .child(div().px(px(20.0)).flex_1().min_h_0().flex().gap(px(12.0)).child(mapping).child(preview))
                .when_some(dialog.error.clone(), |element, error| element.child(
                    div().mx(px(20.0)).mt(px(10.0)).px(px(12.0)).py(px(9.0)).rounded(px(7.0))
                        .bg(palette.error_bg).border_1().border_color(palette.error_line).flex().items_center().gap(px(8.0))
                        .child(icon("icons/triangle-alert.svg").text_color(palette.danger))
                        .child(div().flex_1().text_size(px(11.5)).text_color(palette.danger).child(error))))
                .child(div().mx(px(20.0)).mt(px(10.0)).mb(px(12.0)).text_size(px(10.5)).text_color(palette.muted)
                    .child("First row = headers. Blank cells → NULL. Formula values come from the saved workbook; numeric display formatting is not imported."))
                .child(div().px(px(20.0)).py(px(13.0)).bg(palette.header).border_t_1().border_color(palette.line)
                    .flex().items_center().gap(px(10.0))
                    .child(div().flex_1().text_size(px(11.0)).text_color(palette.secondary)
                        .child(if busy { "Processing workbook…".into() }
                            else if dialog.sheet.is_some() { format!("{row_count} rows · {selected} columns · {keys} key columns") }
                            else { "Choose a workbook to get started".into() }))
                    .child(Button::new("excel-preview").small().h(px(32.0)).px(px(14.0))
                        .icon(icon("icons/eye.svg")).label("Preview SQL").loading(busy)
                        .disabled(busy || dialog.sheet.is_none()).on_click(cx.listener(|app, _, window, cx| app.preview_excel_sql(window, cx))))
                    .child(Button::new("excel-open-tab").primary().small().h(px(32.0)).px(px(16.0))
                        .label("Open SQL tab").icon(icon("icons/arrow-right.svg"))
                        .disabled(busy || !ready).on_click(cx.listener(|app, _, window, cx| app.open_excel_sql_tab(window, cx))))))
    }
}
