//! Root workspace rendering and window event handling.

use super::*;

impl Render for MaxLearningApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = WorkspacePalette::from_appearance(&self.preferences.appearance);

        div()
            .id("max-learning-root")
            .font_family(self.preferences.appearance.ui_font.clone())
            .text_size(px(13.0))
            .size_full()
            .bg(palette.bg)
            .text_color(palette.text)
            .flex()
            .flex_col()
            .overflow_hidden()
            .on_mouse_move(
                cx.listener(|this, event: &gpui::MouseMoveEvent, window, cx| {
                    if this.resizing_results.is_none()
                        && this.resizing_sql_panes.is_none()
                        && this.resizing_stacked_result.is_none()
                        && this.dragging_stack_scroll.is_none()
                    {
                        return;
                    }
                    // Safety guard: if the left mouse button was released outside the window,
                    // immediately end any active splitter or scrollbar drag.
                    if event.pressed_button != Some(MouseButton::Left) {
                        this.finish_results_resize();
                        this.resizing_stacked_result = None;
                        this.dragging_stack_scroll = None;
                        this.finish_sql_pane_resize();
                        cx.notify();
                        return;
                    }
                    if let Some(resize) = &this.resizing_sql_panes {
                        let delta_x = f32::from(event.position.x) - resize.start_x;
                        let min = sql_workspace::SQL_PANE_MIN_RATIO;
                        let ratio = (resize.start_ratio + delta_x / resize.pane_width)
                            .clamp(min, 1.0 - min);
                        if let Some(layout) = this
                            .workspaces
                            .iter_mut()
                            .find(|ws| ws.id == resize.workspace_id)
                            .and_then(|ws| ws.sql_layout.as_mut())
                            .filter(|layout| layout.groups.len() == 2)
                            && (layout.split_ratio.unwrap_or(0.5) - ratio).abs() * resize.pane_width
                                >= 1.0
                        {
                            layout.split_ratio = Some(ratio);
                            cx.notify();
                        }
                    } else if let Some(resize) = &this.resizing_results {
                        let viewport_h =
                            f32::from(window.viewport_size().height) - chrome::TASK_BAR_HEIGHT;
                        let next_h = (resize.start_height + resize.start_y
                            - f32::from(event.position.y))
                        .clamp(100.0, (viewport_h - 120.0).max(200.0));
                        let (workspace, group) =
                            (resize.workspace_id.clone(), resize.tab_id.clone());
                        let default_height = this.preferences.results_height;
                        if let Some(results) = this.tab_results_mut(&workspace, &group)
                            && (results.height.unwrap_or(default_height) - next_h).abs() >= 2.0
                        {
                            results.height = Some(next_h);
                            cx.notify();
                        }
                    } else if let Some(resize) = this.resizing_stacked_result.clone() {
                        let delta_y = f32::from(event.position.y) - resize.start_y;
                        let next_h = (resize.start_height + delta_y).clamp(54.0, 900.0);
                        if let Some(heights) =
                            this.stacked_result_heights.get_mut(&resize.result_key)
                            && let Some(slot) = heights.get_mut(resize.set_index)
                            && (*slot - next_h).abs() >= 2.0
                        {
                            *slot = next_h;
                            cx.notify();
                        }
                    } else if let Some(drag) = this.dragging_stack_scroll.clone() {
                        if let Some(handle) = this.sql_result_scrolls.get(&drag.result_key) {
                            let delta_y = f32::from(event.position.y) - drag.start_mouse_y;
                            let next_y = (drag.start_scroll_y
                                + (delta_y / drag.track_travel) * drag.max_scroll_y)
                                .clamp(0.0, drag.max_scroll_y);
                            let cur = handle.offset();
                            if (f32::from(cur.y) + next_y).abs() >= 1.0 {
                                handle.set_offset(gpui::point(cur.x, px(-next_y)));
                                cx.notify();
                            }
                        }
                    }
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.finish_sql_pane_resize();
                    let mut changed = false;
                    this.finish_results_resize();
                    if this.resizing_stacked_result.take().is_some() {
                        changed = true;
                    }
                    if this.dragging_stack_scroll.take().is_some() {
                        changed = true;
                    }
                    if changed {
                        cx.notify();
                    }
                }),
            )
            .on_action(cx.listener(|this, _: &RunSql, window, cx| {
                if this.settings_page.is_some()
                    || this.excel_import.is_some()
                    || this.result_copy.is_some()
                    || this.go_to_line.is_some()
                    || this.rename_sql_tab.is_some()
                    || this.sql_folder_name_dialog.is_some()
                    || this.connection_dialog.open
                    || this.snippet_dialog.open
                    || this.confirm_action.is_some()
                {
                    return;
                }
                this.run_active_sql_query(window, cx);
            }))
            .capture_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if this.result_copy.is_some() {
                    match event.keystroke.key.as_str() {
                        "escape" => this.dismiss_result_copy(window, cx),
                        "enter" if !event.keystroke.modifiers.modified() => {
                            this.copy_result_sql(window, cx)
                        }
                        _ => return,
                    }
                    cx.stop_propagation();
                    window.prevent_default();
                    return;
                }
                if this.excel_import.is_some() {
                    if event.keystroke.key == "escape" {
                        this.excel_import = None;
                        this.focus_active_sql_editor(window, cx);
                        cx.notify();
                        cx.stop_propagation();
                        window.prevent_default();
                    }
                    return;
                }
                if this.go_to_line.is_some() {
                    match event.keystroke.key.as_str() {
                        "enter" => this.submit_go_to_line(window, cx),
                        "escape" => this.dismiss_go_to_line(window, cx),
                        _ => return,
                    }
                    cx.stop_propagation();
                    window.prevent_default();
                    return;
                }
                if this.sql_folder_name_dialog.is_some() {
                    match event.keystroke.key.as_str() {
                        "enter" => this.save_sql_folder_entry_name(window, cx),
                        "escape" => this.dismiss_sql_tab_rename(window, cx),
                        _ => return,
                    }
                    cx.stop_propagation();
                    window.prevent_default();
                    return;
                }
                if this.rename_sql_tab.is_some() {
                    match event.keystroke.key.as_str() {
                        "enter" => this.save_sql_tab_name(window, cx),
                        "escape" => this.dismiss_sql_tab_rename(window, cx),
                        _ => return,
                    }
                    cx.stop_propagation();
                    window.prevent_default();
                    return;
                }
                if this.snippet_dialog.open && event.keystroke.key == "escape" {
                    this.close_snippet_settings(window, cx);
                    cx.stop_propagation();
                    window.prevent_default();
                    return;
                }
                if this.connection_dialog.open && event.keystroke.key == "escape" {
                    this.dismiss_connection_dialog(cx);
                    cx.stop_propagation();
                    window.prevent_default();
                    return;
                }
                if this.connection_dialog.open
                    || this.snippet_dialog.open
                    || this.confirm_action.is_some()
                {
                    return;
                }
                if this.shortcut_dialog.is_some() {
                    if this.handle_shortcut_dialog_key(event, window, cx) {
                        cx.stop_propagation();
                        window.prevent_default();
                    }
                    return;
                }
                if this.settings_page.is_some() {
                    let handled = if event.keystroke.key == "escape" {
                        this.close_settings(window, cx);
                        true
                    } else {
                        this.settings_page == Some(super::settings::SettingsPage::Workspace)
                            && this.handle_workspace_switch_shortcut(event, window, cx)
                    };
                    if handled {
                        cx.stop_propagation();
                        window.prevent_default();
                    }
                    return;
                }
                let key = event.keystroke.key.as_str();
                let modifiers = &event.keystroke.modifiers;
                if this.handle_task_shortcut(event, window, cx)
                    || this.handle_sql_navigation_shortcut(event, window, cx)
                {
                    cx.stop_propagation();
                    window.prevent_default();
                    return;
                }
                if (modifiers.platform || modifiers.control)
                    && !modifiers.alt
                    && !modifiers.shift
                    && key == "w"
                {
                    if !event.is_held {
                        this.close_active_sql_tab(window, cx);
                    }
                    cx.stop_propagation();
                    window.prevent_default();
                } else if ((modifiers.platform || modifiers.control) && key == "enter")
                    || key == "f5"
                {
                    this.run_active_sql_query(window, cx);
                    cx.stop_propagation();
                    window.prevent_default();
                }
            }))
            .child(self.render_sql_toolbar(palette))
            .child(
                div()
                    .flex_1()
                    .w_full()
                    .flex()
                    .overflow_hidden()
                    .when(self.explorer_open, |el| {
                        el.child(self.render_explorer(palette, cx))
                    })
                    .when(self.connection_info_open, |el| {
                        el.child(self.render_connection_info(palette))
                    })
                    .child(self.render_sql_workspace(palette, window, cx)),
            )
            .child(self.render_task_bar(palette, cx))
            .when_some(self.settings_page, |el, page| {
                el.child(self.render_settings(page, palette, cx))
            })
            .when_some(self.result_copy.as_ref(), |el, dialog| {
                el.child(self.render_result_copy(dialog, palette, cx))
            })
            .when(self.excel_import.is_some(), |el| {
                el.child(self.render_excel_import(palette, cx))
            })
            .when(self.connection_dialog.open, |el| {
                el.child(self.render_connection_dialog(palette, window, cx))
            })
            .when_some(self.rename_sql_tab.as_ref(), |el, (_, _, input)| {
                el.child(self.render_rename_sql_tab(input, "Rename SQL tab", false, palette, cx))
            })
            .when_some(
                self.sql_folder_name_dialog.as_ref(),
                |el, (action, input)| {
                    let title = match action {
                        SqlFolderNameAction::CreateFolder { .. } => "New folder",
                        SqlFolderNameAction::Rename {
                            directory: true, ..
                        } => "Rename folder",
                        SqlFolderNameAction::Rename {
                            directory: false, ..
                        } => "Rename SQL file",
                    };
                    el.child(self.render_rename_sql_tab(input, title, true, palette, cx))
                },
            )
            .when_some(self.go_to_line.as_ref(), |el, dialog| {
                el.child(self.render_go_to_line_dialog(dialog, palette, cx))
            })
            .when_some(self.confirm_action.clone(), |el, confirm| {
                el.child(self.render_confirm_dialog(&confirm, palette, cx))
            })
            .when_some(self.notification.clone(), |el, msg| {
                el.child(
                    div()
                        .absolute()
                        .right(px(16.0))
                        .bottom(px(chrome::TASK_BAR_HEIGHT + 16.0))
                        .px(px(14.0))
                        .py(px(8.0))
                        .rounded(px(6.0))
                        .bg(palette.surface)
                        .border_1()
                        .border_color(palette.accent)
                        .shadow_lg()
                        .text_size(px(12.0))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(palette.text)
                        .child(msg),
                )
            })
    }
}
