use crate::models::{SqlExecutionResult, SqlPaneGroup, SqlTab};
use crate::ui::MaxLearningApp;
use crate::ui::theme::WorkspacePalette;
use gpui::{
    AnyElement, AppContext, Context, InteractiveElement, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, Window, div, prelude::FluentBuilder, px, uniform_list,
};
use gpui_component::{
    Icon, Sizable,
    button::{Button, ButtonVariants},
    input::Input,
    menu::{ContextMenuExt, PopupMenuItem},
};

use super::theme::PANEL_HEADER_HEIGHT as SQL_TAB_HEIGHT;
const SQL_TAB_WIDTH: f32 = 156.0;
const SQL_PANE_DIVIDER_WIDTH: f32 = 8.0;
pub(super) const SQL_PANE_MIN_RATIO: f32 = 0.2;
const RESULTS_TAB_BAR_HEIGHT: f32 = 24.0;
const RESULTS_TAB_WIDTH: f32 = 108.0;

// Capture before InputState handles the wheel so zooming never also scrolls the code.
fn editor_zoom_mask(cx: &Context<MaxLearningApp>) -> impl IntoElement {
    let app = cx.entity().downgrade();
    gpui::canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let visible_bounds = bounds.intersect(&window.content_mask().bounds);
            let app = app.clone();
            window.on_mouse_event(move |event: &gpui::ScrollWheelEvent, phase, window, cx| {
                if !phase.capture()
                    || !visible_bounds.contains(&event.position)
                    || !(event.modifiers.control || event.modifiers.platform)
                {
                    return;
                }
                let delta = f32::from(event.delta.pixel_delta(window.line_height()).y);
                if delta == 0.0 {
                    return;
                }
                cx.stop_propagation();
                let _ = app.update(cx, |app, cx| {
                    let size = (app.preferences.editor_font_size + delta.signum()).clamp(8.0, 40.0);
                    if size == app.preferences.editor_font_size {
                        return;
                    }
                    app.preferences.editor_font_size = size;
                    // Persist once the gesture settles instead of writing on every wheel event.
                    app.pending_editor_zoom_save = Some(cx.spawn(async move |app, cx| {
                        gpui::Timer::after(std::time::Duration::from_millis(400)).await;
                        let _ = app.update(cx, |app, _| {
                            crate::storage::save_preferences(&app.preferences);
                        });
                    }));
                    cx.notify();
                });
            });
        },
    )
    .absolute()
    .inset_0()
}

fn format_query_elapsed(ms: u128) -> String {
    let total_secs = ms / 1000;
    let hours = total_secs / 3600;
    let mins = (total_secs / 60) % 60;
    let secs = total_secs % 60;
    format!("{hours:02}:{mins:02}:{secs:02}")
}

#[derive(Default)]
struct SqlTabStripScroll {
    handle: gpui::ScrollHandle,
    active_tab: Option<(String, usize)>,
}

#[derive(Clone)]
struct SqlFileDrag {
    relative: std::path::PathBuf,
    name: String,
    palette: WorkspacePalette,
}

impl gpui::Render for SqlFileDrag {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .px(px(8.0))
            .py(px(4.0))
            .rounded(px(4.0))
            .bg(self.palette.surface)
            .border_1()
            .border_color(self.palette.line)
            .text_color(self.palette.text)
            .text_size(px(12.0))
            .child(self.name.clone())
    }
}

fn sql_file_drop(
    element: gpui::Stateful<gpui::Div>,
    folder: std::path::PathBuf,
    palette: WorkspacePalette,
    cx: &mut Context<MaxLearningApp>,
) -> gpui::Stateful<gpui::Div> {
    element
        .drag_over::<SqlFileDrag>(move |style, _, _, _| style.bg(palette.accent_soft))
        .on_drop(cx.listener(move |app, source: &SqlFileDrag, _, cx| {
            app.move_sql_folder_file(&source.relative, &folder, cx);
        }))
}

#[derive(Clone)]
struct SqlTabDrag {
    workspace_id: String,
    group_id: String,
    tab_id: String,
    title: String,
    palette: WorkspacePalette,
    running: bool,
}

#[derive(Clone)]
struct SqlTabDropTarget {
    workspace_id: String,
    group_id: String,
    tab_id: Option<String>,
    running: bool,
}

impl SqlTabDropTarget {
    fn attach(
        self,
        element: gpui::Stateful<gpui::Div>,
        palette: WorkspacePalette,
        cx: &mut Context<MaxLearningApp>,
    ) -> gpui::Stateful<gpui::Div> {
        let target = self.clone();
        element
            .can_drop(move |value, _, _| {
                value.downcast_ref::<SqlTabDrag>().is_some_and(|source| {
                    source.workspace_id == target.workspace_id
                        && if source.group_id == target.group_id {
                            target
                                .tab_id
                                .as_deref()
                                .is_some_and(|id| id != source.tab_id)
                        } else {
                            !source.running && !target.running
                        }
                })
            })
            .drag_over::<SqlTabDrag>(move |style, _, _, _| style.bg(palette.accent_soft))
            .on_drop(cx.listener(move |app, source: &SqlTabDrag, window, cx| {
                if app.active_workspace_id.as_deref() != Some(source.workspace_id.as_str()) {
                    return;
                }
                if source.group_id == self.group_id {
                    if let Some(target_id) = &self.tab_id {
                        app.move_sql_tab(&source.group_id, &source.tab_id, target_id, cx);
                    }
                } else {
                    app.move_sql_tab_to_pane(
                        &source.group_id,
                        &source.tab_id,
                        &self.group_id,
                        self.tab_id.as_deref(),
                        window,
                        cx,
                    );
                }
            }))
    }
}

impl gpui::Render for SqlTabDrag {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .w(px(SQL_TAB_WIDTH))
            .h(px(SQL_TAB_HEIGHT))
            .px(px(12.0))
            .flex()
            .items_center()
            .bg(self.palette.surface)
            .border_1()
            .border_color(self.palette.line)
            .shadow_md()
            .text_size(px(12.0))
            .text_color(self.palette.text)
            .child(div().truncate().child(self.title.clone()))
    }
}

