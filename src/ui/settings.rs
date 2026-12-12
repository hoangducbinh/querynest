use super::{
    MaxLearningApp,
    task_shortcuts::TaskAction,
    theme::{MODAL_SCRIM, WorkspacePalette, modal_surface},
};
use crate::appearance::ThemeChoice;
use gpui::{
    Context, InteractiveElement, IntoElement, ParentElement, StatefulInteractiveElement, Styled,
    Window, div, prelude::FluentBuilder, px, rgba,
};
use gpui_component::{
    Disableable, Icon, Sizable,
    button::{Button, ButtonVariants},
    switch::Switch,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum SettingsPage {
    Workspace,
    Appearance,
    Shortcuts,
    Snippets,
}

impl SettingsPage {
    fn title(self) -> &'static str {
        match self {
            Self::Workspace => "Workspace",
            Self::Appearance => "Appearance",
            Self::Shortcuts => "Keyboard shortcuts",
            Self::Snippets => "SQL snippets",
        }
    }
    fn icon(self) -> &'static str {
        match self {
            Self::Workspace => "icons/columns-2.svg",
            Self::Appearance => "icons/sun.svg",
            Self::Shortcuts => "icons/keyboard.svg",
            Self::Snippets => "icons/braces.svg",
        }
    }
}

impl MaxLearningApp {
    pub(super) fn close_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.shortcut_dialog.is_some() {
            self.close_shortcut_dialog(window, cx);
        } else if self.snippet_dialog.open {
            self.close_snippet_settings(window, cx);
        } else {
            self.settings_page = None;
            self.focus_active_sql_editor(window, cx);
            cx.notify();
        }
    }

    pub(super) fn open_settings_page(
        &mut self,
        page: SettingsPage,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.settings_page == Some(page) {
            return;
        }
        if self.settings_page.is_some() {
            self.close_settings(window, cx);
        }
        match page {
            SettingsPage::Shortcuts => self.run_task_action(TaskAction::Shortcuts, window, cx),
            SettingsPage::Snippets => {
                self.open_snippet_settings(window, cx);
                self.snippet_dialog
                    .filter
                    .update(cx, |input, cx| input.focus(window, cx));
            }
            _ => {
                self.settings_page = Some(page);
                window.focus(&self.settings_focus);
                cx.notify();
            }
        }
    }

    pub(super) fn render_settings(
        &self,
        page: SettingsPage,
        p: WorkspacePalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let nav = div()
            .w(px(196.))
            .flex_shrink_0()
            .bg(p.sidebar)
            .border_r_1()
            .border_color(p.line)
            .p(px(12.))
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(
                div()
                    .px(px(10.))
                    .py(px(18.))
                    .text_size(px(19.))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child("Settings"),
            )
            .children(
                [
                    SettingsPage::Workspace,
                    SettingsPage::Appearance,
                    SettingsPage::Shortcuts,
                    SettingsPage::Snippets,
                ]
                .into_iter()
                .map(|section| {
                    let active = page == section;
                    Button::new(section.title())
                        .ghost()
                        .small()
                        .h(px(36.))
                        .w_full()
                        .justify_start()
                        .icon(Icon::empty().path(section.icon()).size(px(15.)))
                        .label(section.title())
                        .when(active, |b| b.bg(p.accent_soft).text_color(p.accent))
                        .on_click(cx.listener(move |app, _, window, cx| {
                            app.open_settings_page(section, window, cx)
                        }))
                }),
            );
        let body = div()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .flex()
            .flex_col()
            .child(
                div()
                    .px(px(20.))
                    .h(px(64.))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_between()
                    .border_b_1()
                    .border_color(p.subtle_line)
                    .child(
                        div()
                            .text_size(px(20.))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child(page.title()),
                    )
                    .child(
                        Button::new("close-settings")
                            .ghost()
                            .small()
                            .icon(Icon::empty().path("icons/close.svg").size(px(14.)))
                            .tooltip("Close settings · Esc")
                            .on_click(
                                cx.listener(|app, _, window, cx| app.close_settings(window, cx)),
                            ),
                    ),
            )
            .child(match page {
                SettingsPage::Workspace => self.workspace_controls(p, cx).into_any_element(),
                SettingsPage::Appearance => self.theme_choices(p, cx).into_any_element(),
                SettingsPage::Shortcuts => self
                    .shortcut_dialog
                    .as_ref()
                    .map(|dialog| {
                        self.render_shortcut_content(dialog, p, cx)
                            .into_any_element()
                    })
                    .unwrap_or_else(|| gpui::Empty.into_any_element()),
                SettingsPage::Snippets => self
                    .render_snippet_settings_content(p, cx)
                    .into_any_element(),
            });
        div()
            .id("settings-backdrop")
            .absolute()
            .inset_0()
            .occlude()
            .bg(rgba(MODAL_SCRIM))
            .flex()
            .items_center()
            .justify_center()
            .child(
                modal_surface(p)
                    .track_focus(&self.settings_focus)
                    .w(px(944.))
                    .h(px(570.))
                    .max_w(gpui::relative(0.95))
                    .max_h(gpui::relative(0.92))
                    .overflow_hidden()
                    .text_color(p.text)
                    .flex()
                    .child(nav)
                    .child(body),
            )
    }

    fn workspace_controls(&self, p: WorkspacePalette, cx: &mut Context<Self>) -> impl IntoElement {
        let workspace = self.active_workspace();
        let has_tab = self.active_results_tab().is_some();
        let split = workspace
            .and_then(|w| w.sql_layout.as_ref())
            .is_some_and(|l| l.groups.len() > 1);
        let section = |title| {
            div()
                .text_size(px(12.))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(p.secondary)
                .child(title)
        };
        let row = |title, icon, control: gpui::AnyElement| {
            div()
                .px(px(12.))
                .h(px(44.))
                .flex()
                .items_center()
                .gap(px(10.))
                .child(
                    Icon::empty()
                        .path(icon)
                        .size(px(15.))
                        .text_color(p.secondary),
                )
                .child(div().flex_1().text_size(px(13.)).child(title))
                .child(control)
        };
        let group = || {
            div()
                .rounded(px(7.))
                .border_1()
                .border_color(p.line)
                .overflow_hidden()
                .flex()
                .flex_col()
        };
        let workspace_switch = |action, checked, disabled| {
            Switch::new(TaskAction::id(action))
                .small()
                .checked(checked)
                .disabled(disabled)
                .on_click(cx.listener(move |app, _, window, cx| {
                    app.run_task_action(action, window, cx);
                }))
                .into_any_element()
        };
        div()
            .id("workspace-settings")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .p(px(20.))
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(section("Side panels"))
            .child(
                group()
                    .child(row(
                        self.task_shortcut_tooltip(TaskAction::Explorer, "Object Explorer"),
                        "icons/catalog-table.svg",
                        workspace_switch(TaskAction::Explorer, self.explorer_open, false),
                    ))
                    .child(row(
                        self.task_shortcut_tooltip(
                            TaskAction::ConnectionDetails,
                            "Connection details",
                        ),
                        "icons/info.svg",
                        workspace_switch(
                            TaskAction::ConnectionDetails,
                            self.connection_info_open,
                            false,
                        ),
                    )),
            )
            .child(section("SQL editor").mt(px(10.)))
            .child(
                group()
                    .child(row(
                        self.task_shortcut_tooltip(TaskAction::Results, "Show query results"),
                        "icons/panel-bottom.svg",
                        workspace_switch(TaskAction::Results, self.active_results_open(), !has_tab),
                    ))
                    .child(row(
                        self.task_shortcut_tooltip(TaskAction::Split, "Split editor"),
                        "icons/columns-2.svg",
                        workspace_switch(TaskAction::Split, split, !has_tab && !split),
                    )),
            )
            .child(section("Data import").mt(px(10.)))
            .child(
                group().child(row(
                    "Excel to SQL".into(),
                    "icons/file-spreadsheet.svg",
                    Button::new("settings-import")
                        .small()
                        .label("Import Excel…")
                        .disabled(workspace.is_none())
                        .tooltip(if workspace.is_some() {
                            "Create INSERT or UPDATE statements"
                        } else {
                            "Open a workspace to import Excel"
                        })
                        .on_click(cx.listener(|app, _, window, cx| {
                            app.close_settings(window, cx);
                            app.open_excel_import(window, cx);
                        }))
                        .into_any_element(),
                )),
            )
    }

    fn theme_choices(&self, p: WorkspacePalette, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("theme-choices")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .p(px(20.))
            .flex()
            .flex_col()
            .gap(px(12.))
            .children(ThemeChoice::OPTIONS.chunks(3).map(|choices| {
                div()
                    .flex()
                    .gap(px(10.))
                    .children(choices.iter().map(|&(choice, label)| {
                        let preview = WorkspacePalette::from_appearance(&choice.appearance());
                        let active = self.preferences.theme == choice;
                        div()
                            .id(label)
                            .flex_1()
                            .min_w_0()
                            .rounded(px(8.))
                            .overflow_hidden()
                            .border_1()
                            .border_color(if active { p.accent } else { p.line })
                            .cursor_pointer()
                            .hover(|style| style.border_color(p.accent))
                            .child(
                                div()
                                    .bg(preview.surface)
                                    .h(px(78.))
                                    .p(px(12.))
                                    .flex()
                                    .flex_col()
                                    .justify_center()
                                    .font_family(
                                        gpui_component::Theme::global(cx).mono_font_family.clone(),
                                    )
                                    .text_size(px(12.))
                                    .child(div().text_color(preview.accent).child("SELECT *"))
                                    .child(div().text_color(preview.text).child("FROM orders;")),
                            )
                            .child(
                                div()
                                    .px(px(10.))
                                    .h(px(34.))
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .bg(if active { p.accent_soft } else { p.header })
                                    .text_size(px(12.))
                                    .child(label)
                                    .when(active, |r| {
                                        r.child(
                                            Icon::empty()
                                                .path("icons/check.svg")
                                                .size(px(14.))
                                                .text_color(p.accent),
                                        )
                                    }),
                            )
                            .on_click(cx.listener(move |app, _, _, cx| {
                                app.preferences.theme = choice;
                                app.preferences.appearance = choice.appearance();
                                crate::storage::save_preferences(&app.preferences);
                                super::theme::sync_gpui_theme(&app.preferences, cx);
                                cx.refresh_windows();
                            }))
                    }))
                    .children((choices.len()..3).map(|_| div().flex_1()))
            }))
    }
}
