//! SQL snippet editing and persistence.

use super::*;

impl MaxLearningApp {
    pub fn open_snippet_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.shortcut_dialog.is_some() {
            self.close_shortcut_dialog(window, cx);
        }
        self.settings_page = Some(super::settings::SettingsPage::Snippets);
        self.snippet_dialog.open = true;
        self.snippets_changed(window, cx);
    }

    pub(super) fn close_snippet_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.settings_page = None;
        self.snippet_dialog.open = false;
        self.focus_active_sql_editor(window, cx);
        cx.notify();
    }

    pub(super) fn snippets_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = self
            .preferences
            .global_snippets
            .first()
            .map(|snippet| snippet.id.clone())
        {
            self.select_snippet_item(&id, window, cx);
        } else {
            self.add_new_snippet(window, cx);
        }
    }

    pub fn select_snippet_item(
        &mut self,
        snippet_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(snippet) = self
            .preferences
            .global_snippets
            .iter()
            .find(|snippet| snippet.id == snippet_id)
            .cloned()
        else {
            return;
        };
        self.snippet_dialog.selected_id = Some(snippet.id);
        self.snippet_dialog.error = None;
        self.snippet_dialog
            .prefix_input
            .update(cx, |input, cx| input.set_value(snippet.prefix, window, cx));
        self.snippet_dialog
            .body_input
            .update(cx, |input, cx| input.set_value(snippet.body, window, cx));
        cx.notify();
    }

    pub fn add_new_snippet(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.snippet_dialog.selected_id = None;
        self.snippet_dialog.error = None;
        self.snippet_dialog.prefix_input.update(cx, |input, cx| {
            input.set_value("", window, cx);
            input.focus(window, cx);
        });
        self.snippet_dialog
            .body_input
            .update(cx, |input, cx| input.set_value("", window, cx));
        cx.notify();
    }

    pub fn save_selected_snippet(&mut self, cx: &mut Context<Self>) {
        let selected_id = self.snippet_dialog.selected_id.clone();
        let prefix = self
            .snippet_dialog
            .prefix_input
            .read(cx)
            .value()
            .trim()
            .to_owned();
        let body = self.snippet_dialog.body_input.read(cx).value().to_string();
        let mut chars = prefix.chars();
        let error = if !chars
            .next()
            .is_some_and(|ch| ch.is_ascii_alphabetic() || ch == '_')
            || !chars.all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
        {
            Some("Use letters, numbers or underscores and start with a letter or underscore.")
        } else if body.trim().is_empty() {
            Some("Enter the SQL to insert.")
        } else if self.preferences.global_snippets.iter().any(|snippet| {
            selected_id.as_ref() != Some(&snippet.id)
                && snippet.prefix.eq_ignore_ascii_case(&prefix)
        }) {
            Some("This abbreviation is already used in this list.")
        } else {
            None
        };
        self.snippet_dialog.error = error.map(str::to_owned);
        if error.is_some() {
            cx.notify();
            return;
        }

        let snippets = &mut self.preferences.global_snippets;
        if let Some(snippet) = snippets
            .iter_mut()
            .find(|snippet| selected_id.as_ref() == Some(&snippet.id))
        {
            snippet.prefix = prefix;
            snippet.body = body;
        } else {
            let id = format!("snip-{}", Uuid::new_v4());
            snippets.push(SqlSnippet {
                id: id.clone(),
                label: prefix.clone(),
                prefix,
                description: String::new(),
                body,
            });
            self.snippet_dialog.selected_id = Some(id);
        }
        save_preferences(&self.preferences);
        self.set_notification("Saved SQL snippet".into(), cx);
    }

    pub fn delete_selected_snippet(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.snippet_dialog.selected_id.as_ref() else {
            return;
        };
        self.preferences
            .global_snippets
            .retain(|snippet| &snippet.id != id);
        save_preferences(&self.preferences);
        self.snippets_changed(window, cx);
    }
}
