use gles_core::theme::{GlesPalette, Rgb};
use gpui::{Hsla, Rgba, rgb};

pub fn to_rgba(c: Rgb) -> Rgba {
    rgb(c.0)
}

pub fn to_hsla(c: Rgb) -> Hsla {
    rgb(c.0).into()
}

pub fn to_hsla_alpha(c: Rgb, alpha: f32) -> Hsla {
    let mut color: Hsla = rgb(c.0).into();
    color.a = alpha;
    color
}

/// 将 GlesCode 深/浅色板同步至 `gpui-component` 全局主题，确保内置 Input / Editor / 弹窗与工作台配色完全一致。
pub fn apply_palette_to_component_theme(palette: &GlesPalette, cx: &mut gpui::App) {
    let mode = if palette.is_dark {
        gpui_component::ThemeMode::Dark
    } else {
        gpui_component::ThemeMode::Light
    };
    gpui_component::Theme::change(mode, None, cx);
    let theme = gpui_component::Theme::global_mut(cx);
    use gpui_component::highlighter::HighlightTheme;
    theme.highlight_theme = if palette.is_dark {
        HighlightTheme::default_dark()
    } else {
        HighlightTheme::default_light()
    };
    theme.colors.background = to_hsla(palette.paper);
    theme.colors.foreground = to_hsla(palette.text);
    theme.colors.muted = to_hsla(palette.rail);
    theme.colors.muted_foreground = to_hsla(palette.text_muted);
    theme.colors.border = to_hsla(palette.line);
    theme.colors.input = to_hsla(palette.line);
    theme.colors.ring = to_hsla(palette.accent);
    theme.colors.primary = to_hsla(palette.accent);
    theme.colors.primary_foreground = to_hsla(palette.accent_text);
    theme.colors.secondary = to_hsla(palette.rail);
    theme.colors.secondary_foreground = to_hsla(palette.text);
    theme.colors.accent = to_hsla(palette.selected);
    theme.colors.accent_foreground = to_hsla(palette.text);
    theme.colors.sidebar = to_hsla(palette.rail);
    theme.colors.sidebar_foreground = to_hsla(palette.text);
    theme.colors.sidebar_border = to_hsla(palette.line);
    theme.colors.tab_bar = to_hsla(palette.rail);
    theme.colors.tab_active = to_hsla(palette.paper);
    theme.colors.tab_active_foreground = to_hsla(palette.text);
    theme.colors.tab_foreground = to_hsla(palette.text_muted);
    theme.colors.title_bar = to_hsla(palette.rail);
    theme.colors.title_bar_border = to_hsla(palette.line);
    theme.colors.danger = to_hsla(palette.danger);
    theme.colors.selection =
        to_hsla_alpha(palette.accent, if palette.is_dark { 0.25 } else { 0.18 });
}
