use super::{MaxLearningApp, result_selection::CellRect, theme};
use crate::{
    models::{DbEngine, SqlExecutionResult},
    sql::{
        excel_import::SqlMode,
        result_copy::{ResultCopyOptions, generate_sql, source_table},
    },
};
use gpui::{
    AppContext, ClipboardItem, Context, Entity, FocusHandle, InteractiveElement, IntoElement,
    ParentElement, StatefulInteractiveElement, Styled, Window, div, prelude::FluentBuilder, px,
    rgba,
};
use gpui_component::{
    Sizable,
    button::{Button, ButtonVariants},
    checkbox::Checkbox,
    input::InputState,
};
use std::{collections::BTreeSet, sync::Arc};

pub(super) struct ResultCopyDialog {
    result: Arc<SqlExecutionResult>,
    set_index: usize,
    selection: CellRect,
    mode: SqlMode,
    engine: DbEngine,
    schema: Entity<InputState>,
    table: Entity<InputState>,
    keys: BTreeSet<usize>,
    previous_focus: Option<FocusHandle>,
    error: Option<String>,
}

impl MaxLearningApp {
    pub(super) fn open_result_copy(
        &mut self,
        result: Arc<SqlExecutionResult>,
        set_index: usize,
        selection: CellRect,
        engine: DbEngine,
        mode: SqlMode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (schema, table) = result.result_sets[set_index]
            .sql
            .as_deref()
            .and_then(|sql| source_table(sql, engine))
            .unwrap_or_default();
        let schema = cx.new(|cx| InputState::new(window, cx).default_value(schema));
        let table = cx.new(|cx| InputState::new(window, cx).default_value(table));
        let previous_focus = window.focused(cx);
        table.update(cx, |input, cx| input.focus(window, cx));
        self.result_copy = Some(ResultCopyDialog {
            result,
            set_index,
            selection,
            mode,
            engine,
            schema,
            table,
            keys: BTreeSet::new(),
            previous_focus,
            error: None,
        });
        cx.notify();
    }

    pub(super) fn dismiss_result_copy(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(focus) = self
            .result_copy
            .take()
            .and_then(|dialog| dialog.previous_focus)
        {
            window.focus(&focus);
        }
        cx.notify();
    }

    pub(super) fn copy_result_sql(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(dialog) = &self.result_copy else {
            return;
        };
        let schema = dialog.schema.read(cx).value();
        let table = dialog.table.read(cx).value();
        let keys: Vec<_> = dialog.keys.iter().copied().collect();
        let result = generate_sql(
            &dialog.result.result_sets[dialog.set_index],
            ResultCopyOptions {
                engine: dialog.engine,
                mode: dialog.mode,
                schema: &schema,
                table: &table,
                rows: dialog.selection.rows.clone(),
                columns: dialog.selection.columns.clone(),
                keys: &keys,
            },
        );
        match result {
            Ok(sql) => {
                cx.write_to_clipboard(ClipboardItem::new_string(sql));
                self.dismiss_result_copy(window, cx);
                self.set_notification("SQL copied to clipboard.".into(), cx);
            }
            Err(error) => {
                if let Some(dialog) = &mut self.result_copy {
                    dialog.error = Some(error);
                }
                cx.notify();
            }
        }
    }

    pub(super) fn render_result_copy(
        &self,
        dialog: &ResultCopyDialog,
        palette: theme::WorkspacePalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let update = dialog.mode == SqlMode::Update;
        let set = &dialog.result.result_sets[dialog.set_index];
        let field = |label, input: &Entity<InputState>| {
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(div().text_sm().text_color(palette.secondary).child(label))
                .child(theme::text_field(input).w_full())
        };
        div()
            .id("result-copy-dialog")
            .absolute()
            .inset_0()
            .occlude()
            .bg(rgba(theme::MODAL_SCRIM))
            .flex()
            .items_center()
            .justify_center()
            .child(
                theme::modal_surface(palette)
                    .w(px(380.))
                    .max_w(gpui::relative(0.92))
                    .max_h(gpui::relative(0.9))
                    .p(px(16.))
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .child(
                        div()
                            .text_size(px(16.))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child(if update {
                                "Copy as UPDATE"
                            } else {
                                "Copy as INSERT"
                            }),
                    )
                    .child(
                        div()
                            .flex()
                            .gap(px(8.))
                            .child(field("Schema (optional)", &dialog.schema))
                            .child(field("Table", &dialog.table)),
                    )
                    .when(update, |modal| {
                        modal.child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(6.))
                                .min_h_0()
                                .child(
                                    div()
                                        .text_sm()
                                        .text_color(palette.secondary)
                                        .child("Choose unique WHERE keys"),
                                )
                                .child(
                                    div()
                                        .id("result-copy-keys")
                                        .flex()
                                        .flex_col()
                                        .gap(px(4.))
                                        .max_h(px(128.))
                                        .overflow_y_scroll()
                                        .children(set.columns.iter().enumerate().map(
                                            |(index, name)| {
                                                Checkbox::new(("result-copy-key", index))
                                                    .label(name.clone())
                                                    .checked(dialog.keys.contains(&index))
                                                    .on_click(cx.listener(
                                                        move |app, checked, _, cx| {
                                                            if let Some(dialog) =
                                                                &mut app.result_copy
                                                            {
                                                                if *checked {
                                                                    dialog.keys.insert(index);
                                                                } else {
                                                                    dialog.keys.remove(&index);
                                                                }
                                                                dialog.error = None;
                                                                cx.notify();
                                                            }
                                                        },
                                                    ))
                                            },
                                        )),
                                ),
                        )
                    })
                    .when_some(dialog.error.clone(), |modal, error| {
                        modal.child(div().text_sm().text_color(palette.danger).child(error))
                    })
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .gap(px(8.))
                            .child(
                                Button::new("cancel-result-copy")
                                    .ghost()
                                    .small()
                                    .label("Cancel")
                                    .on_click(cx.listener(|app, _, window, cx| {
                                        app.dismiss_result_copy(window, cx)
                                    })),
                            )
                            .child(
                                Button::new("confirm-result-copy")
                                    .primary()
                                    .small()
                                    .label("Copy")
                                    .on_click(cx.listener(|app, _, window, cx| {
                                        app.copy_result_sql(window, cx)
                                    })),
                            ),
                    ),
            )
    }
}
