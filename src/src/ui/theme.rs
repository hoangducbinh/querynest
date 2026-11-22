use gpui::{App, Div, Hsla, Pixels, Rgba, Styled, div, px, rgb};
use gpui_component::{Theme, ThemeMode};

pub(super) const CONTROL_RADIUS: Pixels = px(5.0);
pub(super) const MODAL_RADIUS: Pixels = px(12.0);
pub(super) const MODAL_SCRIM: u32 = 0x0f172a5c;

pub(super) fn modal_surface(palette: WorkspacePalette) -> Div {
    div()
        .bg(palette.surface)
        .border_1()
        .border_color(palette.line)
        .rounded(MODAL_RADIUS)
        .shadow_xl()
}

#[derive(Clone, Copy, Debug)]
pub struct WorkspacePalette {
    pub is_dark: bool,
    pub bg: Rgba,
    pub surface: Rgba,
    pub sidebar: Rgba,
    pub header: Rgba,
    pub text: Rgba,
    pub muted: Rgba,
    pub secondary: Rgba,
    pub line: Rgba,
    pub subtle_line: Rgba,
    pub input_border: Rgba,
    pub input_focus: Rgba,
    pub accent: Rgba,
    pub accent_soft: Rgba,
    pub hover: Rgba,
    pub green: Rgba,
    pub danger: Rgba,
    pub amber: Rgba,
    pub error_bg: Rgba,
    pub error_line: Rgba,
    pub added_bg: Rgba,
}

impl WorkspacePalette {
    pub fn light() -> Self {
        Self {
            is_dark: false,
            bg: rgb(0xd9dfe8),
            surface: rgb(0xe9edf3),
            sidebar: rgb(0xe1e6ee),
            header: rgb(0xe0e5ed),
            text: rgb(0x252d39),
            muted: rgb(0x626d7e),
            secondary: rgb(0x4f5a6b),
            line: rgb(0xc6cfdb),
            subtle_line: rgb(0xd7dee8),
            input_border: rgb(0xbac5d3),
            input_focus: rgb(0x2563eb),
            accent: rgb(0x2563eb),
            accent_soft: rgb(0xdbeafe),
            hover: rgb(0xd5deeb),
            green: rgb(0x34a774),
            danger: rgb(0xce3c47),
            amber: rgb(0xd97706),
            error_bg: rgb(0xfff7f7),
            error_line: rgb(0xf4e1e3),
            added_bg: rgb(0xeaf8ef),
        }
    }

    pub fn dark() -> Self {
        Self {
            is_dark: true,
            bg: rgb(0x1b1b1d),
            surface: rgb(0x202023),
            sidebar: rgb(0x1b1b1d),
            header: rgb(0x202023),
            text: rgb(0xececef),
            muted: rgb(0x85858c),
            secondary: rgb(0xababB2),
            line: rgb(0x343438),
            subtle_line: rgb(0x2c2c30),
            input_border: rgb(0x515156),
            input_focus: rgb(0x3b82f6),
            accent: rgb(0x2563eb),
            accent_soft: rgb(0x1e3a8a),
            hover: rgb(0x2c2c30),
            green: rgb(0x65c799),
            danger: rgb(0xf17e87),
            amber: rgb(0xf59e0b),
            error_bg: rgb(0x38262b),
            error_line: rgb(0x624049),
            added_bg: rgb(0x1f362c),
        }
    }

    pub fn from_dark(dark: bool) -> Self {
        if dark { Self::dark() } else { Self::light() }
    }
}

pub fn parse_hex_color(hex: Option<&str>) -> Rgba {
    match hex {
        Some("#ef4444") => rgb(0xef4444),
        Some("#f97316") => rgb(0xf97316),
        Some("#f59e0b") => rgb(0xf59e0b),
        Some("#10b981") => rgb(0x10b981),
        Some("#14b8a6") => rgb(0x14b8a6),
        Some("#3b82f6") => rgb(0x3b82f6),
        Some("#8b5cf6") => rgb(0x8b5cf6),
        Some("#ec4899") => rgb(0xec4899),
        _ => rgb(0x3b82f6),
    }
}

