//! A separate table entity keeps scrolling independent from the SQL editor.
//! gpui-component virtualizes both rows and columns, including sticky headers.
use super::result_selection::{Cell, CellSelection, SelectionKind, copy_region};
use crate::{
    models::{DbEngine, SqlExecutionResult},
    sql::{excel_import::SqlMode, utils::format_cell_display},
};
use gpui::{
    App, Context, Focusable, InteractiveElement, IntoElement, MouseButton, ParentElement,
    SharedString, Styled, Window, div, prelude::FluentBuilder, px,
};
use gpui_component::{
    ActiveTheme,
    menu::{PopupMenu, PopupMenuItem},
    table::{Column, TableDelegate, TableState},
};
use std::{collections::HashMap, sync::Arc};

gpui::actions!(
    result_grid,
    [
        CopyCells,
        CopyCellsWithHeaders,
        SelectAllCells,
        ClearCells,
        CellUp,
        CellDown,
        CellLeft,
        CellRight,
        ExtendUp,
        ExtendDown,
        ExtendLeft,
        ExtendRight
    ]
);

pub fn init(cx: &mut App) {
    let context = Some("ResultGrid > Table");
    cx.bind_keys([
        gpui::KeyBinding::new("cmd-c", CopyCells, context),
        gpui::KeyBinding::new("ctrl-c", CopyCells, context),
        gpui::KeyBinding::new("cmd-shift-c", CopyCellsWithHeaders, context),
        gpui::KeyBinding::new("ctrl-shift-c", CopyCellsWithHeaders, context),
        gpui::KeyBinding::new("cmd-a", SelectAllCells, context),
        gpui::KeyBinding::new("ctrl-a", SelectAllCells, context),
        gpui::KeyBinding::new("escape", ClearCells, context),
        gpui::KeyBinding::new("up", CellUp, context),
        gpui::KeyBinding::new("down", CellDown, context),
        gpui::KeyBinding::new("left", CellLeft, context),
        gpui::KeyBinding::new("right", CellRight, context),
        gpui::KeyBinding::new("shift-up", ExtendUp, context),
        gpui::KeyBinding::new("shift-down", ExtendDown, context),
        gpui::KeyBinding::new("shift-left", ExtendLeft, context),
        gpui::KeyBinding::new("shift-right", ExtendRight, context),
    ]);
}

const MAX_CACHED_CELLS: usize = 4096;
const MAX_PREVIEW_CHARS: usize = 256;

pub struct ResultTable {
    pub result: Arc<SqlExecutionResult>,
    pub set_index: usize,
    columns: Vec<Column>,
    sql_copy: Option<(DbEngine, gpui::WeakEntity<super::MaxLearningApp>)>,
    pub rendered_cells: u64,
    pub cache_misses: u64,
    pub cell_build_micros: u128,
    profile: bool,
    pub selection: Option<CellSelection>,
    dragging: bool,
    previews: HashMap<(usize, usize), (SharedString, bool)>,
    prev_previews: HashMap<(usize, usize), (SharedString, bool)>,
}

pub const RESULT_ROW_HEIGHT: f32 = 26.0;
pub const RESULT_SCROLLBAR_GUTTER: f32 = 16.0;
const SCROLLBAR_INSET: f32 = 3.0;
const SCROLLBAR_TRACK: f32 = 10.0;
const ROW_NUMBER_WIDTH: f32 = 46.0;

impl ResultTable {
    pub fn new(result: Arc<SqlExecutionResult>, set_index: usize) -> Self {
        let set = &result.result_sets[set_index];
        let sample_rows = set.rows.len().min(20);
        let mut columns = vec![
            Column::new("row-number", "")
                .width(px(ROW_NUMBER_WIDTH))
                .fixed_left()
                .p_0()
                .resizable(false)
                .movable(false),
        ];
        columns.extend(set.columns.iter().enumerate().map(|(index, name)| {
            let mut max_chars = name.chars().count();
            for row in set.rows.iter().take(sample_rows) {
                let len = match row.get(name) {
                    Some(serde_json::Value::String(s)) => s.chars().take(36).count(),
                    Some(serde_json::Value::Null) | None => 4,
                    Some(v) => format_cell_display(v).chars().take(36).count(),
                };
                max_chars = max_chars.max(len);
            }
            let width = (max_chars.clamp(8, 34) as f32 * 7.5 + 28.0).clamp(88.0, 260.0);
            Column::new(format!("column-{index}"), name.clone())
                .width(px(width))
                .p_0()
                .movable(false)
        }));
        Self {
            result,
            set_index,
            columns,
            sql_copy: None,
            previews: HashMap::new(),
            prev_previews: HashMap::new(),
            rendered_cells: 0,
            cache_misses: 0,
            cell_build_micros: 0,
            profile: std::env::var_os("MAX_LEARNING_PROFILE_UI").is_some(),
            selection: None,
            dragging: false,
        }
    }

