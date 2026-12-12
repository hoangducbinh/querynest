use super::{MaxLearningApp, theme::WorkspacePalette};
use crate::storage::save_preferences;
use gpui::{
    AppContext, Context, Entity, FocusHandle, InteractiveElement, IntoElement, KeyDownEvent,
    ParentElement, StatefulInteractiveElement, Styled, Subscription, Window, div,
    prelude::FluentBuilder, px,
};
use gpui_component::{
    Sizable,
    button::{Button, ButtonVariants},
    input::{InputEvent, InputState},
    menu::{ContextMenuExt, PopupMenuItem},
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum TaskAction {
    NewTab,
    ReopenTab,
    Connection,
    Explorer,
    ConnectionDetails,
    Split,
    Results,
    Files,
    OpenFile,
    OpenFolder,
    CloseFolder,
    Snippets,
    Shortcuts,
}

impl TaskAction {
    const ALL: [Self; 13] = [
        Self::NewTab,
        Self::ReopenTab,
        Self::Connection,
        Self::Explorer,
        Self::ConnectionDetails,
        Self::Split,
        Self::Results,
        Self::Files,
        Self::OpenFile,
        Self::OpenFolder,
        Self::CloseFolder,
        Self::Snippets,
        Self::Shortcuts,
    ];

    pub(super) fn id(self) -> &'static str {
        match self {
            Self::NewTab => "new-sql-tab",
            Self::ReopenTab => "reopen-sql-tab",
            Self::Connection => "connection",
            Self::Explorer => "object-explorer",
            Self::ConnectionDetails => "connection-details",
            Self::Split => "split",
            Self::Results => "results",
            Self::Files => "files",
            Self::OpenFile => "open-sql-file",
            Self::OpenFolder => "open-sql-folder",
            Self::CloseFolder => "close-sql-folder",
            Self::Snippets => "snippets",
            Self::Shortcuts => "shortcuts",
        }
    }

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::NewTab => "New SQL Tab",
            Self::ReopenTab => "Reopen Closed SQL Tab",
            Self::Connection => "Connection settings",
            Self::Explorer => "Show or hide Object Explorer",
            Self::ConnectionDetails => "Show or hide Connection details",
            Self::Split => "Split or merge SQL panes",
            Self::Results => "Show or hide Results",
            Self::Files => "Toggle sidebar visibility",
            Self::OpenFile => "Open File…",
            Self::OpenFolder => "Open Folder…",
            Self::CloseFolder => "Close Folder",
            Self::Snippets => "SQL snippets",
            Self::Shortcuts => "Keyboard shortcuts",
        }
    }

    fn default_binding(self) -> &'static str {
        let (macos, other) = match self {
            Self::NewTab => ("cmd-n", "ctrl-n"),
            Self::ReopenTab => ("cmd-shift-t", "ctrl-shift-t"),
            Self::Connection => ("alt-cmd-2", "ctrl-alt-2"),
            Self::Explorer => ("cmd-shift-e", "ctrl-shift-e"),
            Self::ConnectionDetails => ("alt-cmd-4", "ctrl-alt-4"),
            Self::Split => (r"cmd-\", r"ctrl-\"),
            Self::Results => ("cmd-j", "ctrl-j"),
            Self::Files => ("cmd-b", "ctrl-b"),
            Self::OpenFile => ("cmd-o", "ctrl-o"),
            Self::OpenFolder => ("", "ctrl-k ctrl-o"),
            Self::CloseFolder => ("cmd-k f", "ctrl-k f"),
            Self::Snippets => ("alt-cmd-6", "ctrl-alt-6"),
            Self::Shortcuts => ("alt-cmd-8", "ctrl-alt-8"),
        };
        if cfg!(target_os = "macos") {
            macos
        } else {
            other
        }
    }
}

pub(super) struct ShortcutDialog {
    focus: FocusHandle,
    previous_focus: Option<FocusHandle>,
    filter: Entity<InputState>,
    _filter_subscription: Subscription,
    recording: Option<TaskAction>,
    error: Option<String>,
}