impl MaxLearningApp {
    pub fn render_sql_workspace(
        &self,
        palette: WorkspacePalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let Some(ws) = self.active_workspace() else {
            return div()
                .flex_1()
                .h_full()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(12.0))
                .bg(palette.surface)
                .child(
                    div()
                        .size(px(44.0))
                        .rounded(px(10.0))
                        .bg(palette.accent_soft)
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(
                            Icon::empty()
                                .path("icons/database.svg")
                                .size(px(22.0))
                                .text_color(palette.accent),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap(px(4.0))
                        .child(
                            div()
                                .text_size(px(20.0))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(palette.text)
                                .child("Connect a database"),
                        )
                        .child(
                            div()
                                .text_size(px(13.0))
                                .text_color(palette.secondary)
                                .child(
                                    "Open a PostgreSQL or SQL Server connection to write queries.",
                                ),
                        ),
                )
                .child(
                    Button::new("empty-connect")
                        .primary()
                        .small()
                        .h(px(32.0))
                        .label("Add connection")
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.open_new_connection_dialog(
                                crate::ui::ConnectionDialogTarget::ConnectWorkspace,
                                window,
                                cx,
                            );
                        })),
                )
                .into_any_element();
        };

        let groups: Vec<SqlPaneGroup> = if let Some(layout) = &ws.sql_layout {
            if !layout.groups.is_empty() {
                layout.groups.clone()
            } else {
                vec![SqlPaneGroup {
                    id: "pane-default".into(),
                    tab_ids: ws.sql_tabs.iter().map(|t| t.id.clone()).collect(),
                    active_tab_id: ws
                        .active_sql_tab_id
                        .clone()
                        .or_else(|| ws.sql_tabs.first().map(|t| t.id.clone()))
                        .unwrap_or_default(),
                    results: Default::default(),
                }]
            }
        } else {
            vec![SqlPaneGroup {
                id: "pane-default".into(),
                tab_ids: ws.sql_tabs.iter().map(|t| t.id.clone()).collect(),
                active_tab_id: ws
                    .active_sql_tab_id
                    .clone()
                    .or_else(|| ws.sql_tabs.first().map(|t| t.id.clone()))
                    .unwrap_or_default(),
                results: Default::default(),
            }]
        };
        let active_group_id = ws
            .sql_layout
            .as_ref()
            .map(|l| l.active_group_id.clone())
            .unwrap_or_else(|| groups[0].id.clone());

        let two_panes = groups.len() == 2;
        let split_ratio = ws
            .sql_layout
            .as_ref()
            .and_then(|layout| layout.split_ratio)
            .unwrap_or(0.5)
            .clamp(SQL_PANE_MIN_RATIO, 1.0 - SQL_PANE_MIN_RATIO);
        let available_width = std::rc::Rc::new(std::cell::Cell::new(0.0));
        let mut panes = Vec::new();
        for (pane_idx, group) in groups.iter().enumerate() {
            if two_panes && pane_idx == 1 {
                let width = available_width.clone();
                let workspace_id = ws.id.clone();
                panes.push(
                    div()
                        .id("sql-pane-divider")
                        .w(px(SQL_PANE_DIVIDER_WIDTH))
                        .h_full()
                        .flex_shrink_0()
                        .bg(palette.surface)
                        .flex()
                        .justify_center()
                        .cursor(gpui::CursorStyle::ResizeLeftRight)
                        .on_mouse_down(
                            gpui::MouseButton::Left,
                            cx.listener(move |this, event: &gpui::MouseDownEvent, _, cx| {
                                if event.click_count == 2 {
                                    this.resizing_sql_panes = None;
                                    if let Some(layout) = this
                                        .active_workspace_mut()
                                        .filter(|ws| ws.id == workspace_id)
                                        .and_then(|ws| ws.sql_layout.as_mut())
                                        && layout.split_ratio.take().is_some()
                                    {
                                        this.persist_workspaces();
                                        cx.notify();
                                    }
                                    cx.stop_propagation();
                                    return;
                                }
                                let pane_width = width.get();
                                if pane_width > 0.0 {
                                    this.resizing_sql_panes = Some(super::SqlPaneResize {
                                        workspace_id: workspace_id.clone(),
                                        start_x: f32::from(event.position.x),
                                        start_ratio: split_ratio,
                                        pane_width,
                                    });
                                    cx.stop_propagation();
                                }
                            }),
                        )
                        .child(div().w(px(1.0)).h_full().bg(palette.line))
                        .into_any_element(),
                );
            }
            let is_focused = group.id == active_group_id || groups.len() == 1;
            let pane = self.render_sql_pane(pane_idx, ws, group, is_focused, palette, window, cx);
            if two_panes {
                let mut container = div().flex_1().min_w_0().h_full().flex().child(pane);
                container.style().flex_grow = Some(if pane_idx == 0 {
                    split_ratio
                } else {
                    1.0 - split_ratio
                });
                panes.push(container.into_any_element());
            } else {
                panes.push(pane);
            }
        }

        div()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .h_full()
            .flex()
            .overflow_hidden()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .relative()
                    .overflow_hidden()
                    .when(two_panes, |el| {
                        el.child(
                            gpui::canvas(
                                move |bounds, _, _| {
                                    available_width.set(
                                        (f32::from(bounds.size.width) - SQL_PANE_DIVIDER_WIDTH)
                                            .max(0.0),
                                    );
                                },
                                |_, _, _, _| {},
                            )
                            .absolute()
                            .inset_0(),
                        )
                    })
                    .children(panes),
            )
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn render_sql_pane(
        &self,
        pane_idx: usize,
        ws: &crate::models::WorkspaceDefinition,
        group: &SqlPaneGroup,
        is_focused: bool,
        palette: WorkspacePalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let group_id = group.id.clone();
        let group_id_focus = group.id.clone();
        let group_id_add = group.id.clone();
        let resize_workspace = ws.id.clone();
        let resize_group = group.id.clone();

        let pane_tabs: Vec<&SqlTab> = group
            .tab_ids
            .iter()
            .filter_map(|tid| ws.sql_tabs.iter().find(|t| &t.id == tid))
            .collect();

        let active_index = pane_tabs
            .iter()
            .position(|tab| tab.id == group.active_tab_id)
            .or_else(|| (!pane_tabs.is_empty()).then_some(0));
        let active_tab = active_index.map(|index| pane_tabs[index]);
        let scroll_state = window.use_keyed_state(
            SharedString::from(format!("sql-tab-strip:{}:{}", ws.id, group.id)),
            cx,
            |_, _| SqlTabStripScroll::default(),
        );
        let tab_strip_scroll = scroll_state.update(cx, |state, _| {
            let active = active_index.map(|index| (pane_tabs[index].id.clone(), index));
            if state.active_tab != active {
                if let Some((_, index)) = &active {
                    let index = *index;
                    if state.handle.bounds().size.width > px(0.0) {
                        state.handle.scroll_to_item(index);
                    } else {
                        // GPUI needs the strip's first layout before it can reveal an item.
                        let handle = state.handle.clone();
                        window.on_next_frame(move |window, _| {
                            handle.scroll_to_item(index);
                            window.refresh();
                        });
                    }
                }
                state.active_tab = active;
            }
            state.handle.clone()
        });

        let editor_entity = active_tab
            .as_ref()
            .and_then(|t| self.sql_editors.get(&t.id))
            .cloned();

        let running = self.sql_running_groups.contains(&group.id);
        let can_split_tab = !running
            && !ws.sql_layout.as_ref().is_some_and(|layout| {
                layout
                    .groups
                    .iter()
                    .any(|pane| pane.id != group.id && self.sql_running_groups.contains(&pane.id))
            });
        let running_query = running.then_some(group.id.as_str());
        let has_split = ws
            .sql_layout
            .as_ref()
            .is_some_and(|layout| layout.groups.len() > 1);
        let pane_drop_target = SqlTabDropTarget {
            workspace_id: ws.id.clone(),
            group_id: group_id.clone(),
            tab_id: None,
            running,
        };
        let closable_tab_ids = std::rc::Rc::new(
            pane_tabs
                .iter()
                .map(|tab| (!tab.pinned && !tab.locked).then(|| tab.id.clone()))
                .collect::<Vec<_>>(),
        );
        let result_key = active_tab.map(|t| t.id.as_str()).unwrap_or("");
        let resize_tab = result_key.to_owned();
        let results_height = active_tab
            .and_then(|tab| tab.results.height)
            .unwrap_or(self.preferences.results_height);
        let result = self.sql_results.get(result_key).map(|r| r.as_ref());
        let active_res_tab = self
            .active_result_tab
            .get(result_key)
            .cloned()
            .unwrap_or_else(|| "results".into());

        div()
            .id(("sql-pane", pane_idx))
            .flex_1()
            .min_w_0()
            .min_h_0()
            .h_full()
            .bg(palette.surface)
            .when(
                pane_idx > 0
                    && ws
                        .sql_layout
                        .as_ref()
                        .is_some_and(|layout| layout.groups.len() > 2),
                |el| el.border_l_1().border_color(palette.line),
            )
            .flex()
            .flex_col()
            .overflow_hidden()
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    this.focus_sql_group(&group_id_focus, cx);
                }),
            )
            .child(
                div()
                    .h(px(SQL_TAB_HEIGHT))
                    .flex_shrink_0()
                    .bg(palette.header)
                    .relative()
                    .flex()
                    .items_center()
                    .child(
                        div()
                            .absolute()
                            .bottom_0()
                            .left_0()
                            .right_0()
                            .h(px(1.0))
                            .bg(palette.line),
                    )
                    .child(
                        div()
                            .id(("query-tabs-scroll", pane_idx))
                            .track_scroll(&tab_strip_scroll)
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .flex()
                            .items_center()
                            .overflow_x_scroll()
                            .children(pane_tabs.iter().enumerate().map(|(index, tab)| {
                                let active = active_tab.is_some_and(|t| t.id == tab.id);
                                let focused_tab = is_focused && active;
                                let conn_color = self
                                    .sql_tab_connection(ws, tab)
                                    .or(Some(ws))
                                    .map(|conn| {
                                        crate::ui::theme::parse_hex_color(
                                            conn.source.color.as_deref(),
                                        )
                                    })
                                    .unwrap_or(palette.accent);
                                let gid = group_id.clone();
                                let tid = tab.id.clone();
                                let close_group = group_id.clone();
                                let close_tab = tab.id.clone();
                                let middle_group = group_id.clone();
                                let middle_tab = tab.id.clone();
                                let menu_group = group_id.clone();
                                let close_candidates = closable_tab_ids.clone();
                                let menu_tab = tab.id.clone();
                                let menu_app = cx.weak_entity();
                                let pinned = tab.pinned;
                                let locked = tab.locked;
                                let can_close = (ws.sql_tabs.len() > 1 || tab.file_path.is_some())
                                    && !pinned
                                    && !locked
                                    && (pane_tabs.len() > 1 || !running);
                                let left_tab =
                                    index.checked_sub(1).map(|left| pane_tabs[left].id.clone());
                                let right_tab = pane_tabs.get(index + 1).map(|tab| tab.id.clone());
                                let drag = SqlTabDrag {
                                    workspace_id: ws.id.clone(),
                                    group_id: group_id.clone(),
                                    tab_id: tab.id.clone(),
                                    title: tab.name.clone(),
                                    palette,
                                    running,
                                };
                                let tab_element = div()
                                    .id("query-tab-content")
                                    .group("query-tab")
                                    .relative()
                                    .size_full()
                                    .px(px(12.0))
                                    .flex()
                                    .items_center()
                                    .gap(px(8.0))
                                    .border_r_1()
                                    .border_color(palette.line)
                                    .when(!focused_tab, |tab| tab.border_b_1())
                                    .bg(if focused_tab {
                                        palette.surface
                                    } else {
                                        palette.header
                                    })
                                    .cursor_pointer()
                                    .hover(|style| style.bg(palette.surface))
                                    .when(focused_tab, |tab| {
                                        tab.child(
                                            div()
                                                .absolute()
                                                .top_0()
                                                .left_0()
                                                .right_0()
                                                .h(px(2.0))
                                                .bg(conn_color),
                                        )
                                    })
                                    .when(has_split || pane_tabs.len() > 1, |element| {
                                        SqlTabDropTarget {
                                            tab_id: Some(tab.id.clone()),
                                            ..pane_drop_target.clone()
                                        }
                                        .attach(
                                            element.on_drag(drag, |drag, _, _, cx| {
                                                cx.new(|_| drag.clone())
                                            }),
                                            palette,
                                            cx,
                                        )
                                    })
                                    .when(can_close, |tab| {
                                        tab.on_mouse_up(
                                            gpui::MouseButton::Middle,
                                            cx.listener(move |app, _, window, cx| {
                                                cx.stop_propagation();
                                                app.close_sql_tab(
                                                    &middle_group,
                                                    &middle_tab,
                                                    window,
                                                    cx,
                                                );
                                            }),
                                        )
                                    })
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.activate_sql_tab(&gid, &tid, cx);
                                        if let Some(editor) = this.sql_editors.get(&tid).cloned() {
                                            editor.update(cx, |input, cx| input.focus(window, cx));
                                        }
                                    }))
                                    .child(
                                        Icon::empty()
                                            .path("icons/file-code.svg")
                                            .size(px(13.0))
                                            .text_color(palette.muted),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .text_size(px(12.0))
                                            .font_weight(if active {
                                                gpui::FontWeight::MEDIUM
                                            } else {
                                                gpui::FontWeight::NORMAL
                                            })
                                            .text_color(if active {
                                                palette.text
                                            } else {
                                                palette.secondary
                                            })
                                            .child(tab.name.clone()),
                                    )
                                    .when(tab.pinned || tab.locked, |el| {
                                        el.child(
                                            Icon::empty()
                                                .path(if tab.locked {
                                                    "icons/lock.svg"
                                                } else {
                                                    "icons/pin.svg"
                                                })
                                                .size(px(11.0))
                                                .text_color(palette.muted),
                                        )
                                    })
                                    .when(can_close, |el| {
                                        el.child(
                                            div()
                                                .id(("close-query-tab", pane_idx * 1000 + index))
                                                .flex_shrink_0()
                                                .w(px(18.0))
                                                .h(px(18.0))
                                                .rounded(px(4.0))
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .opacity(if active { 1.0 } else { 0.0 })
                                                .group_hover("query-tab", |style| {
                                                    style.opacity(1.0)
                                                })
                                                .hover(|style| style.bg(palette.hover))
                                                .on_click(cx.listener(
                                                    move |this, _, window, cx| {
                                                        cx.stop_propagation();
                                                        this.close_sql_tab(
                                                            &close_group,
                                                            &close_tab,
                                                            window,
                                                            cx,
                                                        );
                                                    },
                                                ))
                                                .child(
                                                    Icon::empty()
                                                        .path("icons/close.svg")
                                                        .size(px(11.0))
                                                        .text_color(palette.muted),
                                                ),
                                        )
                                    });
                                div()
                                    .id(SharedString::from(format!("query-tab:{}", tab.id)))
                                    .h_full()
                                    .w(px(SQL_TAB_WIDTH))
                                    .flex_shrink_0()
                                    .child(tab_element.context_menu(move |menu, _, _| {
                                        let pin_app = menu_app.clone();
                                        let lock_app = menu_app.clone();
                                        let close_app = menu_app.clone();
                                        let pin_tab = menu_tab.clone();
                                        let lock_tab = menu_tab.clone();
                                        let close_tab = menu_tab.clone();
                                        let close_group = menu_group.clone();
                                        let rename_app = menu_app.clone();
                                        let rename_tab = menu_tab.clone();
                                        let duplicate_app = menu_app.clone();
                                        let duplicate_tab = menu_tab.clone();
                                        let duplicate_group = menu_group.clone();
                                        let split_app = menu_app.clone();
                                        let split_tab = menu_tab.clone();
                                        let split_group = menu_group.clone();
                                        let move_item = |label, target: Option<String>| {
                                            let app = menu_app.clone();
                                            let tab = menu_tab.clone();
                                            let group = menu_group.clone();
                                            PopupMenuItem::new(label)
                                                .disabled(target.is_none())
                                                .on_click(move |_, _, cx| {
                                                    if let Some(target) = &target {
                                                        let _ = app.update(cx, |this, cx| {
                                                            this.move_sql_tab(
                                                                &group, &tab, target, cx,
                                                            );
                                                        });
                                                    }
                                                })
                                        };
                                        let close_multiple = |label, candidates: Vec<String>| {
                                            let app = menu_app.clone();
                                            let group = menu_group.clone();
                                            PopupMenuItem::new(label)
                                                .disabled(candidates.is_empty())
                                                .on_click(move |_, window, cx| {
                                                    let (app, group, candidates) = (
                                                        app.clone(),
                                                        group.clone(),
                                                        candidates.clone(),
                                                    );
                                                    window.defer(cx, move |window, cx| {
                                                        let ids: Vec<_> = candidates
                                                            .iter()
                                                            .map(String::as_str)
                                                            .collect();
                                                        let _ = app.update(cx, |app, cx| {
                                                            app.close_sql_tabs(
                                                                &group, &ids, window, cx,
                                                            );
                                                        });
                                                    });
                                                })
                                        };
                                        let left: Vec<_> = close_candidates[..index]
                                            .iter()
                                            .flatten()
                                            .cloned()
                                            .collect();
                                        let right: Vec<_> = close_candidates[index + 1..]
                                            .iter()
                                            .flatten()
                                            .cloned()
                                            .collect();
                                        let others: Vec<_> =
                                            left.iter().chain(&right).cloned().collect();
                                        // Close the clicked tab last so it survives if one tab must stay open.
                                        let mut all = others.clone();
                                        all.extend(
                                            close_candidates[index]
                                                .iter()
                                                .filter(|_| can_close)
                                                .cloned(),
                                        );
                                        let menu = menu
                                            .item(PopupMenuItem::new("Rename tab…").on_click(
                                                move |_, window, cx| {
                                                    let _ = rename_app.update(cx, |this, cx| {
                                                        this.open_rename_sql_tab(
                                                            &rename_tab,
                                                            window,
                                                            cx,
                                                        );
                                                    });
                                                },
                                            ))
                                            .item(PopupMenuItem::new("Duplicate tab").on_click(
                                                move |_, window, cx| {
                                                    let _ = duplicate_app.update(cx, |this, cx| {
                                                        this.duplicate_sql_tab(
                                                            &duplicate_group,
                                                            &duplicate_tab,
                                                            window,
                                                            cx,
                                                        );
                                                    });
                                                },
                                            ))
                                            .item(
                                                PopupMenuItem::new("Split tab")
                                                    .disabled(!can_split_tab)
                                                    .on_click(move |_, window, cx| {
                                                        let app = split_app.clone();
                                                        let group = split_group.clone();
                                                        let tab = split_tab.clone();
                                                        window.defer(cx, move |window, cx| {
                                                            let _ = app.update(cx, |this, cx| {
                                                                this.split_sql_tab(
                                                                    &group, &tab, window, cx,
                                                                );
                                                            });
                                                        });
                                                    }),
                                            )
                                            .item(PopupMenuItem::separator())
                                            .item(move_item("Move left", left_tab.clone()))
                                            .item(move_item("Move right", right_tab.clone()))
                                            .item(PopupMenuItem::separator());
                                        menu.item(
                                            PopupMenuItem::new(if pinned {
                                                "Unpin tab"
                                            } else {
                                                "Pin tab"
                                            })
                                            .on_click(move |_, _, cx| {
                                                let _ = pin_app.update(cx, |this, cx| {
                                                    this.toggle_sql_tab_pin(&pin_tab, cx);
                                                });
                                            }),
                                        )
                                        .item(
                                            PopupMenuItem::new(if locked {
                                                "Unlock tab"
                                            } else {
                                                "Lock tab"
                                            })
                                            .on_click(move |_, _, cx| {
                                                let _ = lock_app.update(cx, |this, cx| {
                                                    this.toggle_sql_tab_lock(&lock_tab, cx);
                                                });
                                            }),
                                        )
                                        .item(PopupMenuItem::separator())
                                        .item(
                                            PopupMenuItem::new("Close tab")
                                                .disabled(!can_close)
                                                .on_click(move |_, window, cx| {
                                                    let (app, group, tab) = (
                                                        close_app.clone(),
                                                        close_group.clone(),
                                                        close_tab.clone(),
                                                    );
                                                    window.defer(cx, move |window, cx| {
                                                        let _ = app.update(cx, |app, cx| {
                                                            app.close_sql_tab(
                                                                &group, &tab, window, cx,
                                                            );
                                                        });
                                                    });
                                                }),
                                        )
                                        .item(close_multiple("Close Other Tabs", others))
                                        .item(close_multiple("Close Tabs to the Left", left))
                                        .item(close_multiple("Close Tabs to the Right", right))
                                        .item(close_multiple("Close All Tabs in Pane", all))
                                    }))
                            }))
                            .child(
                                Button::new(("add-query-tab", pane_idx))
                                    .ghost()
                                    .small()
                                    .icon(Icon::empty().path("icons/plus.svg").size(px(13.0)))
                                    .tooltip(self.task_shortcut_tooltip(
                                        super::task_shortcuts::TaskAction::NewTab,
                                        "New SQL tab",
                                    ))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.add_sql_tab_to_group(&group_id_add, window, cx)
                                    })),
                            )
                            .when(has_split, |tabs| {
                                tabs.child(
                                    pane_drop_target.attach(
                                        div()
                                            .id(("query-tab-drop-space", pane_idx))
                                            .flex_1()
                                            .min_w(px(20.0))
                                            .h_full(),
                                        palette,
                                        cx,
                                    ),
                                )
                            }),
                    ),
            )
            .child(
                // The context scopes SQL execution bindings away from dialog/search inputs.
                div()
                    .key_context("SqlEditor")
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .bg(palette.surface)
                    .overflow_hidden()
                    .child(if let Some(editor) = editor_entity {
                        Input::new(&editor)
                            .when(
                                self.preferences.theme == crate::appearance::ThemeChoice::CementGray,
                                |input| input.highlight_theme(gpui_component::Theme::global(cx).highlight_theme.clone()),
                            )
                            .diagnostic_summary(true)
                            .rounded_none()
                            .font_family(gpui_component::Theme::global(cx).mono_font_family.clone())
                            .h_full()
                            .bordered(false)
                            .text_size(px(self.preferences.editor_font_size))
                            .into_any_element()
                    } else {
                        div()
                            .p(px(16.0))
                            .text_size(px(12.5))
                            .text_color(palette.muted)
                            .child("Select or create a SQL query tab.")
                            .into_any_element()
                    })
                    .child(editor_zoom_mask(cx)),
            )
            .when(active_tab.is_some_and(|tab| tab.results.open), |el| {
                el.child(
                    div()
                        .id(("results-divider", pane_idx))
                        .h(px(6.0))
                        .flex_shrink_0()
                        .bg(palette.surface)
                        .border_t_1()
                        .border_color(palette.line)
                        .cursor(gpui::CursorStyle::ResizeUpDown)
                        .on_mouse_down(
                            gpui::MouseButton::Left,
                            cx.listener(move |this, event: &gpui::MouseDownEvent, _, cx| {
                                this.focus_sql_group(&resize_group, cx);
                                this.resizing_results = Some(super::ResultsPaneResize {
                                    workspace_id: resize_workspace.clone(),
                                    tab_id: resize_tab.clone(),
                                    start_y: f32::from(event.position.y),
                                    start_height: results_height,
                                });
                                cx.stop_propagation();
                            }),
                        ),
                )
                .child(self.render_query_results_panel(
                    pane_idx,
                    result_key,
                    results_height,
                    running_query,
                    result,
                    &active_res_tab,
                    palette,
                    cx,
                ))
            })
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn render_query_results_panel(
        &self,
        pane_idx: usize,
        group_id: &str,
        height: f32,
        running_query: Option<&str>,
        result: Option<&SqlExecutionResult>,
        active_res_tab: &str,
        palette: WorkspacePalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        use crate::ui::result_table::{RESULT_ROW_HEIGHT, RESULT_SCROLLBAR_GUTTER};

        let sets = result.map(|r| r.result_sets.as_slice()).unwrap_or_default();
        let showing_messages = active_res_tab == "messages" || sets.is_empty();

        // Do NOT call .read(cx) on ResultGridView or TableState during MaxLearningApp::render,
        // so scrolling inside a table only invalidates that ResultGridView and never the whole app.
        let status_summary = result.map(|res| {
            let clock = format_query_elapsed(res.duration_ms);
            if sets.is_empty() {
                clock
            } else if sets.len() > 1 {
                let total_rows: usize = sets.iter().map(|s| s.rows.len()).sum();
                format!("{} sets · {} rows · {}", sets.len(), total_rows, clock)
            } else {
                let set = &sets[0];
                let truncated = if set.truncated { " (limit)" } else { "" };
                format!("{} rows{} · {}", set.rows.len(), truncated, clock)
            }
        });

        div()
            .h(px(height))
            .flex_shrink_0()
            .w_full()
            .bg(palette.surface)
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(
                div()
                    .h(px(RESULTS_TAB_BAR_HEIGHT))
                    .flex_shrink_0()
                    .pr(px(8.0))
                    .bg(palette.header)
                    .relative()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .absolute()
                            .bottom_0()
                            .left_0()
                            .right_0()
                            .h(px(1.0))
                            .bg(palette.line),
                    )
                    .child(
                        div()
                            .id(("result-tabs-scroll", pane_idx))
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .overflow_x_scroll()
                            .flex()
                            .items_end()
                            .pl(px(4.0))
                            .children(
                                [
                                    ("results", "Results", "icons/table-2.svg", !showing_messages),
                                    ("messages", "Messages", "icons/info.svg", showing_messages),
                                ]
                                .into_iter()
                                .map(|(id, title, icon, active)| {
                                    let result_key = group_id.to_string();
                                    let has_error =
                                        id == "messages" && result.is_some_and(|r| r.is_error);
                                    let label = if id == "results" && sets.len() > 1 {
                                        format!("{title} ({})", sets.len())
                                    } else {
                                        title.to_string()
                                    };
                                    let foreground = if has_error {
                                        palette.danger
                                    } else if active {
                                        palette.text
                                    } else {
                                        palette.secondary
                                    };

                                    div()
                                        .id((id, pane_idx))
                                        .w(px(RESULTS_TAB_WIDTH))
                                        .h(px(RESULTS_TAB_BAR_HEIGHT - 2.0))
                                        .flex_shrink_0()
                                        .px(px(9.0))
                                        .flex()
                                        .items_center()
                                        .gap(px(6.0))
                                        .cursor_pointer()
                                        .border_t_1()
                                        .border_l_1()
                                        .border_color(palette.line)
                                        .when(active, |tab| {
                                            tab.bg(palette.surface)
                                                .font_weight(gpui::FontWeight::MEDIUM)
                                        })
                                        .when(!active, |tab| {
                                            tab.border_b_1()
                                                .hover(|style| style.bg(palette.hover))
                                        })
                                        .when(id == "messages", |tab| tab.border_r_1())
                                        .text_size(px(11.5))
                                        .text_color(foreground)
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            if id == "messages" {
                                                this.clear_result_selections_except(None, cx);
                                            }
                                            this.active_result_tab
                                                .insert(result_key.clone(), id.into());
                                            cx.notify();
                                        }))
                                        .child(
                                            Icon::empty()
                                                .path(icon)
                                                .size(px(12.0))
                                                .text_color(foreground),
                                        )
                                        .child(div().min_w_0().truncate().child(label))
                                }),
                            ),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .when_some(running_query, |el, running_gid| {
                                let elapsed_ms = self
                                    .sql_running_started
                                    .get(running_gid)
                                    .map(|started| started.elapsed().as_millis())
                                    .unwrap_or(0);
                                let stopping = self.is_sql_cancelling(running_gid);
                                let stop_gid = running_gid.to_owned();
                                el.child(
                                    div()
                                        .font_family(gpui_component::Theme::global(cx).mono_font_family.clone())
                                        .text_size(px(11.0))
                                        .text_color(palette.secondary)
                                        .child(format_query_elapsed(elapsed_ms)),
                                )
                                .child(
                                    div()
                                        .id(("stop-query", pane_idx))
                                        .w(px(22.0))
                                        .h(px(22.0))
                                        .flex_shrink_0()
                                        .rounded(px(4.0))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .cursor_pointer()
                                        .when(stopping, |el| el.opacity(0.55))
                                        .hover(move |style| {
                                            style.bg(gpui::Rgba {
                                                a: 0.14,
                                                ..palette.danger
                                            })
                                        })
                                        .active(move |style| {
                                            style.bg(gpui::Rgba {
                                                a: 0.24,
                                                ..palette.danger
                                            })
                                        })
                                        .tooltip(move |window, cx| {
                                            gpui_component::tooltip::Tooltip::new(if stopping {
                                                "Stopping query..."
                                            } else {
                                                "Stop query"
                                            })
                                            .build(window, cx)
                                        })
                                        .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| {
                                            cx.stop_propagation();
                                        })
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            cx.stop_propagation();
                                            this.cancel_sql_query(&stop_gid, cx);
                                        }))
                                        .child(
                                            Icon::empty()
                                                .path("icons/circle-stop.svg")
                                                .size(px(15.0))
                                                .text_color(palette.danger),
                                        ),
                                )
                            })
                            .when_some(
                                status_summary.filter(|_| running_query.is_none()),
                                |el, summary| {
                                    el.child(
                                        div()
                                            .text_size(px(11.0))
                                            .text_color(palette.muted)
                                            .child(summary),
                                    )
                                },
                            ),
                    ),
            )
            .child(
                // Results Body
                div().flex_1().min_h_0().overflow_hidden().child(
                    if showing_messages {
                        self.render_messages_panel(result, palette)
                    } else if sets.len() > 1 {
                        let body_height = height - RESULTS_TAB_BAR_HEIGHT;
                        let splitter_h = 6.0;
                        let dividers_h = (sets.len() as f32) * splitter_h;

                        let exact_heights: Vec<f32> = sets
                            .iter()
                            .map(|set| {
                                (RESULT_ROW_HEIGHT
                                    + (set.rows.len().max(1) as f32 * RESULT_ROW_HEIGHT)
                                    + RESULT_SCROLLBAR_GUTTER)
                                    .max(54.0)
                            })
                            .collect();

                        // Give each result set a comfortable default height so multiple sets
                        // can be scrolled via the overall Results stack scrollbar.
                        let default_max_grid_h = (body_height * 0.65).clamp(168.0, 248.0);
                        let mut grid_heights: Vec<f32> = exact_heights
                            .iter()
                            .map(|&h| h.min(default_max_grid_h))
                            .collect();

                        // If total height is still smaller than the panel body, expand any
                        // capped grid to fill the remaining panel space.
                        let total_initial = grid_heights.iter().sum::<f32>() + dividers_h;
                        if total_initial < body_height {
                            let mut spare = body_height - total_initial;
                            for (h, &exact) in grid_heights.iter_mut().zip(exact_heights.iter()) {
                                if exact > *h && spare > 0.5 {
                                    let add = (exact - *h).min(spare);
                                    *h += add;
                                    spare -= add;
                                }
                            }
                        }

                        // Apply any user-dragged custom heights for stacked grids.
                        if let Some(custom) = self.stacked_result_heights.get(group_id) {
                            for (h, &custom_h) in grid_heights.iter_mut().zip(custom.iter()) {
                                if custom_h >= 54.0 {
                                    *h = custom_h;
                                }
                            }
                        }

                        let stack_scroll_handle = self
                            .sql_result_scrolls
                            .get(group_id)
                            .cloned()
                            .unwrap_or_default();

                        let total_stack_h = grid_heights.iter().sum::<f32>() + dividers_h;
                        let grid_heights = std::rc::Rc::new(grid_heights);
                        let max_stack_y = (total_stack_h - body_height).max(0.0);
                        let needs_outer_scroll = max_stack_y > 1.0;
                        let scroll_y =
                            (-f32::from(stack_scroll_handle.offset().y)).clamp(0.0, max_stack_y);
                        // Keep a small buffer so a grid is ready before entering the viewport.
                        let visible_top = scroll_y - 2.0 * RESULT_ROW_HEIGHT;
                        let visible_bottom = scroll_y + body_height + 2.0 * RESULT_ROW_HEIGHT;
                        let mut next_grid_top = 0.0;

                        div()
                            .size_full()
                            .flex()
                            .overflow_hidden()
                            .child(
                                div()
                                    .id(("stacked-results", pane_idx))
                                    .flex_1()
                                    .min_w_0()
                                    .h_full()
                                    .overflow_y_scroll()
                                    .track_scroll(&stack_scroll_handle)
                                    .children(grid_heights.iter().copied().enumerate().map(|(index, set_h)| {
                                        let grid_top = next_grid_top;
                                        next_grid_top += set_h + splitter_h;
                                        let grid_visible = grid_top < visible_bottom
                                            && grid_top + set_h > visible_top;
                                        let resize_group = group_id.to_string();
                                        let baseline_heights = grid_heights.clone();
                                        div()
                                            .id(("stacked-result", index))
                                            .flex_shrink_0()
                                            .w_full()
                                            .flex()
                                            .flex_col()
                                            .child(
                                                div()
                                                    .h(px(set_h))
                                                    .w_full()
                                                    .overflow_hidden()
                                                    .when(grid_visible, |grid| {
                                                        grid.child(
                                                            self.render_result_set_grid(group_id, index),
                                                        )
                                                    }),
                                            )
                                            .child(
                                                div()
                                                    .id(("stacked-result-splitter", index))
                                                    .h(px(splitter_h))
                                                    .flex_shrink_0()
                                                    .w_full()
                                                    .bg(palette.header)
                                                    .border_t_1()
                                                    .border_b_1()
                                                    .border_color(palette.line)
                                                    .cursor(gpui::CursorStyle::ResizeUpDown)
                                                    .on_mouse_down(
                                                        gpui::MouseButton::Left,
                                                        cx.listener(
                                                            move |this,
                                                                  event: &gpui::MouseDownEvent,
                                                                  _,
                                                                  cx| {
                                                                this.stacked_result_heights
                                                                    .entry(resize_group.clone())
                                                                    .or_insert_with(|| {
                                                                        baseline_heights.as_ref().clone()
                                                                    });
                                                                this.resizing_stacked_result = Some(
                                                                    crate::ui::StackedResultResize {
                                                                        result_key: resize_group
                                                                            .clone(),
                                                                        set_index: index,
                                                                        start_y: f32::from(
                                                                            event.position.y,
                                                                        ),
                                                                        start_height: set_h,
                                                                    },
                                                                );
                                                                cx.stop_propagation();
                                                            },
                                                        ),
                                                    ),
                                            )
                                    })),
                            )
                            .when(needs_outer_scroll, |el| {
                                let track_h = (body_height - 6.0).max(24.0);
                                let thumb_h =
                                    ((body_height / total_stack_h) * track_h).max(24.0).min(track_h - 1.0);
                                let travel = (track_h - thumb_h).max(1.0);
                                let thumb_top = ((scroll_y / max_stack_y) * travel).clamp(0.0, travel);
                                let drag_key = group_id.to_string();
                                let handle_click = stack_scroll_handle.clone();
                                let handle_wheel = stack_scroll_handle.clone();
                                let is_dragging = self
                                    .dragging_stack_scroll
                                    .as_ref()
                                    .is_some_and(|d| d.result_key == group_id);
                                let thumb_base = gpui::Hsla::from(palette.text);

                                el.child(
                                    div()
                                        .id(("stack-overall-scrollbar", pane_idx))
                                        .w(px(16.0))
                                        .h_full()
                                        .flex_shrink_0()
                                        .bg(palette.header)
                                        .border_l_1()
                                        .border_color(palette.subtle_line)
                                        .relative()
                                        .cursor_pointer()
                                        .on_scroll_wheel(cx.listener(
                                            move |_, event: &gpui::ScrollWheelEvent, window, cx| {
                                                let delta =
                                                    event.delta.pixel_delta(window.line_height());
                                                let offset = handle_wheel.offset();
                                                let next_y = (offset.y + delta.y)
                                                    .clamp(px(-max_stack_y), px(0.0));
                                                if next_y != offset.y {
                                                    handle_wheel.set_offset(gpui::point(
                                                        offset.x, next_y,
                                                    ));
                                                    cx.notify();
                                                }
                                            },
                                        ))
                                        .on_mouse_down(
                                            gpui::MouseButton::Left,
                                            cx.listener(
                                                move |this, event: &gpui::MouseDownEvent, _, cx| {
                                                    let click_y = f32::from(
                                                        event.position.y - handle_click.bounds().origin.y,
                                                    ) - 3.0;
                                                    let next_scroll_y = if click_y >= thumb_top
                                                        && click_y <= thumb_top + thumb_h
                                                    {
                                                        scroll_y
                                                    } else {
                                                        let target_top = (click_y - thumb_h * 0.5)
                                                            .clamp(0.0, travel);
                                                        let jumped =
                                                            (target_top / travel) * max_stack_y;
                                                        let cur = handle_click.offset();
                                                        handle_click.set_offset(gpui::point(
                                                            cur.x,
                                                            px(-jumped),
                                                        ));
                                                        jumped
                                                    };
                                                    this.dragging_stack_scroll =
                                                        Some(crate::ui::StackScrollDrag {
                                                            result_key: drag_key.clone(),
                                                            start_mouse_y: f32::from(
                                                                event.position.y,
                                                            ),
                                                            start_scroll_y: next_scroll_y,
                                                            track_travel: travel,
                                                            max_scroll_y: max_stack_y,
                                                        });
                                                    cx.stop_propagation();
                                                    cx.notify();
                                                },
                                            ),
                                        )
                                        .child(
                                            div()
                                                .absolute()
                                                .top(px(3.0 + thumb_top))
                                                .right(px(4.0))
                                                .w(px(8.0))
                                                .h(px(thumb_h))
                                                .bg(if is_dragging {
                                                    thumb_base.opacity(0.36)
                                                } else {
                                                    thumb_base.opacity(0.18)
                                                })
                                                .hover(|s| s.bg(thumb_base.opacity(0.32))),
                                        ),
                                )
                            })
                            .into_any_element()
                    } else {
                        self.render_result_set_grid(group_id, 0)
                    },
                ),
            )
            .into_any_element()
    }

    fn render_messages_panel(
        &self,
        result: Option<&SqlExecutionResult>,
        palette: WorkspacePalette,
    ) -> AnyElement {
        let Some(res) = result else {
            return div()
                .p(px(12.0))
                .font_family(self.preferences.appearance.code_font.clone())
                .text_size(px(11.5))
                .text_color(palette.muted)
                .child("Press F5 or Cmd/Ctrl + Enter to execute the active SQL query.")
                .into_any_element();
        };

        div()
            .id("sql-messages-scroll")
            .h_full()
            .overflow_y_scroll()
            .p(px(10.0))
            .font_family(self.preferences.appearance.code_font.clone())
            .flex()
            .flex_col()
            .gap(px(4.0))
            .children(res.messages.iter().map(|line| {
                div()
                    .text_size(px(11.5))
                    .text_color(palette.text)
                    .child(line.clone())
            }))
            .child(
                div()
                    .text_size(px(11.5))
                    .text_color(if res.is_error {
                        palette.danger
                    } else {
                        palette.secondary
                    })
                    .child(res.message.clone()),
            )
            .into_any_element()
    }

    fn render_result_set_grid(&self, group_id: &str, set_index: usize) -> AnyElement {
        let Some(state) = self
            .sql_result_tables
            .get(group_id)
            .and_then(|tables| tables.get(set_index))
        else {
            return div().into_any_element();
        };
        div()
            .size_full()
            .relative()
            .overflow_hidden()
            .child(
                gpui::AnyView::from(state.clone())
                    .cached(gpui::StyleRefinement::default().absolute().size_full()),
            )
            .into_any_element()
    }

    pub(super) fn render_sql_files_panel(
        &self,
        palette: WorkspacePalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let folder_label = self
            .sql_folder_path
            .as_ref()
            .and_then(|p| p.file_name())
            .and_then(|n| n.to_str())
            .unwrap_or("No SQL folder selected")
            .to_string();

        fn collect_rows(
            app: &MaxLearningApp,
            folder: &std::path::Path,
            depth: usize,
            search: &str,
            rows: &mut Vec<(std::path::PathBuf, usize, crate::sql::files::SqlFolderEntry)>,
        ) {
            let Some(entries) = app.sql_folder_entries.get(folder) else {
                return;
            };
            for entry in entries {
                let path = folder.join(&entry.name);
                if entry.directory
                    || search.is_empty()
                    || entry.name.to_lowercase().contains(search)
                {
                    rows.push((path.clone(), depth, entry.clone()));
                }
                if entry.directory && app.expanded_sql_folders.contains(&path) {
                    collect_rows(app, &path, depth + 1, search, rows);
                }
            }
        }

        let search = self
            .sql_folder_search
            .read(cx)
            .value()
            .trim()
            .to_lowercase();
        let mut rows = Vec::new();
        collect_rows(self, std::path::Path::new(""), 0, &search, &mut rows);

        let file_count = rows.iter().filter(|(_, _, entry)| !entry.directory).count();
        let active_path = self
            .active_results_tab()
            .and_then(|(_, tab)| tab.file_path.as_deref())
            .and_then(|path| {
                self.sql_folder_path
                    .as_ref()
                    .and_then(|root| std::path::Path::new(path).strip_prefix(root).ok())
            })
            .map(std::path::Path::to_owned);
        let opened_paths: std::collections::HashSet<_> = self
            .workspaces
            .iter()
            .flat_map(|ws| &ws.sql_tabs)
            .filter_map(|tab| tab.file_path.as_deref())
            .filter_map(|path| {
                self.sql_folder_path
                    .as_ref()
                    .and_then(|root| std::path::Path::new(path).strip_prefix(root).ok())
            })
            .map(std::path::Path::to_owned)
            .collect();
        let location = self
            .sql_folder_path
            .as_ref()
            .map(|path| path.display().to_string())
            .unwrap_or_else(|| "Choose a folder to browse your SQL files".into());

        div()
            .id("sql-folder-panel")
            .flex_1()
            .min_h_0()
            .flex().flex_col().overflow_hidden()
            .child(
                super::theme::panel_header(palette)
                    .child(Icon::empty().path("icons/folder.svg").size(px(15.0)).text_color(palette.accent))
                    .child(div().flex_1().child("SQL Folder"))
                    .child(Button::new("sql-files-refresh").ghost().xsmall()
                        .icon(Icon::empty().path("icons/rotate-cw.svg").size(px(13.0)))
                        .tooltip("Refresh folder")
                        .on_click(cx.listener(|app, _, _, cx| app.reload_sql_folder_entries(cx))))
                    .when(self.sql_folder_path.is_some(), |header| {
                        header.child(Button::new("sql-folder-unload").ghost().xsmall()
                            .icon(Icon::empty().path("icons/folder.svg").size(px(13.0)))
                            .tooltip("Close Folder")
                            .on_click(cx.listener(|app, _, window, cx| app.close_sql_folder(window, cx))))
                    })
                    .child(Button::new("sql-files-open-file").ghost().xsmall()
                        .icon(Icon::empty().path("icons/file-code.svg").size(px(13.0)))
                        .tooltip(self.task_shortcut_tooltip(super::task_shortcuts::TaskAction::OpenFile, "Open File…"))
                        .on_click(cx.listener(|app, _, window, cx| app.choose_sql_file(window, cx)))),
            )
            .child(div().px(px(10.0)).pt(px(10.0)).pb(px(8.0)).flex().items_center().gap(px(6.0))
                .child(Button::new("sql-files-choose-folder").ghost().small()
                    .icon(Icon::empty().path("icons/folder-open.svg").size(px(13.0)))
                    .label("Open folder…")
                    .on_click(cx.listener(|app, _, window, cx| app.choose_and_load_sql_folder(window, cx))))
                .child(div().flex_1())
                .when(self.sql_folder_path.is_some(), |tools| {
                    let parent = self.sql_folder_relative.clone();
                    tools.child(Button::new("sql-folder-new").ghost().xsmall()
                        .icon(Icon::empty().path("icons/plus.svg").size(px(13.0)))
                        .label("New folder")
                        .tooltip("Create a folder in the selected directory")
                        .on_click(cx.listener(move |app, _, window, cx| {
                            app.open_sql_folder_name_dialog(
                                super::SqlFolderNameAction::CreateFolder { parent: parent.clone() }, window, cx,
                            );
                        })))
                }))
            .when(self.sql_folder_path.is_some(), |panel| panel.child(div().px(px(10.0)).pb(px(10.0)).child(
                super::theme::text_field(&self.sql_folder_search).cleanable(true).shadow_none()
                    .prefix(Icon::empty().path("icons/search.svg").size(px(13.0)).text_color(palette.muted)),
            ))
            .child(div().mx(px(10.0)).mb(px(8.0)).rounded(px(6.0)).border_1().border_color(palette.line)
                .overflow_hidden().child(sql_file_drop(
                    div().id("sql-folder-root").px(px(10.0)).py(px(9.0))
                        .flex().flex_col().gap(px(4.0)).cursor_pointer()
                        .bg(palette.surface)
                        .when(self.sql_folder_relative.as_os_str().is_empty(), |row| row.bg(palette.header))
                        .on_click(cx.listener(|app, _, _, cx| { app.sql_folder_relative.clear(); cx.notify(); }))
                        .child(div().flex().items_center().gap(px(7.0))
                            .child(Icon::empty().path("icons/folder-open.svg").size(px(14.0)).text_color(palette.secondary))
                            .child(div().flex_1().min_w_0().truncate().text_size(px(12.0))
                                .font_weight(gpui::FontWeight::MEDIUM).text_color(palette.text).child(folder_label)))
                        .child(div().truncate().text_size(px(10.0)).text_color(palette.muted).child(location)),
                    std::path::PathBuf::new(), palette, cx,
                ))))
            .child(if rows.is_empty() {
                div().flex_1().p(px(24.0)).flex().flex_col().items_center().gap(px(10.0))
                    .child(Icon::empty().path(if search.is_empty() { "icons/folder.svg" } else { "icons/search.svg" })
                        .size(px(26.0)).text_color(palette.muted))
                    .child(div().text_size(px(12.0)).text_color(palette.secondary)
                        .child(if self.sql_folder_path.is_none() { "Open a SQL folder to get started" }
                            else if search.is_empty() { "No SQL files yet" } else { "No matching files" }))

                    .into_any_element()
            } else {
                uniform_list("sql-files-tree", rows.len(), cx.processor(
                    move |app, range: std::ops::Range<usize>, _, cx| {
                        range.filter_map(|idx| {
                            let (relative, depth, entry) = rows.get(idx)?;
                            let relative = relative.clone();
                            let is_dir = entry.directory;
                            let expanded = app.expanded_sql_folders.contains(&relative);
                            let selected = if is_dir { app.sql_folder_relative == relative }
                                else { active_path.as_ref() == Some(&relative) };
                            let opened = !is_dir && opened_paths.contains(&relative);
                            let open_path = relative.clone();
                                let menu_path = relative.clone();
                                let app = cx.weak_entity();
                                let row = div()
                                    .id("sql-folder-entry-row")
                                    .relative().h(px(30.0))
                                    .pl(px(8.0 + *depth as f32 * 14.0))
                                    .pr(px(8.0))
                                    .rounded(px(4.0))
                                    .cursor_pointer()
                                    .when(selected, |row| row.bg(palette.header))
                                    .children((0..*depth).map(|level| div().absolute()
                                        .left(px(13.0 + level as f32 * 14.0)).top_0().bottom_0()
                                        .w(px(1.0)).bg(palette.subtle_line)))
                                    .hover(|s| s.bg(palette.hover))
                                    .on_click(cx.listener(move |this, event: &gpui::ClickEvent, window, cx| {
                                        if is_dir || event.click_count() == 2 {
                                            this.open_sql_folder_entry(&open_path, is_dir, window, cx);
                                        }
                                    }))
                                    .flex()
                                    .items_center()
                                    .gap(px(6.0))
                                    .child(
                                        div().w(px(12.0)).flex_shrink_0().when(is_dir, |el| {
                                            el.child(Icon::empty()
                                                .path(if expanded { "icons/chevron-down.svg" } else { "icons/chevron-right.svg" })
                                                .size(px(10.0)).text_color(palette.secondary))
                                        }),
                                    )
                                    .child(
                                        Icon::empty()
                                            .path(if is_dir {
                                                if expanded { "icons/folder-open.svg" } else { "icons/folder.svg" }
                                            } else {
                                                "icons/file-code.svg"
                                            })
                                            .size(px(14.0))
                                            .flex_shrink_0()
                                            .text_color(palette.secondary),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(12.0))
                                            .text_color(palette.text)
                                            .flex_1().min_w_0().truncate()
                                            .when(selected, |label| label.font_weight(gpui::FontWeight::MEDIUM))
                                            .child(entry.name.clone()),
                                    )
                                    .when(opened, |row| row.child(div().size(px(4.0)).rounded_full()
                                        .flex_shrink_0().bg(palette.secondary)))
                                    .when(is_dir, |row| sql_file_drop(row, relative.clone(), palette, cx))
                                    .when(!is_dir, |row| {
                                        row.on_drag(
                                            SqlFileDrag { name: entry.name.clone(), relative: relative.clone(), palette },
                                            |drag, _, _, cx| cx.new(|_| drag.clone()),
                                        )
                                    });
                                Some(div().id(SharedString::from(format!("sql-folder-entry:{}", relative.display()))).px(px(6.0)).child(
                                    row.context_menu(move |menu, _, _| {
                                        let (rename_app, rename_path) = (app.clone(), menu_path.clone());
                                        let (delete_app, delete_path) = (app.clone(), menu_path.clone());
                                        menu.item(PopupMenuItem::new("Rename…").on_click(move |_, window, cx| {
                                            let (app, relative) = (rename_app.clone(), rename_path.clone());
                                            window.defer(cx, move |window, cx| {
                                                let _ = app.update(cx, |app, cx| {
                                                    app.open_sql_folder_name_dialog(
                                                        super::SqlFolderNameAction::Rename { relative, directory: is_dir },
                                                        window, cx,
                                                    );
                                                });
                                            });
                                        }))
                                        .item(PopupMenuItem::new("Delete…").on_click(move |_, _, cx| {
                                            let _ = delete_app.update(cx, |app, cx| {
                                                app.confirm_action = Some(super::ConfirmAction::DeleteSqlFolderEntry {
                                                    relative: delete_path.clone(), directory: is_dir,
                                                });
                                                cx.notify();
                                            });
                                        }))
                                    }),
                                )
                                    .into_any_element())
                        }).collect::<Vec<_>>()
                    },
                )).flex_1().min_h_0().into_any_element()
            })
            .child(div().h(px(30.0)).flex_shrink_0().px(px(12.0)).border_t_1().border_color(palette.line)
                .flex().items_center().justify_between().gap(px(8.0)).text_size(px(10.0)).text_color(palette.muted)
                .child(format!("{file_count} {}", if file_count == 1 { "file shown" } else { "files shown" }))
                .child("Double-click to open"))
    }
}
