use gpui::{App, Div, Hsla, Pixels, Rgba, Styled, div, px, rgb};
use gpui_component::{Theme, ThemeMode};

pub(crate) fn register_fonts(cx: &mut App) {
    // SF Mono is installed on macOS but its private family is not always enumerated.
    #[cfg(target_os = "macos")]
    if let Ok(bytes) = std::fs::read("/System/Library/Fonts/SFNSMono.ttf")
        && let Err(error) = cx
            .text_system()
            .add_fonts(vec![std::borrow::Cow::Owned(bytes)])
    {
        eprintln!("Could not load the system monospace font: {error}");
    }
    #[cfg(not(target_os = "macos"))]
    let _ = cx;
}

pub(super) const PANEL_HEADER_HEIGHT: f32 = 34.0;

pub(super) fn panel_header(palette: WorkspacePalette) -> Div {
    div()
        .h(px(PANEL_HEADER_HEIGHT))
        .flex_shrink_0()
        .px(px(10.0))
        .bg(palette.header)
        .border_b_1()
        .border_color(palette.line)
        .flex()
        .items_center()
        .gap(px(7.0))
        .text_size(px(12.0))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(palette.text)
}

pub(super) const CONTROL_RADIUS: Pixels = px(7.0);
pub(super) const MODAL_RADIUS: Pixels = px(12.0);
pub(super) const MODAL_SCRIM: u32 = 0x0f172a5c;

