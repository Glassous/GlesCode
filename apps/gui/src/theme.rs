use std::sync::Arc;

use gles_core::theme::{GlesPalette, Rgb};
use gpui::{Hsla, Rgba, rgb};
use gpui_component::highlighter::HighlightTheme;
use serde_json::json;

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

/// 根据 `GlesPalette` 构建 `gpui-component` Tree-sitter 高亮与编辑器状态配色主题。
/// 在「墨灰雾蓝」深色主题中严格使用 `#121419` 背景、`#E2E7F0` 正文、`#1C2535` 当前行、
/// `#929EB2` 行号与注释、`#C7ABFF` 关键字与 `#A7CCF4` 类型。
pub fn build_highlight_theme(palette: &GlesPalette) -> Arc<HighlightTheme> {
    let appearance = if palette.is_dark { "dark" } else { "light" };
    let invisible = if palette.is_dark {
        "#929EB24D"
    } else {
        "#6470804D"
    };

    let color_obj = |c: Rgb| json!({ "color": c.to_hex_string() });
    let mut syntax = serde_json::Map::new();
    for (k, c) in [
        ("attribute", palette.syntax_type),
        ("boolean", palette.syntax_keyword),
        ("comment", palette.syntax_comment),
        ("comment.doc", palette.syntax_comment),
        ("constant", palette.syntax_number),
        ("constructor", palette.syntax_type),
        ("embedded", palette.text),
        ("enum", palette.syntax_type),
        ("function", palette.syntax_function),
        ("hint", palette.text_muted),
        ("keyword", palette.syntax_keyword),
        ("label", palette.syntax_keyword),
        ("link_text", palette.accent),
        ("number", palette.syntax_number),
        ("operator", palette.syntax_punctuation),
        ("predictive", palette.text_muted),
        ("preproc", palette.syntax_keyword),
        ("primary", palette.text),
        ("property", palette.text),
        ("punctuation", palette.syntax_punctuation),
        ("punctuation.bracket", palette.syntax_punctuation),
        ("punctuation.delimiter", palette.syntax_punctuation),
        ("punctuation.list_marker", palette.accent),
        ("punctuation.special", palette.syntax_keyword),
        ("string", palette.syntax_string),
        ("string.escape", palette.syntax_number),
        ("string.regex", palette.syntax_number),
        ("string.special", palette.syntax_string),
        ("string.special.symbol", palette.syntax_number),
        ("tag", palette.syntax_keyword),
        ("tag.doctype", palette.text_muted),
        ("text.code.span", palette.syntax_type),
        ("text.literal", palette.syntax_string),
        ("type", palette.syntax_type),
        ("variable", palette.text),
        ("variable.special", palette.syntax_keyword),
        ("variant", palette.syntax_type),
    ] {
        syntax.insert(k.to_string(), color_obj(c));
    }
    syntax.insert("emphasis".into(), json!({ "font_style": "italic" }));
    syntax.insert("emphasis.strong".into(), json!({ "font_weight": 700 }));
    syntax.insert(
        "link_uri".into(),
        json!({ "color": palette.syntax_type.to_hex_string(), "font_style": "italic" }),
    );
    syntax.insert(
        "title".into(),
        json!({ "color": palette.accent.to_hex_string(), "font_weight": 700 }),
    );

    let mut style = serde_json::Map::new();
    for (k, v) in [
        ("editor.background", palette.paper.to_hex_string()),
        ("editor.foreground", palette.text.to_hex_string()),
        ("editor.active_line.background", palette.active_line.to_hex_string()),
        ("editor.line_number", palette.text_muted.to_hex_string()),
        ("editor.active_line_number", palette.text.to_hex_string()),
        ("editor.invisible", invisible.to_string()),
        ("editor.gutter.background", palette.paper.to_hex_string()),
        ("error", palette.deleted.to_hex_string()),
        ("warning", palette.warning.to_hex_string()),
        ("info", palette.accent.to_hex_string()),
        ("success", palette.added.to_hex_string()),
        ("hint", palette.syntax_type.to_hex_string()),
        ("created", palette.added.to_hex_string()),
        ("modified", palette.modified.to_hex_string()),
        ("deleted", palette.deleted.to_hex_string()),
    ] {
        style.insert(k.to_string(), serde_json::Value::String(v));
    }
    style.insert("syntax".into(), serde_json::Value::Object(syntax));

    let doc = json!({
        "name": palette.name,
        "appearance": appearance,
        "style": style,
    });
    serde_json::from_value::<HighlightTheme>(doc)
        .map(Arc::new)
        .unwrap_or_else(|_| {
            if palette.is_dark {
                HighlightTheme::default_dark()
            } else {
                HighlightTheme::default_light()
            }
        })
}