impl MaxLearningApp {
    fn task_binding(&self, action: TaskAction) -> &str {
        let overrides = &self.preferences.task_shortcuts;
        if let Some(binding) = overrides.get(action.id()) {
            return binding;
        }
        let default = action.default_binding();
        if TaskAction::ALL.iter().any(|action| {
            overrides
                .get(action.id())
                .is_some_and(|binding| binding == default)
        }) {
            return "";
        }
        default
    }

    pub(super) fn task_shortcut_tooltip(&self, action: TaskAction, label: &str) -> String {
        let binding = self.task_binding(action);
        if binding.is_empty() {
            return label.to_owned();
        }
        format!("{label} ({})", display_binding(binding))
    }

    pub(super) fn run_task_action(
        &mut self,
        action: TaskAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.settings_page == Some(super::settings::SettingsPage::Workspace)
            && matches!(action, TaskAction::Split)
        {
            self.close_settings(window, cx);
        }
        match action {
            TaskAction::NewTab => {
                if let Some(id) = self.active_workspace_id.clone() {
                    self.create_new_sql_tab_for_workspace(&id, window, cx);
                }
            }
            TaskAction::ReopenTab => self.reopen_closed_sql_tab(window, cx),
            TaskAction::Connection => self.open_active_connection_settings(window, cx),
            TaskAction::Explorer | TaskAction::Files => {
                self.explorer_open = !self.explorer_open;
                if self.explorer_open {
                    self.connection_info_open = false;
                }
                cx.notify();
            }
            TaskAction::ConnectionDetails => {
                self.connection_info_open = !self.connection_info_open;
                if self.connection_info_open {
                    self.explorer_open = false;
                }
                cx.notify();
            }
            TaskAction::Split => self.toggle_split_sql_editor(window, cx),
            TaskAction::Results => self.toggle_active_results(cx),
            TaskAction::OpenFile => self.choose_sql_file(window, cx),
            TaskAction::OpenFolder => self.choose_and_load_sql_folder(window, cx),
            TaskAction::CloseFolder => self.close_sql_folder(window, cx),
            TaskAction::Snippets => self.open_snippet_settings(window, cx),
            TaskAction::Shortcuts => {
                if self.shortcut_dialog.is_some() {
                    self.close_shortcut_dialog(window, cx);
                    return;
                }
                if self.snippet_dialog.open {
                    self.close_snippet_settings(window, cx);
                }
                let focus = cx.focus_handle();
                let previous_focus = window.focused(cx);
                let filter = cx.new(|cx| {
                    InputState::new(window, cx).placeholder("Search commands or shortcuts")
                });
                let filter_subscription = cx.subscribe(&filter, |_, _, event: &InputEvent, cx| {
                    if matches!(event, InputEvent::Change) {
                        cx.notify();
                    }
                });
                filter.update(cx, |input, cx| input.focus(window, cx));
                self.settings_page = Some(super::settings::SettingsPage::Shortcuts);
                self.shortcut_dialog = Some(ShortcutDialog {
                    focus,
                    previous_focus,
                    filter,
                    _filter_subscription: filter_subscription,
                    recording: None,
                    error: None,
                });
                cx.notify();
            }
        }
    }

    pub(super) fn handle_workspace_switch_shortcut(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.task_chord = None;
        let key = event.keystroke.unparse();
        let Some(action) = [
            TaskAction::Explorer,
            TaskAction::ConnectionDetails,
            TaskAction::Files,
            TaskAction::Results,
            TaskAction::Split,
        ]
        .into_iter()
        .find(|&action| !key.is_empty() && self.task_binding(action) == key) else {
            return false;
        };
        if !event.is_held {
            self.run_task_action(action, window, cx);
        }
        true
    }