pub fn sync_gpui_theme(dark: bool, cx: &mut App) {
    let mode = if dark {
        ThemeMode::Dark
    } else {
        ThemeMode::Light
    };
    Theme::change(mode, None, cx);
    let palette = WorkspacePalette::from_dark(dark);
    let theme = Theme::global_mut(cx);
    theme.background = Hsla::from(palette.surface);
    theme.foreground = Hsla::from(palette.text);
    theme.muted = Hsla::from(palette.hover);
    theme.muted_foreground = Hsla::from(palette.muted);
    theme.border = Hsla::from(palette.line);
    theme.input = Hsla::from(palette.input_border);
    theme.ring = Hsla::from(palette.input_focus);
    theme.primary = Hsla::from(palette.accent);
    theme.primary_foreground = Hsla::from(rgb(0xffffff));
    theme.primary_hover = Hsla::from(rgb(if dark { 0x3b82f6 } else { 0x1d4ed8 }));
    theme.primary_active = Hsla::from(rgb(if dark { 0x1d4ed8 } else { 0x1e40af }));
    theme.secondary = Hsla::from(palette.surface);
    theme.secondary_hover = Hsla::from(palette.header);
    theme.secondary_active = Hsla::from(palette.hover);
    theme.secondary_foreground = Hsla::from(palette.text);
    theme.accent = Hsla::from(palette.accent_soft);
    theme.accent_foreground = Hsla::from(palette.text);
    theme.list_active = Hsla::from(palette.accent).opacity(if dark { 0.24 } else { 0.14 });
    theme.list_active_border = Hsla::from(palette.input_focus);
    theme.list_hover = Hsla::from(palette.hover);
    theme.sidebar = Hsla::from(palette.sidebar);
    theme.sidebar_border = Hsla::from(palette.line);
    theme.sidebar_foreground = Hsla::from(palette.text);
    theme.popover = Hsla::from(palette.surface);
    theme.popover_foreground = Hsla::from(palette.text);
    theme.tab_bar = Hsla::from(palette.header);
    theme.tab_active = Hsla::from(palette.surface);
    theme.tab_active_foreground = Hsla::from(palette.text);
    theme.tab_foreground = Hsla::from(palette.muted);
    theme.table = Hsla::from(palette.surface);
    theme.table_head = Hsla::from(palette.header);
    theme.table_even = Hsla::from(palette.surface);
    theme.table_head_foreground = Hsla::from(palette.secondary);
    theme.table_row_border = Hsla::from(palette.subtle_line);
    theme.table_hover = Hsla::from(palette.hover);
    theme.scrollbar = Hsla::from(gpui::transparent_black());
    theme.scrollbar_thumb = Hsla::from(palette.text).opacity(0.18);
    theme.scrollbar_thumb_hover = Hsla::from(palette.text).opacity(0.32);
    theme.mono_font_family = "Menlo".into();
    theme.radius = CONTROL_RADIUS;
    let syntax = std::sync::Arc::make_mut(&mut theme.highlight_theme);
    syntax.style.editor_background = Some(Hsla::from(palette.surface));
    syntax.style.editor_foreground = Some(Hsla::from(palette.text));
    syntax.style.editor_active_line = Some(Hsla::from(palette.header));
    syntax.style.editor_line_number = Some(Hsla::from(palette.muted));
    syntax.style.editor_active_line_number = Some(Hsla::from(palette.secondary));
    let color = |light: &str, dark: &str| {
        serde_json::from_value(serde_json::json!({ "color": if palette.is_dark { dark } else { light } })).ok()
    };
    syntax.style.syntax.keyword = color("#3559a3", "#8eacfa");
    syntax.style.syntax.string = color("#9a4840", "#ecaa93");
    syntax.style.syntax.number = color("#75601e", "#e0c37f");
    syntax.style.syntax.comment = color("#576f61", "#9abbab");
    syntax.style.syntax.function = color("#695195", "#c5aaf0");
}

pub(super) fn sql_server_highlight_theme(dark: bool) -> std::sync::Arc<gpui_component::highlighter::HighlightTheme> {
    use gpui_component::highlighter::HighlightTheme;
    use std::sync::{Arc, OnceLock};

    static CLASSIC: OnceLock<Arc<HighlightTheme>> = OnceLock::new();
    if dark {
        return HighlightTheme::default_dark();
    }
    CLASSIC.get_or_init(|| {
        let mut classic = HighlightTheme::default_light();
        let theme = Arc::make_mut(&mut classic);
        theme.style.editor_foreground = Some(rgb(0x000000).into());
        theme.style.editor_line_number = Some(rgb(0x008080).into());
        theme.style.editor_active_line_number = theme.style.editor_line_number;
        let color = |hex: &str| {
            serde_json::from_value(serde_json::json!({ "color": hex })).ok()
        };
        theme.style.syntax = Default::default();
        let syntax = &mut theme.style.syntax;
        syntax.keyword = color("#0000FF");
        syntax.boolean = syntax.keyword;
        syntax.conditional = syntax.keyword;
        syntax.type_builtin = syntax.keyword;
        syntax.string = color("#FF0000");
        syntax.comment = color("#008000");
        syntax.function_builtin = color("#FF00FF");
        syntax.system_namespace = color("#008000");
        syntax.operator = color("#404040");
        syntax.number = color("#000000");
        classic
    }).clone()
}