pub(super) fn text_field(
    state: &gpui::Entity<gpui_component::input::InputState>,
) -> gpui_component::input::Input {
    use gpui_component::Sizable;
    gpui_component::input::Input::new(state)
        .small()
        .h(px(32.0))
        .min_w_0()
        .max_w(px(460.0))
        .px(px(10.0))
        .py_0()
        .rounded(CONTROL_RADIUS)
        .shadow_none()
}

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
    pub fn from_appearance(appearance: &crate::appearance::Appearance) -> Self {
        use crate::appearance::{mix, parse_color};
        let bg = parse_color(&appearance.background).unwrap_or(0x1b1d21);
        let surface = parse_color(&appearance.surface).unwrap_or(0x23262c);
        let text = parse_color(&appearance.text).unwrap_or(0xdce1e9);
        let accent = parse_color(&appearance.accent).unwrap_or(0x809bc4);
        let light = crate::appearance::contrast(surface, 0)
            > crate::appearance::contrast(surface, 0xffffff);
        let (green, danger, amber) = if light {
            (0x216638, 0xa82935, 0x815700)
        } else {
            (0x8ab69c, 0xe59a9f, 0xc8ad7b)
        };
        Self {
            bg: rgb(bg),
            surface: rgb(surface),
            sidebar: rgb(bg),
            header: rgb(mix(bg, surface, 0.65)),
            text: rgb(text),
            muted: rgb(mix(text, surface, if light { 0.2 } else { 0.38 })),
            secondary: rgb(mix(text, surface, 0.18)),
            line: rgb(mix(surface, text, 0.18)),
            subtle_line: rgb(mix(surface, text, 0.09)),
            input_border: rgb(mix(surface, text, 0.3)),
            input_focus: rgb(accent),
            accent: rgb(accent),
            accent_soft: rgb(mix(surface, accent, 0.18)),
            hover: rgb(mix(surface, text, 0.07)),
            green: rgb(green),
            danger: rgb(danger),
            amber: rgb(amber),
            error_bg: rgb(mix(surface, 0xa04450, 0.18)),
            error_line: rgb(mix(surface, 0xe59a9f, 0.3)),
            added_bg: rgb(mix(surface, 0x8ab69c, 0.12)),
        }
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

pub fn sync_gpui_theme(preferences: &crate::storage::AppPreferences, cx: &mut App) {
    use crate::appearance::{contrast, mix, parse_color};
    let light = preferences.theme.is_light();
    Theme::change(
        if light {
            ThemeMode::Light
        } else {
            ThemeMode::Dark
        },
        None,
        cx,
    );
    let appearance = &preferences.appearance;
    let palette = WorkspacePalette::from_appearance(appearance);
    let surface = parse_color(&appearance.surface).unwrap_or(0x23262c);
    let accent = parse_color(&appearance.accent).unwrap_or(0x809bc4);
    let text = parse_color(&appearance.text).unwrap_or(0xdce1e9);
    let theme = Theme::global_mut(cx);
    theme.background = palette.surface.into();
    theme.foreground = palette.text.into();
    theme.muted = palette.hover.into();
    theme.muted_foreground = palette.muted.into();
    theme.border = palette.line.into();
    theme.input = palette.input_border.into();
    theme.ring = palette.input_focus.into();
    theme.primary = palette.accent.into();
    theme.primary_foreground = rgb(if contrast(accent, 0xffffff) > contrast(accent, 0x141820) {
        0xffffff
    } else {
        0x141820
    })
    .into();
    theme.primary_hover = rgb(mix(accent, text, 0.12)).into();
    theme.primary_active = rgb(mix(accent, surface, 0.15)).into();
    theme.secondary = palette.surface.into();
    theme.secondary_hover = palette.header.into();
    theme.secondary_active = palette.hover.into();
    theme.secondary_foreground = palette.text.into();
    theme.accent = palette.accent_soft.into();
    theme.accent_foreground = palette.text.into();
    theme.list_active = palette.accent_soft.into();
    theme.list_active_border = palette.input_focus.into();
    theme.list_hover = palette.hover.into();
    theme.sidebar = palette.sidebar.into();
    theme.sidebar_border = palette.line.into();
    theme.sidebar_foreground = palette.text.into();
    theme.popover = palette.surface.into();
    theme.popover_foreground = palette.text.into();
    theme.selection = rgb(mix(surface, accent, 0.34)).into();
    theme.caret = palette.text.into();
    theme.link = palette.accent.into();
    theme.link_hover = rgb(mix(accent, text, 0.15)).into();
    theme.link_active = rgb(mix(accent, text, 0.3)).into();
    theme.danger = palette.danger.into();
    theme.danger_hover = palette.danger.into();
    theme.danger_active = palette.danger.into();
    theme.danger_foreground = rgb(if light { 0xffffff } else { 0x181b20 }).into();
    theme.success = palette.green.into();
    theme.success_hover = palette.green.into();
    theme.success_foreground = rgb(if light { 0xffffff } else { 0x181b20 }).into();
    theme.tab_bar = palette.header.into();
    theme.tab_active = palette.surface.into();
    theme.tab_active_foreground = palette.text.into();
    theme.tab_foreground = palette.muted.into();
    theme.table = palette.surface.into();
    theme.table_head = palette.header.into();
    theme.table_even = palette.surface.into();
    theme.table_head_foreground = palette.secondary.into();
    theme.table_row_border = palette.subtle_line.into();
    theme.table_hover = palette.hover.into();
    theme.scrollbar = gpui::transparent_black();
    theme.scrollbar_thumb = Hsla::from(palette.text).opacity(0.2);
    theme.scrollbar_thumb_hover = Hsla::from(palette.text).opacity(0.35);
    theme.font_family = appearance.ui_font.clone().into();
    theme.font_size = px(13.0);
    theme.mono_font_family = appearance.code_font.clone().into();
    theme.radius = CONTROL_RADIUS;
    theme.highlight_theme = appearance_highlight_theme(preferences.theme);
}

pub(super) fn appearance_highlight_theme(
    choice: crate::appearance::ThemeChoice,
) -> std::sync::Arc<gpui_component::highlighter::HighlightTheme> {
    use crate::appearance::{contrast, mix, parse_color};
    use crate::appearance::ThemeChoice::*;
    use gpui_component::highlighter::HighlightTheme;
    let appearance = &choice.appearance();
    let code_appearance = if choice == CementGray {
        &DarkPlus.appearance()
    } else {
        appearance
    };
    let mut theme = if choice.is_light() {
        HighlightTheme::default_light()
    } else {
        HighlightTheme::default_dark()
    };
    let style = &mut std::sync::Arc::make_mut(&mut theme).style;
    let palette = WorkspacePalette::from_appearance(appearance);
    let background = parse_color(&code_appearance.surface).unwrap_or(0x23262c);
    let foreground = parse_color(&code_appearance.text).unwrap_or(0xdce1e9);
    style.editor_background = Some(palette.surface.into());
    style.editor_active_line = Some(palette.hover.into());
    style.editor_foreground = Some(rgb(foreground).into());
    style.editor_line_number = Some(palette.muted.into());
    style.editor_active_line_number = Some(palette.secondary.into());
    let color = |base| {
        let mut readable = base;
        for step in 0..=10 {
            readable = mix(base, foreground, step as f32 / 10.0);
            if contrast(readable, background) >= 4.5 {
                break;
            }
        }
        serde_json::from_value(serde_json::json!({ "color": format!("#{readable:06X}") })).ok()
    };
    style.syntax = Default::default();
    let syntax = &mut style.syntax;
    let [keyword, string, function] = match choice {
        Dracula => [0xff79c6, 0xf1fa8c, 0x50fa7b],
        Monokai => [0xf92672, 0xe6db74, 0xa6e22e],
        LightPlus => [0x0000ff, 0xa31515, 0x795e26],
        GithubLight => [0xcf222e, 0x0a3069, 0x8250df],
        SolarizedLight => [0x596900, 0x14756e, 0x176b94],
        DarkPlus | CementGray => [0x569cd6, 0xce9178, 0xdcdcaa],
    };
    syntax.keyword = color(keyword);
    syntax.boolean = syntax.keyword;
    syntax.conditional = syntax.keyword;
    syntax.type_builtin = syntax.keyword;
    syntax.string = color(string);
    syntax.comment = color(0x74a065);
    syntax.function = color(function);
    syntax.function_builtin = syntax.function;
    syntax.system_namespace = color(0x4ec9b0);
    syntax.operator = color(0xd4d4d4);
    syntax.number = color(0xb5cea8);
    theme
}
