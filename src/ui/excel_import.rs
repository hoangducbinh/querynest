use super::MaxLearningApp;
use crate::{
    excel_import::{
        ColumnMapping, ExcelSheet, SqlImportOptions, SqlMode, generate_sql, read_sheet,
    },
    models::{DbEngine, SqlTab, TableDefinition},
    ui::theme::{MODAL_SCRIM, WorkspacePalette, modal_surface},
};
use gpui::{
    AppContext, Context, Entity, InteractiveElement, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, Subscription, Window, div, prelude::FluentBuilder, px,
    rgba,
};
use gpui_component::{
    Disableable, Selectable, Sizable,
    button::{Button, ButtonVariants},
    checkbox::Checkbox,
    input::{Input, InputEvent, InputState},
    menu::{DropdownMenu, PopupMenuItem},
};
use std::{path::PathBuf, sync::Arc};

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
                    let names = crate::excel_import::sheet_names(&path).unwrap_or_default();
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
            .unwrap_or_else(|| "Choose Excel file…".into());
        let sheet_label = dialog
            .sheet
            .as_ref()
            .map_or("Sheet".into(), |sheet| sheet.name.clone());
        let view = cx.weak_entity();
        let table_view = view.clone();
        div().id("excel-import-modal").absolute().inset_0().occlude().bg(rgba(MODAL_SCRIM))
            .flex().items_center().justify_center()
            .child(modal_surface(palette).w(gpui::relative(0.9)).h(gpui::relative(0.9))
                .max_w(px(1150.0)).p(px(20.0)).flex().flex_col().gap(px(12.0)).overflow_hidden()
                .child(div().flex().justify_between().items_center()
                    .child(div().text_size(px(18.0)).child("Import Excel → SQL"))
                    .child(Button::new("excel-close").ghost().small().label("Close")
                        .on_click(cx.listener(|app, _, window, cx| { app.excel_import = None; app.focus_active_sql_editor(window, cx); cx.notify(); }))))
                .child(div().text_size(px(12.0)).text_color(palette.muted)
                    .child(format!("{} · {} · {}", dialog.connection_name, dialog.database, dialog.engine.label())))
                .child(div().flex().gap(px(8.0))
                    .child(Button::new("excel-file").small().label(file_label).disabled(busy)
                        .on_click(cx.listener(|app, _, window, cx| app.choose_excel_file(window, cx))))
                    .child(Button::new("excel-sheet").small().label(sheet_label).disabled(busy || sheets.is_empty())
                        .dropdown_menu(move |mut menu, _, _| {
                            for name in &sheets {
                                let (app, name) = (view.clone(), name.clone());
                                menu = menu.item(PopupMenuItem::new(name.clone()).on_click(move |_, window, cx| {
                                    let _ = app.update(cx, |app, cx| app.load_excel_sheet(Some(name.clone()), window, cx));
                                }));
                            } menu
                        }))
                    .child(Button::new("excel-tables").small().label("Choose destination table…").disabled(busy || tables.is_empty())
                        .dropdown_menu(move |mut menu, _, _| {
                            for table in tables.iter() {
                                let (app, table) = (table_view.clone(), table.clone());
                                let label = format!("{}.{}", table.schema.as_deref().unwrap_or(""), table.name);
                                menu = menu.item(PopupMenuItem::new(label).on_click(move |_, window, cx| {
                                    let _ = app.update(cx, |app, cx| {
                                        if let Some(dialog) = &mut app.excel_import {
                                            dialog.schema.update(cx, |input, cx| input.set_value(table.schema.clone().unwrap_or_default(), window, cx));
                                            dialog.table.update(cx, |input, cx| input.set_value(table.name.clone(), window, cx));
                                        }
                                        app.map_excel_columns(window, cx);
                                    });
                                }));
                            } menu
                        })))
                .child(div().flex().gap(px(8.0)).items_center()
                    .child(div().w(px(170.0)).child(Input::new(&dialog.schema).small().disabled(busy)))
                    .child(div().flex_1().child(Input::new(&dialog.table).small().disabled(busy)))
                    .children([(SqlMode::Insert, "INSERT"), (SqlMode::Update, "UPDATE")].into_iter().map(|(mode, label)| {
                        Button::new(SharedString::from(format!("excel-mode-{label}"))).small().label(label)
                            .selected(dialog.mode == mode).disabled(busy).on_click(cx.listener(move |app, _, _, cx| {
                                if let Some(dialog) = &mut app.excel_import { dialog.mode = mode; dialog.invalidate(); cx.notify(); }
                            }))
                    })))
                .child(div().text_size(px(11.0)).text_color(palette.muted)
                    .child("First data row = headers. Blank cells → NULL. Formula cells use cached values saved by Excel. Text keeps leading zeros; numeric formatting is not preserved."))
                .child(div().flex_1().min_h_0().flex().gap(px(12.0))
                    .child(div().id("excel-mappings").w(gpui::relative(0.49)).overflow_y_scroll().flex().flex_col().gap(px(6.0))
                        .child(div().text_size(px(12.0)).child(dialog.sheet.as_ref().map_or("Choose a workbook to begin.".into(), |sheet|
                            format!("{} rows · {} columns — include / destination / key / text", sheet.rows.len(), sheet.headers.len()))))
                        .children(dialog.columns.iter().enumerate().map(|(index, column)| {
                            let sheet = dialog.sheet.as_ref().unwrap();
                            let sample = sheet.rows.first().and_then(|(_, row)| row.get(index)).map(|cell| cell.display()).unwrap_or_default();
                            let sample: String = sample.chars().take(70).collect();
                            div().id(("excel-map", index)).p(px(6.0)).border_b_1().border_color(palette.line)
                                .flex().flex_col().gap(px(4.0))
                                .child(div().text_size(px(12.0)).truncate().child(format!("{} · {}", sheet.headers[index], sample)))
                                .child(div().flex().items_center().gap(px(6.0))
                                    .children([(0, column.include), (1, column.key), (2, column.as_text)].into_iter().map(|(kind, checked)| {
                                        Checkbox::new(SharedString::from(format!("excel-{index}-{kind}")))
                                            .small().label(["Use", "Key", "Text"][kind]).checked(checked).disabled(busy)
                                            .on_click(cx.listener(move |app, checked: &bool, _, cx| {
                                                if let Some(dialog) = &mut app.excel_import {
                                                    let column = &mut dialog.columns[index];
                                                    match kind { 0 => column.include = *checked, 1 => column.key = *checked, _ => column.as_text = *checked }
                                                    dialog.invalidate(); cx.notify();
                                                }
                                            }))
                                    }))
                                    .child(div().flex_1().child(Input::new(&column.target).small().disabled(busy || !column.include))))
                        })))
                    .child(div().flex_1().min_w_0().h_full().overflow_hidden()
                        .child(if let Some(preview) = &dialog.preview {
                            Input::new(preview).h_full().font_family("Menlo").text_size(px(12.0)).into_any_element()
                        } else {
                            div().p(px(12.0)).text_size(px(12.0)).text_color(palette.muted)
                                .child("Map columns and click Preview SQL. UPDATE uses all selected key columns and excludes them from SET. No SQL runs automatically.")
                                .into_any_element()
                        })))
                .when_some(dialog.error.clone(), |element, error| element.child(div().text_size(px(12.0)).text_color(palette.danger).child(error)))
                .child(div().flex().justify_end().gap(px(8.0))
                    .child(Button::new("excel-preview").small().label(if busy { "Working…" } else { "Preview SQL" })
                        .disabled(busy || dialog.sheet.is_none()).on_click(cx.listener(|app, _, window, cx| app.preview_excel_sql(window, cx))))
                    .child(Button::new("excel-open-tab").primary().small().label("Open SQL tab")
                        .disabled(busy || dialog.preview.is_none()).on_click(cx.listener(|app, _, window, cx| app.open_excel_sql_tab(window, cx))))))
    }
}
