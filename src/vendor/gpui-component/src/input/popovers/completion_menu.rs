use std::rc::Rc;

use gpui::{
    Action, AnyElement, App, AppContext, Bounds, Context, DismissEvent, Empty, Entity,
    EventEmitter, FontWeight, HighlightStyle, Hsla, InteractiveElement as _, IntoElement,
    ParentElement, Pixels, Point, Render, RenderOnce, SharedString, Styled, StyledText,
    Subscription, Window, canvas, deferred, div, prelude::FluentBuilder, px, relative, rgb,
};
use lsp_types::{CompletionItem, CompletionItemKind, CompletionTextEdit};

const MAX_MENU_WIDTH: Pixels = px(440.);
const MAX_MENU_HEIGHT: Pixels = px(264.);
const POPOVER_GAP: Pixels = px(4.);

use crate::{
    ActiveTheme, IndexPath, Selectable, actions, h_flex,
    input::{
        self, InputState, RopeExt,
        popovers::{editor_popover, render_markdown},
    },
    label::Label,
    list::{List, ListDelegate, ListEvent, ListState},
};

struct ContextMenuDelegate {
    query: SharedString,
    menu: Entity<CompletionMenu>,
    items: Vec<Rc<CompletionItem>>,
    selected_ix: usize,
}

impl ContextMenuDelegate {
    fn set_items(&mut self, items: Vec<CompletionItem>) {
        self.items = items.into_iter().map(Rc::new).collect();
        self.selected_ix = 0;
    }

    fn selected_item(&self) -> Option<&Rc<CompletionItem>> {
        self.items.get(self.selected_ix)
    }
}

#[derive(IntoElement)]
struct CompletionMenuItem {
    ix: usize,
    item: Rc<CompletionItem>,
    children: Vec<AnyElement>,
    selected: bool,
    highlight_prefix: SharedString,
}

impl CompletionMenuItem {
    fn new(ix: usize, item: Rc<CompletionItem>) -> Self {
        Self {
            ix,
            item,
            children: vec![],
            selected: false,
            highlight_prefix: "".into(),
        }
    }

    fn highlight_prefix(mut self, s: impl Into<SharedString>) -> Self {
        self.highlight_prefix = s.into();
        self
    }
}
impl Selectable for CompletionMenuItem {
    fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    fn is_selected(&self) -> bool {
        self.selected
    }
}

impl ParentElement for CompletionMenuItem {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}
impl RenderOnce for CompletionMenuItem {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let item = self.item;
        let is_dark = cx.theme().mode.is_dark();
        let deprecated = item.deprecated.unwrap_or(false);

        let (badge_text, badge_fg, badge_bg): (&'static str, Hsla, Hsla) = match item.kind {
            Some(CompletionItemKind::FIELD | CompletionItemKind::PROPERTY) => (
                "C",
                rgb(if is_dark { 0x38bdf8 } else { 0x0284c7 }).into(),
                rgb(if is_dark { 0x0c4a6e } else { 0xe0f2fe })
                    .into(),
            ),
            Some(CompletionItemKind::CLASS | CompletionItemKind::STRUCT | CompletionItemKind::INTERFACE) => (
                "T",
                rgb(if is_dark { 0x34d399 } else { 0x059669 }).into(),
                rgb(if is_dark { 0x064e3b } else { 0xd1fae5 })
                    .into(),
            ),
            Some(CompletionItemKind::MODULE) => (
                "S",
                rgb(if is_dark { 0xfbbf24 } else { 0xd97706 }).into(),
                rgb(if is_dark { 0x78350f } else { 0xfef3c7 })
                    .into(),
            ),
            Some(CompletionItemKind::FUNCTION | CompletionItemKind::METHOD) => (
                "ƒ",
                rgb(if is_dark { 0xc084fc } else { 0x7c3aed }).into(),
                rgb(if is_dark { 0x4c1d95 } else { 0xede9fe })
                    .into(),
            ),
            Some(CompletionItemKind::SNIPPET) => (
                "⚡",
                rgb(if is_dark { 0xfb7185 } else { 0xe11d48 }).into(),
                rgb(if is_dark { 0x881337 } else { 0xffe4e6 })
                    .into(),
            ),
            Some(CompletionItemKind::REFERENCE) => (
                "FK",
                rgb(if is_dark { 0x2dd4bf } else { 0x0d9488 }).into(),
                rgb(if is_dark { 0x134e4a } else { 0xccfbf1 })
                    .into(),
            ),
            _ => (
                "K",
                rgb(if is_dark { 0x60a5fa } else { 0x2563eb }).into(),
                rgb(if is_dark { 0x1e3a8a } else { 0xdbeafe })
                    .into(),
            ),
        };