    pub(super) fn with_sql_copy(
        mut self,
        engine: DbEngine,
        app: gpui::WeakEntity<super::MaxLearningApp>,
    ) -> Self {
        self.sql_copy = Some((engine, app));
        self
    }

    fn dimensions(&self) -> (usize, usize) {
        let set = &self.result.result_sets[self.set_index];
        (set.rows.len(), set.columns.len())
    }

    pub fn copy_text(&self, headers: bool, csv: bool, fallback_all: bool) -> String {
        let selection = self
            .selection
            .or_else(|| fallback_all.then(|| CellSelection::new(0, 0, SelectionKind::All)));
        selection
            .map(|selection| {
                copy_region(
                    &self.result.result_sets[self.set_index],
                    selection,
                    headers,
                    csv,
                )
            })
            .unwrap_or_default()
    }

    fn select(&mut self, row: usize, column: usize, kind: SelectionKind, extend: bool) {
        if extend && let Some(selection) = self.selection.as_mut() {
            selection.kind = kind;
            selection.focus = Cell { row, column };
        } else {
            self.selection = Some(CellSelection::new(row, column, kind));
        }
        self.dragging = true;
    }

    fn contains(&self, row: usize, column: usize) -> bool {
        let (rows, columns) = self.dimensions();
        self.selection
            .and_then(|s| s.bounds(rows, columns))
            .is_some_and(|r| r.rows.contains(&row) && r.columns.contains(&column))
    }

    fn extend_drag(&mut self, row: Option<usize>, column: Option<usize>) -> bool {
        self.dragging
            && self
                .selection
                .as_mut()
                .is_some_and(|selection| selection.extend_drag(row, column))
    }

    pub(super) fn clear_selection(&mut self) {
        self.selection = None;
        self.dragging = false;
    }

    fn preview(&mut self, row: usize, column: usize) -> (SharedString, bool) {
        if let Some(cached) = self.previews.get(&(row, column)) {
            return cached.clone();
        }
        if let Some(cached) = self.prev_previews.get(&(row, column)) {
            let entry = cached.clone();
            if self.previews.len() >= MAX_CACHED_CELLS {
                std::mem::swap(&mut self.prev_previews, &mut self.previews);
                self.previews.clear();
            }
            self.previews.insert((row, column), entry.clone());
            return entry;
        }
        if self.profile {
            self.cache_misses += 1;
        }
        let set = &self.result.result_sets[self.set_index];
        let value = set.rows[row]
            .get(&set.columns[column])
            .unwrap_or(&serde_json::Value::Null);
        let preview: SharedString = cell_preview(value).into();
        let entry = (preview, value.is_null());
        // Bound memory across thousands of rows while keeping the active viewport warm.
        if self.previews.len() >= MAX_CACHED_CELLS {
            std::mem::swap(&mut self.prev_previews, &mut self.previews);
            self.previews.clear();
        }
        self.previews.insert((row, column), entry.clone());
        entry
    }
}

/// Cell previews are bounded. Copy uses the original server value.
fn cell_preview(value: &serde_json::Value) -> String {
    let text = match value {
        serde_json::Value::String(text) => std::borrow::Cow::Borrowed(text.as_str()),
        _ => std::borrow::Cow::Owned(format_cell_display(value)),
    };
    let mut chars = text.chars();
    let mut preview: String = chars
        .by_ref()
        .take(MAX_PREVIEW_CHARS)
        .map(|c| match c {
            '\n' | '\r' | '\t' => ' ',
            _ => c,
        })
        .collect();
    if chars.next().is_some() {
        preview.push('…');
    }
    preview
}

impl TableDelegate for ResultTable {
    fn render_last_empty_col(
        &mut self,
        _: &mut Window,
        _: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        div()
    }

    fn columns_count(&self, _: &App) -> usize {
        self.columns.len()
    }
    fn rows_count(&self, _: &App) -> usize {
        self.result.result_sets[self.set_index].rows.len()
    }
    fn is_eof(&self, _: &App) -> bool {
        // The full result is already available. Disable the component's load-more task.
        false
    }
    fn column(&self, index: usize, _: &App) -> &Column {
        &self.columns[index]
    }