    pub(super) fn handle_task_shortcut(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let key = event.keystroke.unparse();
        let prefix = if cfg!(target_os = "macos") {
            "cmd-k"
        } else {
            "ctrl-k"
        };
        if self
            .task_chord
            .take()
            .is_some_and(|start| start.elapsed().as_secs() < 5)
        {
            if key == prefix {
                self.task_chord = Some(std::time::Instant::now());
            } else if !event.is_held {
                let chord = format!("{prefix} {key}");
                if let Some(action) = TaskAction::ALL
                    .into_iter()
                    .find(|&action| self.task_binding(action) == chord)
                {
                    self.run_task_action(action, window, cx);
                }
            }
            return true;
        }
        if key == prefix
            && TaskAction::ALL.into_iter().any(|action| {
                self.task_binding(action)
                    .split_once(' ')
                    .is_some_and(|(first, _)| first == prefix)
            })
        {
            if !event.is_held {
                self.task_chord = Some(std::time::Instant::now());
            }
            return true;
        }
        let Some(action) = TaskAction::ALL
            .into_iter()
            .find(|&action| !key.is_empty() && self.task_binding(action) == key)
        else {
            return false;
        };
        if !event.is_held {
            #[cfg(target_os = "macos")]
            if action == TaskAction::OpenFile && key == "cmd-o" {
                self.choose_sql_path(window, cx);
                return true;
            }
            self.run_task_action(action, window, cx);
        }
        true
    }