        let prefix = item
            .filter_text
            .as_deref()
            .filter(|s| !s.is_empty())
            .unwrap_or(self.highlight_prefix.as_ref());
        let label_lower = item.label.to_lowercase();
        let prefix_lower = prefix.to_lowercase();
        let highlight_range = if !prefix_lower.is_empty() {
            label_lower.find(&prefix_lower).and_then(|start| {
                let end = (start + prefix_lower.len()).min(item.label.len());
                (item.label.is_char_boundary(start) && item.label.is_char_boundary(end) && start < end)
                    .then_some(start..end)
            })
        } else {
            None
        };

        let highlight_color: Hsla = rgb(if is_dark { 0x60a5fa } else { 0x2563eb }).into();
        let highlights = highlight_range
            .into_iter()
            .map(|range| {
                (
                    range,
                    HighlightStyle {
                        color: Some(highlight_color),
                        font_weight: Some(FontWeight::SEMIBOLD),
                        ..Default::default()
                    },
                )
            })
            .collect::<Vec<_>>();

        let selected_bg = cx.theme().primary.opacity(if is_dark { 0.24 } else { 0.14 });
        let hover_bg = cx.theme().primary.opacity(if is_dark { 0.14 } else { 0.08 });

        h_flex()
            .id(self.ix)
            .w_full()
            .h(px(26.))
            .px(px(6.))
            .gap(px(8.))
            .items_center()
            .justify_between()
            .rounded(px(5.))
            .cursor_pointer()
            .when(deprecated, |this| this.line_through())
            .hover(|this| this.bg(hover_bg))
            .when(self.selected, |this| {
                this.bg(selected_bg)
                    .text_color(cx.theme().foreground)
            })
            .child(
                h_flex()
                    .min_w_0()
                    .flex_1()
                    .items_center()
                    .gap(px(7.))
                    .child(
                        div()
                            .w(px(18.))
                            .h(px(18.))
                            .flex_shrink_0()
                            .rounded(px(4.))
                            .bg(badge_bg.opacity(if is_dark { 0.65 } else { 0.9 }))
                            .flex()
                            .items_center()
                            .justify_center()
                            .font_family("Menlo")
                            .text_size(px(10.))
                            .font_weight(FontWeight::BOLD)
                            .text_color(badge_fg)
                            .child(badge_text),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .font_family("Menlo")
                            .text_size(px(12.))
                            .line_height(relative(1.2))
                            .child(StyledText::new(item.label.clone()).with_highlights(highlights)),
                    ),
            )
            .when_some(
                item.detail.as_deref().filter(|d| !d.is_empty()),
                |this, detail| {
                    this.child(
                        Label::new(detail.to_string())
                            .flex_shrink_0()
                            .text_size(px(11.))
                            .text_color(if self.selected {
                                cx.theme().foreground.opacity(0.78)
                            } else {
                                cx.theme().muted_foreground
                            })
                            .when(deprecated, |this| this.line_through()),
                    )
                },
            )
            .children(self.children)
    }
}

impl EventEmitter<DismissEvent> for ContextMenuDelegate {}

impl ListDelegate for ContextMenuDelegate {
    type Item = CompletionMenuItem;

    fn items_count(&self, _: usize, _: &gpui::App) -> usize {
        self.items.len()
    }

    fn render_item(
        &mut self,
        ix: crate::IndexPath,
        _: &mut Window,
        _: &mut Context<ListState<Self>>,
    ) -> Option<Self::Item> {
        let item = self.items.get(ix.row)?;
        Some(CompletionMenuItem::new(ix.row, item.clone()).highlight_prefix(self.query.clone()))
    }

    fn set_selected_index(
        &mut self,
        ix: Option<crate::IndexPath>,
        _: &mut Window,
        cx: &mut Context<ListState<Self>>,
    ) {
        self.selected_ix = ix.map(|i| i.row).unwrap_or(0);
        cx.notify();
    }

    fn confirm(&mut self, _: bool, window: &mut Window, cx: &mut Context<ListState<Self>>) {
        let Some(item) = self.selected_item() else {
            return;
        };

        self.menu.update(cx, |this, cx| {
            this.select_item(&item, window, cx);
        });
    }
}

