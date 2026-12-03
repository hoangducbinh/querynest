//! Editor focus, find, and go-to-line navigation.

use super::*;

impl MaxLearningApp {
    pub(super) fn handle_sql_navigation_shortcut(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let key = event.keystroke.key.as_str();
        let modifiers = &event.keystroke.modifiers;
        if !(modifiers.platform || modifiers.control)
            || modifiers.alt
            || modifiers.shift
            || !matches!(key, "f" | "h" | "g")
        {
            return false;
        }
        let Some(editor) = self
            .active_results_tab()
            .and_then(|(_, tab)| self.sql_editors.get(&tab.id))
            .cloned()
        else {
            return false;
        };
        if event.is_held {
            return true;
        }
        if key == "g" {
            let input = cx.new(|cx| InputState::new(window, cx).placeholder("Line number"));
            input.update(cx, |input, cx| input.focus(window, cx));
            self.go_to_line = Some(GoToLineDialog {
                editor,
                input,
                error: false,
            });
            cx.notify();
        } else {
            editor.update(cx, |state, cx| state.open_search(key == "h", window, cx));
        }
        true
    }

    pub(super) fn dismiss_go_to_line(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(dialog) = self.go_to_line.take() {
            dialog
                .editor
                .update(cx, |editor, cx| editor.focus(window, cx));
            cx.notify();
        }
    }

    pub(super) fn submit_go_to_line(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(dialog) = &mut self.go_to_line else {
            return;
        };
        let line_count = dialog.editor.read(cx).text().len_lines(ropey::LineType::LF);
        let line = dialog
            .input
            .read(cx)
            .value()
            .trim()
            .parse::<u32>()
            .ok()
            .filter(|line| *line > 0 && (*line as usize) <= line_count);
        if let Some(line) = line {
            let editor = dialog.editor.clone();
            self.go_to_line = None;
            editor.update(cx, |editor, cx| {
                editor.set_cursor_position(Position::new(line - 1, 0), window, cx);
            });
        } else {
            dialog.error = true;
        }
        cx.notify();
    }

    pub(super) fn focus_active_sql_editor(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((_, tab)) = self.active_results_tab()
            && let Some(editor) = self.sql_editors.get(&tab.id)
        {
            editor.update(cx, |editor, cx| editor.focus(window, cx));
        }
    }
}