    fn render_th(
        &mut self,
        index: usize,
        _: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        div()
            .size_full()
            .px(px(if index == 0 { 4.0 } else { 8.0 }))
            .cursor_pointer()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |table, event: &gpui::MouseDownEvent, window, cx| {
                    let kind = if index == 0 {
                        SelectionKind::All
                    } else {
                        SelectionKind::Columns
                    };
                    table.delegate_mut().select(
                        0,
                        index.saturating_sub(1),
                        kind,
                        event.modifiers.shift,
                    );
                    window.focus(&table.focus_handle(cx));
                    cx.notify();
                }),
            )
            .on_mouse_move(
                cx.listener(move |table, event: &gpui::MouseMoveEvent, _, cx| {
                    if event.pressed_button == Some(MouseButton::Left)
                        && table.delegate_mut().extend_drag(None, index.checked_sub(1))
                    {
                        cx.notify();
                    }
                }),
            )
            .flex()
            .items_center()
            .overflow_hidden()
            .child(
                div()
                    .truncate()
                    .text_size(px(12.0))
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .text_color(cx.theme().foreground)
                    .child(self.columns[index].name.clone()),
            )
    }

    fn render_td(
        &mut self,
        row: usize,
        column: usize,
        _: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        let started = self.profile.then(std::time::Instant::now);
        let (text, is_null) = if column == 0 {
            ((row + 1).to_string().into(), true)
        } else {
            self.preview(row, column - 1)
        };
        let data_column = column.saturating_sub(1);
        let selected = self.contains(row, data_column);
        let focused = column > 0
            && self.selection.is_some_and(|s| {
                s.kind == SelectionKind::Cells
                    && s.focus
                        == Cell {
                            row,
                            column: data_column,
                        }
            });
        let element = div()
            .relative()
            .size_full()
            .px(px(if column == 0 { 6.0 } else { 8.0 }))
            .flex()
            .items_center()
            .when(column == 0, |el| {
                el.justify_end()
                    .bg(if selected {
                        cx.theme().primary.opacity(0.14)
                    } else {
                        cx.theme().table_head
                    })
                    .text_size(px(11.0))
            })
            .when(column > 0, |el| {
                el.text_size(px(13.0))
                    .border_r_1()
                    .border_color(cx.theme().table_row_border)
                    .when(selected, |el| el.bg(cx.theme().primary.opacity(0.16)))
            })
            .when(focused, |el| {
                el.child(
                    div()
                        .absolute()
                        .inset_0()
                        .border_1()
                        .border_color(cx.theme().primary),
                )
            })
            .text_color(if is_null {
                cx.theme().muted_foreground
            } else {
                cx.theme().foreground
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |table, event: &gpui::MouseDownEvent, window, cx| {
                    let kind = if column == 0 {
                        SelectionKind::Rows
                    } else {
                        SelectionKind::Cells
                    };
                    table
                        .delegate_mut()
                        .select(row, data_column, kind, event.modifiers.shift);
                    window.focus(&table.focus_handle(cx));
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |table, _, window, cx| {
                    window.focus(&table.focus_handle(cx));
                    if !table.delegate().contains(row, data_column) {
                        table
                            .delegate_mut()
                            .select(row, data_column, SelectionKind::Cells, false);
                        table.delegate_mut().dragging = false;
                        cx.notify();
                    }
                }),
            )
            .on_mouse_move(
                cx.listener(move |table, event: &gpui::MouseMoveEvent, _, cx| {
                    if event.pressed_button == Some(MouseButton::Left)
                        && table
                            .delegate_mut()
                            .extend_drag(Some(row), column.checked_sub(1))
                    {
                        cx.notify();
                    }
                }),
            )
            .child(div().truncate().child(text));
        if let Some(started) = started {
            self.rendered_cells += 1;
            self.cell_build_micros += started.elapsed().as_micros();
        }
        element
    }
    fn context_menu(
        &mut self,
        row: usize,
        menu: PopupMenu,
        _: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> PopupMenu {
        let copy = cx.entity();
        let headers = copy.clone();
        let csv = copy.clone();
        let all = copy.clone();
        let mut menu = menu
            .item(PopupMenuItem::new("Copy").on_click(move |_, _, cx| {
                let text = copy.read(cx).delegate().copy_text(false, false, true);
                cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
            }))
            .item(
                PopupMenuItem::new("Copy with Headers").on_click(move |_, _, cx| {
                    let text = headers.read(cx).delegate().copy_text(true, false, true);
                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
                }),
            )
            .item(PopupMenuItem::new("Copy as CSV").on_click(move |_, _, cx| {
                let text = csv.read(cx).delegate().copy_text(true, true, true);
                cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
            }));
        if let Some((engine, app)) = &self.sql_copy {
            let (rows, columns) = self.dimensions();
            let selection = self
                .selection
                .unwrap_or_else(|| CellSelection::new(row, 0, SelectionKind::Rows))
                .bounds(rows, columns);
            for (label, mode) in [
                ("Copy as INSERT", SqlMode::Insert),
                ("Copy as UPDATE", SqlMode::Update),
            ] {
                let (result, selection, app, engine, index) = (
                    self.result.clone(),
                    selection.clone(),
                    app.clone(),
                    *engine,
                    self.set_index,
                );
                menu = menu.item(
                    PopupMenuItem::new(label)
                        .disabled(selection.is_none())
                        .on_click(move |_, window, cx| {
                            if let Some(selection) = selection.clone() {
                                let (app, result) = (app.clone(), result.clone());
                                window.defer(cx, move |window, cx| {
                                    let _ = app.update(cx, |app, cx| {
                                        app.open_result_copy(
                                            result, index, selection, engine, mode, window, cx,
                                        );
                                    });
                                });
                            }
                        }),
                );
            }
        }
        menu.item(PopupMenuItem::separator())
            .item(PopupMenuItem::new("Select All").on_click(move |_, _, cx| {
                all.update(cx, |table, cx| {
                    table.delegate_mut().selection =
                        Some(CellSelection::new(0, 0, SelectionKind::All));
                    cx.notify();
                })
            }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn preview_cache_stays_bounded_across_wide_scrolls() {
        use crate::models::SqlResultSet;
        let columns: Vec<String> = (0..50).map(|i| format!("c{i}")).collect();
        let rows = (0..100)
            .map(|r| {
                columns
                    .iter()
                    .enumerate()
                    .map(|(c, name)| (name.clone(), json!(r * 50 + c)))
                    .collect()
            })
            .collect();
        let result = Arc::new(SqlExecutionResult {
            result_sets: vec![SqlResultSet {
                columns,
                rows,
                ..Default::default()
            }],
            ..Default::default()
        });
        let mut table = ResultTable::new(result.clone(), 0);
        for row in 0..100 {
            for col in 0..50 {
                assert_eq!(
                    table.preview(row, col).0.as_ref(),
                    (row * 50 + col).to_string()
                );
                assert!(table.previews.len() <= MAX_CACHED_CELLS);
            }
        }
        assert_eq!(result.result_sets[0].rows[99]["c49"], json!(4999));
    }

    #[test]
    fn previews_bound_large_unicode_values_without_changing_export_data() {
        let original = "Tiếng Việt 😀\n".repeat(1000);
        let value = json!(original);
        let preview = cell_preview(&value);
        assert_eq!(preview.chars().count(), MAX_PREVIEW_CHARS + 1);
        assert!(preview.ends_with('…'));
        assert!(!preview.contains('\n'));
        assert_eq!(value.as_str().unwrap(), original);
        assert_eq!(cell_preview(&json!(null)), "NULL");
    }
}

#[derive(Clone, Copy, Debug)]
enum ScrollbarDrag {
    Vertical {
        start_mouse_y: f32,
        start_scroll_y: f32,
        track_travel: f32,
        max_scroll_y: f32,
    },
    Horizontal {
        start_mouse_x: f32,
        start_scroll_x: f32,
        track_travel: f32,
        max_scroll_x: f32,
    },
}

/// Coordinate horizontal/vertical wheel gestures and scrollbar thumb dragging
/// in the capture phase without gpui-component's heavy built-in Scrollbar timers.
fn grid_interaction_mask(
    view: &gpui::Entity<ResultGridView>,
    state: &gpui::Entity<TableState<ResultTable>>,
    stack_scroll: Option<gpui::ScrollHandle>,
    app_entity_id: Option<gpui::EntityId>,
    active_drag: Option<ScrollbarDrag>,
) -> impl IntoElement {
    let view = view.clone();
    let state = state.clone();
    gpui::canvas(
        |_, _, _| (),
        move |bounds, _, window, cx| {
            let visible_bounds = bounds.intersect(&window.content_mask().bounds);
            if state.read(cx).delegate().dragging {
                let selection_table = state.clone();
                window.on_mouse_event(move |event: &gpui::MouseMoveEvent, phase, window, cx| {
                    if phase.capture()
                        && (event.pressed_button != Some(MouseButton::Left)
                            || !selection_table.focus_handle(cx).is_focused(window))
                    {
                        selection_table.update(cx, |table, _| {
                            table.delegate_mut().dragging = false;
                        });
                    }
                });
            }
            if let Some(drag) = active_drag {
                let state_move = state.clone();
                let drag_view = view.clone();
                window.on_mouse_event(move |event: &gpui::MouseMoveEvent, phase, _, cx| {
                    if !phase.capture() {
                        return;
                    }
                    if event.pressed_button != Some(MouseButton::Left) {
                        drag_view.update(cx, |view, cx| {
                            view.scrollbar_drag = None;
                            cx.notify();
                        });
                        return;
                    }
                    state_move.update(cx, |table, cx| match drag {
                        ScrollbarDrag::Vertical {
                            start_mouse_y,
                            start_scroll_y,
                            track_travel,
                            max_scroll_y,
                        } => {
                            let delta_y = f32::from(event.position.y) - start_mouse_y;
                            let next_y = (start_scroll_y + (delta_y / track_travel) * max_scroll_y)
                                .clamp(0.0, max_scroll_y);
                            let base = table.vertical_scroll_handle.0.borrow().base_handle.clone();
                            let cur = base.offset();
                            if (f32::from(cur.y) + next_y).abs() > 0.5 {
                                base.set_offset(gpui::point(cur.x, px(-next_y)));
                                cx.notify();
                            }
                        }
                        ScrollbarDrag::Horizontal {
                            start_mouse_x,
                            start_scroll_x,
                            track_travel,
                            max_scroll_x,
                        } => {
                            let delta_x = f32::from(event.position.x) - start_mouse_x;
                            let next_x = (start_scroll_x + (delta_x / track_travel) * max_scroll_x)
                                .clamp(0.0, max_scroll_x);
                            let handle = &table.horizontal_scroll_handle;
                            let cur = handle.offset();
                            if (f32::from(cur.x) + next_x).abs() > 0.5 {
                                handle.set_offset(gpui::point(px(-next_x), cur.y));
                                cx.notify();
                            }
                        }
                    });
                    cx.stop_propagation();
                });
            }

            let release_table = state.clone();
            let release_view = view.clone();
            window.on_mouse_event(move |event: &gpui::MouseUpEvent, phase, _, cx| {
                if phase.capture() && event.button == MouseButton::Left {
                    if release_table.read(cx).delegate().dragging {
                        release_table.update(cx, |table, _| table.delegate_mut().dragging = false);
                    }
                    if active_drag.is_some() {
                        release_view.update(cx, |v, cx| {
                            v.scrollbar_drag = None;
                            cx.notify();
                        });
                    }
                }
            });

            let state = state.clone();
            let stack_scroll = stack_scroll.clone();
            window.on_mouse_event(move |event: &gpui::ScrollWheelEvent, phase, window, cx| {
                if !phase.capture() || !visible_bounds.contains(&event.position) {
                    return;
                }
                let delta = event.delta.pixel_delta(window.line_height());
                let (horizontal, vertical) =
                    if event.modifiers.shift && delta.x.abs() < delta.y.abs() {
                        (delta.y, px(0.0))
                    } else {
                        (delta.x, delta.y)
                    };
                if horizontal == px(0.0) && vertical == px(0.0) {
                    return;
                }

                // Always stop propagation in capture phase so TableState's internal
                // uniform_list never double-scrolls or mutates unclamped scroll offsets.
                cx.stop_propagation();

                let outer_max_y = stack_scroll
                    .as_ref()
                    .map(|h| h.max_offset().height.max(px(0.0)))
                    .unwrap_or(px(0.0));
                let force_outer =
                    (event.modifiers.alt || event.modifiers.platform || event.modifiers.control)
                        && outer_max_y > px(0.5);

                let remaining_y = state.update(cx, |table, cx| {
                    let mut changed = false;
                    if horizontal != px(0.0) {
                        let handle = &table.horizontal_scroll_handle;
                        let max_x = f32::from(handle.max_offset().width).max(0.0);
                        let mut offset = handle.offset();
                        let next_x = (offset.x + horizontal).clamp(px(-max_x), px(0.0));
                        if (next_x - offset.x).abs() > px(0.05) {
                            offset.x = next_x;
                            handle.set_offset(offset);
                            changed = true;
                        }
                    }
                    let rem_y = if force_outer || vertical == px(0.0) {
                        vertical
                    } else {
                        let (rows_count, _) = table.delegate().dimensions();
                        let row_height = px(RESULT_ROW_HEIGHT);
                        let base = table.vertical_scroll_handle.0.borrow().base_handle.clone();
                        let viewport_h = base.bounds().size.height;
                        let max_y = if viewport_h > px(0.0) {
                            (row_height * rows_count as f32 - viewport_h).max(px(0.0))
                        } else {
                            base.max_offset().height.max(px(0.0))
                        };
                        let offset = base.offset();
                        let next_y = (offset.y + vertical).clamp(-max_y, px(0.0));
                        if (next_y - offset.y).abs() > px(0.05) {
                            base.set_offset(gpui::point(offset.x, next_y));
                            changed = true;
                        }
                        vertical - (next_y - offset.y)
                    };
                    if changed {
                        cx.notify();
                    }
                    rem_y
                });

                if remaining_y.abs() > px(0.05)
                    && outer_max_y > px(0.5)
                    && let Some(ref stack_handle) = stack_scroll
                {
                    let offset = stack_handle.offset();
                    let next_y = (offset.y + remaining_y).clamp(-outer_max_y, px(0.0));
                    if (next_y - offset.y).abs() > px(0.05) {
                        stack_handle.set_offset(gpui::point(offset.x, next_y));
                        if let Some(app_id) = app_entity_id {
                            cx.notify(app_id);
                        }
                    }
                }
            });
        },
    )
    .absolute()
    .inset_0()
}

/// Cache the complete table subtree. Editor caret blinks and keystrokes must not
/// relayout an unchanged result set; only table events invalidate this view.
pub struct ResultGridView {
    pub table: gpui::Entity<TableState<ResultTable>>,
    pub stack_scroll_handle: gpui::ScrollHandle,
    pub app_entity_id: Option<gpui::EntityId>,
    scrollbar_drag: Option<ScrollbarDrag>,
    _table_subscription: gpui::Subscription,
    _theme_subscription: gpui::Subscription,
    focus_subscription: Option<gpui::Subscription>,
}

impl ResultGridView {
    pub(super) fn track_workspace_focus(
        &mut self,
        app: gpui::WeakEntity<super::MaxLearningApp>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let focus = self.table.focus_handle(cx);
        let grid_id = cx.entity_id();
        self.focus_subscription = Some(cx.on_focus(&focus, window, move |_, _, cx| {
            let _ = app.update(cx, |app, cx| {
                app.clear_result_selections_except(Some(grid_id), cx);
            });
        }));
    }

    fn move_cell(
        &mut self,
        row_delta: isize,
        column_delta: isize,
        extend: bool,
        cx: &mut Context<Self>,
    ) {
        self.table.update(cx, |table, cx| {
            let data = table.delegate_mut();
            let (rows, columns) = data.dimensions();
            if rows == 0 || columns == 0 {
                return;
            }
            let from = data
                .selection
                .map(|s| s.focus)
                .unwrap_or(Cell { row: 0, column: 0 });
            let cell = Cell {
                row: from.row.saturating_add_signed(row_delta).min(rows - 1),
                column: from
                    .column
                    .saturating_add_signed(column_delta)
                    .min(columns - 1),
            };
            data.select(cell.row, cell.column, SelectionKind::Cells, extend);
            data.dragging = false;
            table.scroll_to_row(cell.row, cx);
            table.scroll_to_col(cell.column + 1, cx);
            cx.notify();
        });
    }

    fn copy(&self, headers: bool, cx: &mut Context<Self>) {
        if self.table.read(cx).delegate().selection.is_some() {
            let text = self
                .table
                .read(cx)
                .delegate()
                .copy_text(headers, false, false);
            cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
        }
    }

    pub fn new_with_stack_scroll(
        table: gpui::Entity<TableState<ResultTable>>,
        stack_scroll_handle: gpui::ScrollHandle,
        app_entity_id: Option<gpui::EntityId>,
        cx: &mut Context<Self>,
    ) -> Self {
        let table_subscription = cx.observe(&table, |_, _, cx| cx.notify());
        let theme_subscription = cx.observe_global::<gpui_component::Theme>(|_, cx| cx.notify());
        Self {
            table,
            stack_scroll_handle,
            app_entity_id,
            scrollbar_drag: None,
            _table_subscription: table_subscription,
            _theme_subscription: theme_subscription,
            focus_subscription: None,
        }
    }
}

impl gpui::Render for ResultGridView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        use gpui_component::{Sizable, table::Table};

        let table = self.table.read(cx);
        let grid_width = table.content_width();
        let grid_height = px(RESULT_ROW_HEIGHT * (1.0 + table.delegate().dimensions().0 as f32));
        let (v_metrics, h_metrics, measured, v_handle, h_handle) = {
            let table = self.table.read(cx);
            let (rows_count, _) = table.delegate().dimensions();
            let content_h = RESULT_ROW_HEIGHT * (rows_count as f32);
            let v_base = table.vertical_scroll_handle.0.borrow().base_handle.clone();
            let v_bounds = v_base.bounds();
            let viewport_h = f32::from(v_bounds.size.height);
            let max_y = (content_h - viewport_h).max(0.0);
            let scroll_y = (-f32::from(v_base.offset().y)).clamp(0.0, max_y);

            let h_handle = table.horizontal_scroll_handle.clone();
            let h_bounds = h_handle.bounds();
            let viewport_w = f32::from(h_bounds.size.width);
            let max_x = f32::from(h_handle.max_offset().width).max(0.0);
            let content_w = viewport_w + max_x;
            let scroll_x = (-f32::from(h_handle.offset().x)).clamp(0.0, max_x);

            // Keep the gutters reserved so selecting cells never changes the grid layout.
            let show_scrollbars = table.delegate().selection.is_some()
                || table.delegate().result.result_sets.len() == 1;
            let has_v = show_scrollbars && viewport_h > 2.0 * SCROLLBAR_INSET + 1.0 && max_y > 1.0;
            let has_h = show_scrollbars && viewport_w > 2.0 * SCROLLBAR_INSET + 1.0 && max_x > 1.0;

            let v_info = has_v.then(|| {
                let track_h = viewport_h - 2.0 * SCROLLBAR_INSET;
                let thumb_h = ((viewport_h / content_h) * track_h)
                    .max(22.0)
                    .min(track_h - 1.0);
                let travel = track_h - thumb_h;
                let thumb_top = ((scroll_y / max_y) * travel).clamp(0.0, travel);
                (v_base.clone(), thumb_top, thumb_h, travel, max_y, scroll_y)
            });

            let h_info = has_h.then(|| {
                let track_w = viewport_w - 2.0 * SCROLLBAR_INSET;
                let thumb_w = ((viewport_w / content_w) * track_w)
                    .max(24.0)
                    .min(track_w - 1.0);
                let travel = track_w - thumb_w;
                let thumb_left = ((scroll_x / max_x) * travel).clamp(0.0, travel);
                (
                    h_handle.clone(),
                    thumb_left,
                    thumb_w,
                    travel,
                    max_x,
                    scroll_x,
                )
            });

            let measured = (
                v_bounds.size.height,
                h_bounds.size.width,
                h_handle.max_offset().width,
            );
            (v_info, h_info, measured, v_base, h_handle)
        };

        let view_entity = cx.entity();
        let dragging_v = matches!(self.scrollbar_drag, Some(ScrollbarDrag::Vertical { .. }));
        let dragging_h = matches!(self.scrollbar_drag, Some(ScrollbarDrag::Horizontal { .. }));

        div()
            .id("result-grid-view")
            .key_context("ResultGrid")
            .on_action(cx.listener(|this, _: &CopyCells, _, cx| this.copy(false, cx)))
            .on_action(cx.listener(|this, _: &CopyCellsWithHeaders, _, cx| this.copy(true, cx)))
            .on_action(cx.listener(|this, _: &SelectAllCells, _, cx| {
                this.table.update(cx, |table, cx| {
                    table.delegate_mut().selection =
                        Some(CellSelection::new(0, 0, SelectionKind::All));
                    cx.notify();
                })
            }))
            .on_action(cx.listener(|this, _: &ClearCells, _, cx| {
                this.table.update(cx, |table, cx| {
                    table.delegate_mut().clear_selection();
                    cx.notify();
                })
            }))
            .on_action(cx.listener(|this, _: &CellUp, _, cx| this.move_cell(-1, 0, false, cx)))
            .on_action(cx.listener(|this, _: &CellDown, _, cx| this.move_cell(1, 0, false, cx)))
            .on_action(cx.listener(|this, _: &CellLeft, _, cx| this.move_cell(0, -1, false, cx)))
            .on_action(cx.listener(|this, _: &CellRight, _, cx| this.move_cell(0, 1, false, cx)))
            .on_action(cx.listener(|this, _: &ExtendUp, _, cx| this.move_cell(-1, 0, true, cx)))
            .on_action(cx.listener(|this, _: &ExtendDown, _, cx| this.move_cell(1, 0, true, cx)))
            .on_action(cx.listener(|this, _: &ExtendLeft, _, cx| this.move_cell(0, -1, true, cx)))
            .on_action(cx.listener(|this, _: &ExtendRight, _, cx| this.move_cell(0, 1, true, cx)))
            .relative()
            .size_full()
            .overflow_hidden()
            .child(
                div()
                    .size_full()
                    .max_w(grid_width + px(RESULT_SCROLLBAR_GUTTER))
                    .pr(px(RESULT_SCROLLBAR_GUTTER))
                    .pb(px(RESULT_SCROLLBAR_GUTTER))
                    .child(
                        div()
                            .size_full()
                            .relative()
                            .overflow_hidden()
                            .child(
                                Table::new(&self.table)
                                    .xsmall()
                                    .stripe(false)
                                    .bordered(false)
                                    .scrollbar_visible(false, false),
                            )
                            // Paint the compact grid edge inside its bounds, independent of the resize handle.
                            .child(
                                div()
                                    .absolute()
                                    .top_0()
                                    .left(grid_width - px(1.0))
                                    .w(px(1.0))
                                    .h(grid_height)
                                    .max_h_full()
                                    .bg(cx.theme().border),
                            ),
                    ),
            )
            .child(
                gpui::canvas(|_, _, _| (), {
                    let view_id = view_entity.entity_id();
                    move |_, _, window, _| {
                        let actual = (
                            v_handle.bounds().size.height,
                            h_handle.bounds().size.width,
                            h_handle.max_offset().width,
                        );
                        // Scroll bounds are populated in layout, after this view renders.
                        if measured != actual {
                            window.on_next_frame(move |_, cx| cx.notify(view_id));
                        }
                    }
                })
                .absolute()
                .inset_0(),
            )
            .child(grid_interaction_mask(
                &view_entity,
                &self.table,
                Some(self.stack_scroll_handle.clone()),
                self.app_entity_id,
                self.scrollbar_drag,
            ))
            .when_some(
                v_metrics,
                |el, (v_base, thumb_top, thumb_h, travel, max_y, scroll_y)| {
                    el.child(
                        div()
                            .id("result-v-scrollbar")
                            .occlude()
                            .absolute()
                            .top(px(RESULT_ROW_HEIGHT + SCROLLBAR_INSET))
                            .right(px(SCROLLBAR_INSET))
                            .bottom(px(RESULT_SCROLLBAR_GUTTER + SCROLLBAR_INSET))
                            .w(px(SCROLLBAR_TRACK))
                            .cursor_pointer()
                            .hover(|s| s.bg(cx.theme().foreground.opacity(0.04)))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, event: &gpui::MouseDownEvent, _, cx| {
                                    let click_y =
                                        f32::from(event.position.y - v_base.bounds().origin.y)
                                            - SCROLLBAR_INSET;
                                    let next_scroll_y =
                                        if click_y >= thumb_top && click_y <= thumb_top + thumb_h {
                                            scroll_y
                                        } else {
                                            let target_top =
                                                (click_y - thumb_h * 0.5).clamp(0.0, travel);
                                            let jumped = (target_top / travel) * max_y;
                                            let cur = v_base.offset();
                                            v_base.set_offset(gpui::point(cur.x, px(-jumped)));
                                            this.table.update(cx, |_, cx| cx.notify());
                                            jumped
                                        };
                                    this.scrollbar_drag = Some(ScrollbarDrag::Vertical {
                                        start_mouse_y: f32::from(event.position.y),
                                        start_scroll_y: next_scroll_y,
                                        track_travel: travel,
                                        max_scroll_y: max_y,
                                    });
                                    cx.stop_propagation();
                                    cx.notify();
                                }),
                            )
                            .child(
                                div()
                                    .absolute()
                                    .top(px(thumb_top))
                                    .right(px(1.0))
                                    .w(px(8.0))
                                    .h(px(thumb_h))
                                    .bg(if dragging_v {
                                        cx.theme().foreground.opacity(0.36)
                                    } else {
                                        cx.theme().foreground.opacity(0.18)
                                    })
                                    .hover(|s| s.bg(cx.theme().foreground.opacity(0.32))),
                            ),
                    )
                },
            )
            .when_some(
                h_metrics,
                |el, (h_handle, thumb_left, thumb_w, travel, max_x, scroll_x)| {
                    el.child(
                        div()
                            .id("result-h-scrollbar")
                            .occlude()
                            .absolute()
                            .left(px(ROW_NUMBER_WIDTH + SCROLLBAR_INSET))
                            .right(px(RESULT_SCROLLBAR_GUTTER + SCROLLBAR_INSET))
                            .bottom(px(SCROLLBAR_INSET))
                            .h(px(SCROLLBAR_TRACK))
                            .cursor_pointer()
                            .hover(|s| s.bg(cx.theme().foreground.opacity(0.04)))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, event: &gpui::MouseDownEvent, _, cx| {
                                    let click_x =
                                        f32::from(event.position.x - h_handle.bounds().origin.x)
                                            - SCROLLBAR_INSET;
                                    let next_scroll_x = if click_x >= thumb_left
                                        && click_x <= thumb_left + thumb_w
                                    {
                                        scroll_x
                                    } else {
                                        let target_left =
                                            (click_x - thumb_w * 0.5).clamp(0.0, travel);
                                        let jumped = (target_left / travel) * max_x;
                                        let cur = h_handle.offset();
                                        h_handle.set_offset(gpui::point(px(-jumped), cur.y));
                                        this.table.update(cx, |_, cx| cx.notify());
                                        jumped
                                    };
                                    this.scrollbar_drag = Some(ScrollbarDrag::Horizontal {
                                        start_mouse_x: f32::from(event.position.x),
                                        start_scroll_x: next_scroll_x,
                                        track_travel: travel,
                                        max_scroll_x: max_x,
                                    });
                                    cx.stop_propagation();
                                    cx.notify();
                                }),
                            )
                            .child(
                                div()
                                    .absolute()
                                    .left(px(thumb_left))
                                    .bottom(px(1.0))
                                    .h(px(8.0))
                                    .w(px(thumb_w))
                                    .bg(if dragging_h {
                                        cx.theme().foreground.opacity(0.36)
                                    } else {
                                        cx.theme().foreground.opacity(0.18)
                                    })
                                    .hover(|s| s.bg(cx.theme().foreground.opacity(0.32))),
                            ),
                    )
                },
            )
    }
}