    pub(super) fn close_shortcut_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.settings_page = None;
        if let Some(previous) = self
            .shortcut_dialog
            .take()
            .and_then(|dialog| dialog.previous_focus)
        {
            window.focus(&previous);
        }
        cx.notify();
    }

    fn record_task_shortcut(
        &mut self,
        action: TaskAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(dialog) = &mut self.shortcut_dialog {
            dialog.recording = Some(action);
            dialog.error = None;
            window.focus(&dialog.focus);
            cx.notify();
        }
    }

    fn update_task_binding(
        &mut self,
        action: TaskAction,
        binding: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if let Some(binding) = binding {
            self.preferences
                .task_shortcuts
                .insert(action.id().into(), binding);
        } else {
            self.preferences.task_shortcuts.remove(action.id());
        }
        if let Some(dialog) = &mut self.shortcut_dialog {
            dialog.recording = None;
            dialog.error = None;
        }
        save_preferences(&self.preferences);
        cx.notify();
    }

    pub(super) fn handle_shortcut_dialog_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(panel) = &self.shortcut_dialog else {
            return false;
        };
        let recording = panel.recording;
        let key = event.keystroke.key.as_str();
        if key == "escape" && !event.is_held {
            if recording.is_some() {
                if let Some(dialog) = &mut self.shortcut_dialog {
                    dialog.recording = None;
                    dialog.error = None;
                }
                cx.notify();
            } else {
                self.close_shortcut_dialog(window, cx);
            }
            return true;
        }
        let Some(action) = recording else {
            return false;
        };
        if event.is_held {
            return true;
        }
        let modifiers = &event.keystroke.modifiers;
        let binding = event.keystroke.unparse();
        if matches!(key, "backspace" | "delete") && !modifiers.modified() {
            self.update_task_binding(action, Some(String::new()), cx);
            return true;
        }
        let error = if !(modifiers.control || modifiers.platform || modifiers.alt) {
            Some("Include Cmd, Ctrl, or Alt in the shortcut.".to_owned())
        } else if reserved_shortcut(&event.keystroke) {
            Some("That shortcut is reserved for another app command.".to_owned())
        } else {
            self.binding_conflict(action, &binding)
        };
        if let Some(error) = error {
            if let Some(dialog) = &mut self.shortcut_dialog {
                dialog.error = Some(error);
            }
            cx.notify();
        } else {
            self.update_task_binding(action, Some(binding), cx);
        }
        true
    }

    fn binding_conflict(&self, action: TaskAction, binding: &str) -> Option<String> {
        TaskAction::ALL
            .into_iter()
            .find(|&other| other != action && self.task_binding(other) == binding)
            .map(|other| format!("Already used by {}.", other.label()))
    }

    fn reset_task_binding(&mut self, action: TaskAction, cx: &mut Context<Self>) {
        let default = action.default_binding();
        if !default.is_empty()
            && let Some(error) = self.binding_conflict(action, default)
        {
            if let Some(dialog) = &mut self.shortcut_dialog {
                dialog.error = Some(error);
            }
            cx.notify();
        } else {
            self.update_task_binding(action, None, cx);
        }
    }

    pub(super) fn render_shortcut_content(
        &self,
        dialog: &ShortcutDialog,
        palette: WorkspacePalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let query = dialog.filter.read(cx).value().trim().to_lowercase();
        let actions: Vec<_> = TaskAction::ALL
            .into_iter()
            .filter(|&action| {
                let binding = self.task_binding(action);
                action.label().to_lowercase().contains(&query)
                    || binding.contains(&query)
                    || display_binding(binding).to_lowercase().contains(&query)
            })
            .collect();

        div()
            .track_focus(&dialog.focus)
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .p(px(14.0))
            .gap(px(10.0))
            .child(super::theme::text_field(&dialog.filter).shadow_none())
            .child(
                div()
                    .px(px(12.0))
                    .py(px(8.0))
                    .bg(palette.header)
                    .rounded(px(4.0))
                    .flex()
                    .items_center()
                    .justify_between()
                    .text_size(px(10.5))
                    .text_color(palette.muted)
                    .child(format!("Commands ({})", actions.len()))
                    .child(div().w(px(200.0)).child("Shortcut")),
            )
            .child(
                div()
                    .id("shortcut-command-list")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .when(actions.is_empty(), |list| {
                        list.child(
                            div()
                                .py(px(16.0))
                                .text_size(px(12.0))
                                .text_color(palette.muted)
                                .child("No matching shortcuts"),
                        )
                    })
                    .children(actions.into_iter().map(|action| {
                        let editing = dialog.recording == Some(action);
                        let modified = self.preferences.task_shortcuts.contains_key(action.id());
                        let raw_binding = self.task_binding(action);
                        let assigned = !raw_binding.is_empty();
                        let app = cx.weak_entity();

                        let row = div()
                            .id("shortcut-row")
                            .flex()
                            .h(px(36.0))
                            .cursor_pointer()
                            .items_center()
                            .justify_between()
                            .gap(px(6.0))
                            .px(px(12.0))
                            .text_size(px(12.5))
                            .when(editing, |row| row.bg(palette.accent_soft))
                            .hover(|row| row.bg(palette.hover))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.record_task_shortcut(action, window, cx);
                            }))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_color(palette.text)
                                    .child(action.label()),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .flex()
                                    .items_center()
                                    .gap(px(4.0))
                                    .child(
                                        div()
                                            .px(px(8.0))
                                            .py(px(2.0))
                                            .rounded(px(4.0))
                                            .when(!editing && assigned, |label| {
                                                label
                                                    .bg(palette.header)
                                                    .border_1()
                                                    .border_color(palette.line)
                                            })
                                            .font_family(
                                                gpui_component::Theme::global(cx)
                                                    .mono_font_family
                                                    .clone(),
                                            )
                                            .text_size(px(11.0))
                                            .text_color(if editing {
                                                palette.secondary
                                            } else if assigned {
                                                palette.secondary
                                            } else {
                                                palette.muted
                                            })
                                            .child(if editing {
                                                "Press keys…".to_owned()
                                            } else {
                                                display_binding(raw_binding)
                                            }),
                                    )
                                    .child(
                                        div()
                                            .w(px(48.0))
                                            .text_center()
                                            .text_xs()
                                            .text_color(palette.secondary)
                                            .child(if editing { "" } else { "Edit" }),
                                    ),
                            );
                        div()
                            .id(action.id())
                            .child(row.context_menu(move |menu, _, _| {
                                let change = app.clone();
                                let remove = app.clone();
                                let reset = app.clone();
                                menu.item(PopupMenuItem::new("Change shortcut…").on_click(
                                    move |_, window, cx| {
                                        let change = change.clone();
                                        window.defer(cx, move |window, cx| {
                                            let _ = change.update(cx, |this, cx| {
                                                this.record_task_shortcut(action, window, cx);
                                            });
                                        });
                                    },
                                ))
                                .item(
                                    PopupMenuItem::new("Remove shortcut")
                                        .disabled(!assigned)
                                        .on_click(move |_, _, cx| {
                                            let _ = remove.update(cx, |this, cx| {
                                                this.update_task_binding(
                                                    action,
                                                    Some(String::new()),
                                                    cx,
                                                );
                                            });
                                        }),
                                )
                                .item(
                                    PopupMenuItem::new("Reset to default")
                                        .disabled(!modified)
                                        .on_click(move |_, _, cx| {
                                            let _ = reset.update(cx, |this, cx| {
                                                this.reset_task_binding(action, cx);
                                            });
                                        }),
                                )
                            }))
                    })),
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
                    .pt(px(2.0))
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        Button::new("reset-task-shortcuts")
                            .ghost()
                            .small()
                            .h(px(28.0))
                            .label("Reset defaults")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.preferences.task_shortcuts.clear();
                                if let Some(dialog) = &mut this.shortcut_dialog {
                                    dialog.recording = None;
                                    dialog.error = None;
                                }
                                save_preferences(&this.preferences);
                                cx.notify();
                            })),
                    ),
            )
    }
}