/// A context menu for code completions and code actions.
pub struct CompletionMenu {
    offset: usize,
    editor: Entity<InputState>,
    list: Entity<ListState<ContextMenuDelegate>>,
    open: bool,
    bounds: Bounds<Pixels>,

    /// The offset of the first character that triggered the completion.
    pub(crate) trigger_start_offset: Option<usize>,
    query: SharedString,
    _subscriptions: Vec<Subscription>,
}

impl CompletionMenu {
    /// Creates a new `CompletionMenu` with the given offset and completion items.
    ///
    /// NOTE: This element should not call from InputState::new, unless that will stack overflow.
    pub(crate) fn new(
        editor: Entity<InputState>,
        window: &mut Window,
        cx: &mut App,
    ) -> Entity<Self> {
        cx.new(|cx| {
            let view = cx.entity();
            let menu = ContextMenuDelegate {
                query: SharedString::default(),
                menu: view,
                items: vec![],
                selected_ix: 0,
            };

            let list = cx.new(|cx| ListState::new(menu, window, cx));

            let _subscriptions =
                vec![
                    cx.subscribe(&list, |this: &mut Self, _, ev: &ListEvent, cx| {
                        match ev {
                            ListEvent::Confirm(_) => {
                                this.hide(cx);
                            }
                            _ => {}
                        }
                        cx.notify();
                    }),
                ];

            Self {
                offset: 0,
                editor,
                list,
                open: false,
                trigger_start_offset: None,
                query: SharedString::default(),
                bounds: Bounds::default(),
                _subscriptions,
            }
        })
    }

    fn select_item(&mut self, item: &CompletionItem, window: &mut Window, cx: &mut Context<Self>) {
        let offset = self.offset;
        let item = item.clone();
        let mut range = self.trigger_start_offset.unwrap_or(self.offset)..self.offset;

        let editor = self.editor.clone();

        cx.spawn_in(window, async move |_, cx| {
            editor.update_in(cx, |editor, window, cx| {
                editor.completion_inserting = true;

                let mut new_text = item.label.clone();
                if let Some(text_edit) = item.text_edit.as_ref() {
                    match text_edit {
                        CompletionTextEdit::Edit(edit) => {
                            new_text = edit.new_text.clone();
                            range.start = editor.text.position_to_offset(&edit.range.start);
                            range.end = editor.text.position_to_offset(&edit.range.end);
                        }
                        CompletionTextEdit::InsertAndReplace(edit) => {
                            new_text = edit.new_text.clone();
                            range.start = editor.text.position_to_offset(&edit.replace.start);
                            range.end = editor.text.position_to_offset(&edit.replace.end);
                        }
                    }
                } else if let Some(insert_text) = item.insert_text.clone() {
                    new_text = insert_text;
                    range = offset..offset;
                }

                editor.replace_text_in_range_silent(
                    Some(editor.range_to_utf16(&(range.start..range.end.max(editor.cursor())))),
                    &new_text,
                    window,
                    cx,
                );
                editor.completion_inserting = false;
                editor.focus(window, cx);
            })
        })
        .detach();

        self.hide(cx);
    }

    pub(crate) fn handle_action(
        &mut self,
        action: Box<dyn Action>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.open {
            return false;
        }

        if action.partial_eq(&input::IndentInline) {
            cx.propagate();
            self.on_action_enter(window, cx);
            return true;
        }

        cx.propagate();
        if action.partial_eq(&input::Enter { secondary: false }) {
            self.on_action_enter(window, cx);
        } else if action.partial_eq(&input::Escape) {
            self.on_action_escape(window, cx);
        } else if action.partial_eq(&input::MoveUp) {
            self.on_action_up(window, cx);
        } else if action.partial_eq(&input::MoveDown) {
            self.on_action_down(window, cx);
        } else {
            return false;
        }

        true
    }

