use super::{MaxLearningApp, theme::{MODAL_SCRIM, WorkspacePalette, modal_surface}};
use crate::storage::save_preferences;
use gpui::{
    AppContext, Context, Entity, FocusHandle, InteractiveElement, IntoElement, KeyDownEvent,
    ParentElement, StatefulInteractiveElement, Styled, Subscription, Window, div,
    prelude::FluentBuilder, px,
};
use gpui_component::{
    Icon, Sizable,
    button::{Button, ButtonVariants},
    input::{Input, InputEvent, InputState},
    menu::{ContextMenuExt, PopupMenuItem},
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum TaskAction {
    NewTab,
    ReopenTab,
    Connection,
    Split,
    Results,
    Files,
    Snippets,
    Appearance,
    Shortcuts,
}

impl TaskAction {
    const ALL: [Self; 9] = [
        Self::NewTab,
        Self::ReopenTab,
        Self::Connection,
        Self::Split,
        Self::Results,
        Self::Files,
        Self::Snippets,
        Self::Appearance,
        Self::Shortcuts,
    ];

    pub(super) fn id(self) -> &'static str {
        match self {
            Self::NewTab => "new-sql-tab",
            Self::ReopenTab => "reopen-sql-tab",
            Self::Connection => "connection",
            Self::Split => "split",
            Self::Results => "results",
            Self::Files => "files",
            Self::Snippets => "snippets",
            Self::Appearance => "appearance",
            Self::Shortcuts => "shortcuts",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::NewTab => "New SQL Tab",
            Self::ReopenTab => "Reopen Closed SQL Tab",
            Self::Connection => "Connection settings",
            Self::Split => "Split or merge SQL panes",
            Self::Results => "Show or hide Results",
            Self::Files => "Open SQL Folder",
            Self::Snippets => "SQL snippets",
            Self::Appearance => "Switch light or dark theme",
            Self::Shortcuts => "Keyboard shortcuts",
        }
    }

    fn default_binding(self) -> &'static str {
        let bindings = if cfg!(target_os = "macos") {
            [
                "cmd-n",
                "cmd-shift-t",
                "alt-cmd-2",
                "alt-cmd-3",
                "cmd-j",
                "cmd-o",
                "alt-cmd-6",
                "alt-cmd-8",
                "alt-cmd-9",
            ]
        } else {
            [
                "ctrl-n",
                "ctrl-shift-t",
                "ctrl-alt-2",
                "ctrl-alt-3",
                "ctrl-j",
                "ctrl-o",
                "ctrl-alt-6",
                "ctrl-alt-8",
                "ctrl-alt-9",
            ]
        };
        bindings[self as usize]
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
        match action {
            TaskAction::NewTab => {
                if let Some(id) = self.active_workspace_id.clone() {
                    self.create_new_sql_tab_for_workspace(&id, window, cx);
                }
            }
            TaskAction::ReopenTab => self.reopen_closed_sql_tab(window, cx),
            TaskAction::Connection => self.open_active_connection_settings(window, cx),
            TaskAction::Split => self.toggle_split_sql_editor(window, cx),
            TaskAction::Results => self.toggle_active_results(cx),
            TaskAction::Files => self.open_sql_folder_panel(window, cx),
            TaskAction::Snippets => self.open_snippet_settings(window, cx),
            TaskAction::Appearance => self.toggle_dark_mode(cx),
            TaskAction::Shortcuts => {
                if self.shortcut_dialog.is_some() {
                    self.close_shortcut_dialog(window, cx);
                    return;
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

    pub(super) fn handle_task_shortcut(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let modifiers = &event.keystroke.modifiers;
        if !(modifiers.control || modifiers.platform || modifiers.alt) {
            return false;
        }
        let key = event.keystroke.unparse();
        let Some(action) = TaskAction::ALL
            .into_iter()
            .find(|&action| self.task_binding(action) == key)
        else {
            return false;
        };
        if !event.is_held {
            self.run_task_action(action, window, cx);
        }
        true
    }

    fn close_shortcut_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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
        if let Some(error) = self.binding_conflict(action, action.default_binding()) {
            if let Some(dialog) = &mut self.shortcut_dialog {
                dialog.error = Some(error);
            }
            cx.notify();
        } else {
            self.update_task_binding(action, None, cx);
        }
    }

    pub(super) fn render_shortcut_dialog(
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
            .id("task-shortcuts-backdrop")
            .absolute()
            .inset_0()
            .occlude()
            .bg(gpui::rgba(MODAL_SCRIM))
            .flex()
            .items_center()
            .justify_center()
            .child(
                modal_surface(palette)
                    .track_focus(&dialog.focus)
                    .w(px(500.0))
                    .max_w(gpui::relative(0.92))
                    .max_h(px(460.0))
                    .overflow_hidden()
                    .p(px(16.0))
                    .flex()
                    .flex_col()
                    .gap(px(10.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_size(px(14.5))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(palette.text)
                                    .child("Keyboard Shortcuts"),
                            )
                            .child(
                                Button::new("close-task-shortcuts")
                                    .ghost()
                                    .xsmall()
                                    .icon(Icon::empty().path("icons/close.svg").size(px(12.5)))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.close_shortcut_dialog(window, cx);
                                    })),
                            ),
                    )
                    .child(
                        Input::new(&dialog.filter)
                            .small()
                            .h(px(32.0))
                            .px(px(10.0))
                            .py_0()
                            .rounded(super::theme::CONTROL_RADIUS)
                            .shadow_none(),
                    )
                    .child(
                        div()
                            .id("shortcut-command-list")
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .border_t_1()
                            .border_color(palette.subtle_line)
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
                                let modified =
                                    self.preferences.task_shortcuts.contains_key(action.id());
                                let raw_binding = self.task_binding(action);
                                let assigned = !raw_binding.is_empty();
                                let app = cx.weak_entity();

                                let row = div()
                                    .id("shortcut-row")
                                    .flex()
                                    .h(px(34.0))
                                    .items_center()
                                    .justify_between()
                                    .gap(px(10.0))
                                    .px(px(6.0))
                                    .border_b_1()
                                    .border_color(palette.subtle_line)
                                    .text_size(px(12.5))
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
                                                    .bg(if editing {
                                                        palette.accent_soft
                                                    } else {
                                                        palette.header
                                                    })
                                                    .border_1()
                                                    .border_color(if editing {
                                                        palette.input_focus
                                                    } else {
                                                        palette.subtle_line
                                                    })
                                                    .font_family("Menlo")
                                                    .text_size(px(11.0))
                                                    .text_color(if editing {
                                                        palette.input_focus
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
                                            .when(modified, |el| {
                                                el.child(
                                                    Button::new(("reset-single", action as usize))
                                                        .ghost()
                                                        .xsmall()
                                                        .icon(
                                                            Icon::empty()
                                                                .path("icons/rotate-ccw.svg")
                                                                .size(px(11.0)),
                                                        )
                                                        .tooltip("Reset")
                                                        .on_click(cx.listener(
                                                            move |this, _, _, cx| {
                                                                cx.stop_propagation();
                                                                this.reset_task_binding(action, cx);
                                                            },
                                                        )),
                                                )
                                            }),
                                    );
                                div().id(action.id()).child(row.context_menu(
                                    move |menu, _, _| {
                                        let change = app.clone();
                                        let remove = app.clone();
                                        let reset = app.clone();
                                        menu.item(
                                            PopupMenuItem::new("Change shortcut…").on_click(
                                                move |_, window, cx| {
                                                    let change = change.clone();
                                                    window.defer(cx, move |window, cx| {
                                                        let _ = change.update(cx, |this, cx| {
                                                            this.record_task_shortcut(
                                                                action, window, cx,
                                                            );
                                                        });
                                                    });
                                                },
                                            ),
                                        )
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
                                    },
                                ))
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
                            )
                            .child(
                                Button::new("done-task-shortcuts")
                                    .small()
                                    .primary()
                                    .h(px(28.0))
                                    .px(px(14.0))
                                    .label("Done")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.close_shortcut_dialog(window, cx);
                                    })),
                            ),
                    ),
            )
    }
}

fn reserved_shortcut(keystroke: &gpui::Keystroke) -> bool {
    let modifiers = &keystroke.modifiers;
    let key = keystroke.key.as_str();
    key == "f5"
        || (modifiers.platform || modifiers.control)
            && (matches!(key, "enter" | "k" | "q" | "w" | "/")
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
    split_binding_caps(binding).join("+")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_unique_and_match_recorded_keystrokes() {
        let mut seen = std::collections::HashSet::new();
        for action in TaskAction::ALL {
            let binding = action.default_binding();
            let key = gpui::Keystroke::parse(binding).unwrap();
            assert!(seen.insert(binding));
            assert_eq!(key.unparse(), binding);
            assert!(!reserved_shortcut(&key));
        }
        assert!(reserved_shortcut(
            &gpui::Keystroke::parse("ctrl-c").unwrap()
        ));
        assert_eq!(display_binding("ctrl--"), "Ctrl+-");
    }
}