/// 将 GlesCode 深/浅/外部色板通过 `Theme::update` 完整同步至 `gpui-component` 全局主题及 Base 投影层，
/// 确保编辑器选区、当前行、弹窗、补全菜单、滚动条与工作台视觉严格一致。
pub fn apply_palette_to_component_theme(palette: &GlesPalette, cx: &mut gpui::App) {
    let mode = if palette.is_dark {
        gpui_component::ThemeMode::Dark
    } else {
        gpui_component::ThemeMode::Light
    };
    gpui_component::Theme::change(mode, None, cx);
    let highlight = build_highlight_theme(palette);

    gpui_component::Theme::update(cx, |theme| {
        theme.highlight_theme = highlight;
        theme.colors.background = to_hsla(palette.paper);
        theme.colors.foreground = to_hsla(palette.text);
        theme.colors.caret = to_hsla(palette.accent);
        theme.colors.muted = to_hsla(palette.rail);
        theme.colors.muted_foreground = to_hsla(palette.text_muted);
        theme.colors.border = to_hsla(palette.line);
        theme.colors.input = to_hsla(palette.line);
        theme.colors.ring = to_hsla(palette.accent);
        theme.colors.primary = to_hsla(palette.accent);
        theme.colors.primary_foreground = to_hsla(palette.accent_text);
        theme.colors.primary_hover = to_hsla_alpha(palette.accent, 0.9);
        theme.colors.secondary = to_hsla(palette.rail);
        theme.colors.secondary_foreground = to_hsla(palette.text);
        theme.colors.secondary_hover = to_hsla(palette.surface_hover);
        theme.colors.accent = to_hsla(palette.selected);
        theme.colors.accent_foreground = to_hsla(palette.text);
        theme.colors.popover = to_hsla(palette.rail);
        theme.colors.popover_foreground = to_hsla(palette.text);
        theme.colors.list = to_hsla(palette.rail);
        theme.colors.list_hover = to_hsla(palette.surface_hover);
        theme.colors.list_active = to_hsla(palette.selected);
        theme.colors.list_active_border = to_hsla(palette.accent);
        theme.colors.list_highlight_foreground = to_hsla(palette.accent);
        theme.colors.sidebar = to_hsla(palette.rail);
        theme.colors.sidebar_foreground = to_hsla(palette.text);
        theme.colors.sidebar_border = to_hsla(palette.line);
        theme.colors.tab_bar = to_hsla(palette.rail);
        theme.colors.tab_active = to_hsla(palette.paper);
        theme.colors.tab_active_foreground = to_hsla(palette.text);
        theme.colors.tab_foreground = to_hsla(palette.text_muted);
        theme.colors.title_bar = to_hsla(palette.rail);
        theme.colors.title_bar_border = to_hsla(palette.line);
        theme.colors.status_bar = to_hsla(palette.rail);
        theme.colors.status_bar_border = to_hsla(palette.line);
        theme.colors.danger = to_hsla(palette.deleted);
        theme.colors.warning = to_hsla(palette.warning);
        theme.colors.info = to_hsla(palette.accent);
        theme.colors.success = to_hsla(palette.added);
        theme.colors.red = to_hsla(palette.deleted);
        theme.colors.blue = to_hsla(palette.added);
        theme.colors.yellow = to_hsla(palette.warning);
        theme.colors.magenta = to_hsla(palette.modified);
        theme.colors.cyan = to_hsla(palette.syntax_type);
        // 选区精准使用色板中的选中底色（墨灰雾蓝 `#273650`）
        theme.colors.selection = to_hsla(palette.selected);
        theme.colors.scrollbar = gpui::transparent_black();
        theme.colors.scrollbar_thumb = to_hsla_alpha(palette.text_muted, 0.32);
        theme.colors.scrollbar_thumb_hover = to_hsla_alpha(palette.accent, 0.58);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_ink_mist_highlight_theme_with_exact_tokens() {
        let pal = GlesPalette::ink_mist_dark();
        let hl = build_highlight_theme(&pal);
        assert_eq!(hl.name, "墨灰雾蓝");
        assert_eq!(hl.style.editor_background, Some(to_hsla(pal.paper)));
        assert_eq!(hl.style.editor_foreground, Some(to_hsla(pal.text)));
        assert_eq!(hl.style.editor_active_line, Some(to_hsla(pal.active_line)));
        assert_eq!(hl.style.editor_line_number, Some(to_hsla(pal.text_muted)));
        assert_eq!(
            hl.style.syntax.style("keyword").and_then(|s| s.color),
            Some(to_hsla(pal.syntax_keyword))
        );
        assert_eq!(
            hl.style.syntax.style("type").and_then(|s| s.color),
            Some(to_hsla(pal.syntax_type))
        );
        assert_eq!(
            hl.style.syntax.style("comment").and_then(|s| s.color),
            Some(to_hsla(pal.syntax_comment))
        );
    }
}