    fn on_action_enter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(item) = self.list.read(cx).delegate().selected_item().cloned() else {
            return;
        };
        self.select_item(&item, window, cx);
    }

    fn on_action_escape(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.hide(cx);
    }

    fn on_action_up(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.list.update(cx, |this, cx| {
            this.on_action_select_prev(&actions::SelectUp, window, cx)
        });
    }

    fn on_action_down(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.list.update(cx, |this, cx| {
            this.on_action_select_next(&actions::SelectDown, window, cx)
        });
    }

    pub(crate) fn is_open(&self) -> bool {
        self.open
    }

    /// Hide the completion menu and reset the trigger start offset.
    pub(crate) fn hide(&mut self, cx: &mut Context<Self>) {
        self.open = false;
        self.trigger_start_offset = None;
        cx.notify();
    }

    /// Sets the trigger start offset if it is not already set.
    pub(crate) fn update_query(&mut self, start_offset: usize, query: impl Into<SharedString>) {
        if self.trigger_start_offset.is_none() {
            self.trigger_start_offset = Some(start_offset);
        }
        self.query = query.into();
    }

    pub(crate) fn show(
        &mut self,
        offset: usize,
        items: impl Into<Vec<CompletionItem>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let items = items.into();
        self.offset = offset;
        self.open = true;
        self.list.update(cx, |this, cx| {
            let longest_ix = items
                .iter()
                .enumerate()
                .max_by_key(|(_, item)| {
                    item.label.len() + item.detail.as_ref().map(|d| d.len()).unwrap_or(0)
                })
                .map(|(ix, _)| ix)
                .unwrap_or(0);

            this.delegate_mut().query = self.query.clone();
            this.delegate_mut().set_items(items);
            this.set_selected_index(Some(IndexPath::new(0)), window, cx);
            this.set_item_to_measure_index(IndexPath::new(longest_ix), window, cx);
        });

        cx.notify();
    }

    fn origin(&self, cx: &App) -> Option<Point<Pixels>> {
        let editor = self.editor.read(cx);
        let Some(last_layout) = editor.last_layout.as_ref() else {
            return None;
        };
        let Some(cursor_origin) = last_layout.cursor_bounds.map(|b| b.origin) else {
            return None;
        };

        let scroll_origin = self.editor.read(cx).scroll_handle.offset();

        Some(
            scroll_origin + cursor_origin - editor.input_bounds.origin
                + Point::new(-px(4.), last_layout.line_height + px(4.)),
        )
    }
}

impl Render for CompletionMenu {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.open {
            return Empty.into_any_element();
        }

        if self.list.read(cx).delegate().items.is_empty() {
            self.open = false;
            return Empty.into_any_element();
        }

        let view = cx.entity();

        let Some(pos) = self.origin(cx) else {
            return Empty.into_any_element();
        };

        let selected_documentation = self
            .list
            .read(cx)
            .delegate()
            .selected_item()
            .and_then(|item| item.documentation.clone());

        let max_width = MAX_MENU_WIDTH.min(window.bounds().size.width - pos.x);
        let abs_pos = self.editor.read(cx).input_bounds.origin + pos;
        let vertical_layout =
            abs_pos.x + MAX_MENU_WIDTH + POPOVER_GAP + MAX_MENU_WIDTH + POPOVER_GAP
                > window.bounds().size.width;

        deferred(
            div()
                .absolute()
                .left(pos.x)
                .top(pos.y)
                .flex()
                .flex_row()
                .gap(POPOVER_GAP)
                .items_start()
                .when(vertical_layout, |this| this.flex_col())
                .child(
                    editor_popover("completion-menu", cx)
                        .max_w(max_width)
                        .min_w(px(280.))
                        .child(List::new(&self.list).max_h(MAX_MENU_HEIGHT))
                        .child(
                            h_flex()
                                .w_full()
                                .pt(px(4.))
                                .mt(px(2.))
                                .px(px(6.))
                                .pb(px(1.))
                                .border_t_1()
                                .border_color(cx.theme().border.opacity(0.65))
                                .items_center()
                                .justify_between()
                                .text_size(px(10.5))
                                .text_color(cx.theme().muted_foreground)
                                .child("↑↓ di chuyển")
                                .child("Tab / Enter chọn · Esc đóng"),
                        )
                        .child(
                            canvas(
                                move |bounds, _, cx| {
                                    if view.read(cx).bounds != bounds {
                                        view.update(cx, |r, _| r.bounds = bounds);
                                    }
                                },
                                |_, _, _, _| {},
                            )
                            .absolute()
                            .size_full(),
                        ),
                )
                .when_some(selected_documentation, |this, documentation| {
                    let mut doc = match documentation {
                        lsp_types::Documentation::String(s) => s.clone(),
                        lsp_types::Documentation::MarkupContent(mc) => mc.value.clone(),
                    };
                    if vertical_layout {
                        doc = doc.split("\n").next().unwrap_or_default().to_string();
                    }

                    this.child(
                        div().child(
                            editor_popover("completion-menu", cx)
                                .w(MAX_MENU_WIDTH)
                                .px_2()
                                .child(render_markdown("doc", doc, window, cx)),
                        ),
                    )
                })
                .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                    this.hide(cx);
                })),
        )
        .into_any_element()
    }
}