fn reserved_shortcut(keystroke: &gpui::Keystroke) -> bool {
    let modifiers = &keystroke.modifiers;
    let key = keystroke.key.as_str();
    key == "f5"
        || (modifiers.platform || modifiers.control)
            && (matches!(key, "enter" | "k" | "q" | "/")
                || !modifiers.alt && !modifiers.shift && key == "w"
                || !modifiers.alt && !modifiers.shift && matches!(key, "f" | "g" | "h")
                || !modifiers.alt && matches!(key, "a" | "c" | "v" | "x" | "y" | "z"))
}

fn split_binding_caps(binding: &str) -> Vec<String> {
    if binding.is_empty() {
        return Vec::new();
    }
    let (modifiers, key) = if let Some(modifiers) = binding.strip_suffix("--") {
        (modifiers, "-")
    } else {
        binding.rsplit_once('-').unwrap_or(("", binding))
    };
    modifiers
        .split_terminator('-')
        .map(|part| match part {
            "cmd" => "Cmd".into(),
            "ctrl" => "Ctrl".into(),
            "alt" if cfg!(target_os = "macos") => "Option".into(),
            "alt" => "Alt".into(),
            "shift" => "Shift".into(),
            _ => part.to_ascii_uppercase(),
        })
        .chain(std::iter::once(key.to_ascii_uppercase()))
        .collect()
}

fn display_binding(binding: &str) -> String {
    if binding.is_empty() {
        return "Unassigned".into();
    }
    binding
        .split_whitespace()
        .map(|stroke| split_binding_caps(stroke).join("+"))
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_unique_and_match_recorded_keystrokes() {
        let mut seen = std::collections::HashSet::new();
        for action in TaskAction::ALL {
            let binding = action.default_binding();
            if binding.is_empty() {
                continue;
            }
            assert!(seen.insert(binding));
            for stroke in binding.split_whitespace() {
                let key = gpui::Keystroke::parse(stroke).unwrap();
                assert_eq!(key.unparse(), stroke);
                if !binding.contains(' ') {
                    assert!(!reserved_shortcut(&key));
                }
            }
        }
        assert!(reserved_shortcut(
            &gpui::Keystroke::parse("ctrl-c").unwrap()
        ));
        assert_eq!(display_binding("ctrl--"), "Ctrl+-");
        assert_eq!(display_binding("cmd-k f"), "Cmd+K F");
        assert_eq!(display_binding("ctrl-k ctrl-o"), "Ctrl+K Ctrl+O");
    }
}
