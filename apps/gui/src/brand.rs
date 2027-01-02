use gles_core::theme::GlesPalette;
use gpui::prelude::*;
use gpui::{IntoElement, div, px, svg};

use crate::theme::{to_hsla, to_hsla_alpha};

/// 渲染 GlesCode 统一的六角内折短横 `G` 矢量标志（直接复用 `assets/logo.svg`）。
pub fn gles_brand_glyph(size: f32, color: gpui::Hsla) -> impl IntoElement {
    svg()
        .path("logo.svg")
        .size(px(size))
        .flex_shrink_0()
        .text_color(color)
}

/// 渲染带深墨底板与雾蓝描边的品牌徽标容器，在标题栏、欢迎页、安装向导与卸载向导保持一致轮廓。
pub fn gles_brand_badge(box_size: f32, palette: &GlesPalette) -> impl IntoElement {
    let radius = (box_size * 0.24).clamp(4.0, 11.0);
    let glyph_size = (box_size * 0.74).max(12.0);
    let tile_bg = if palette.is_dark {
        to_hsla(palette.paper)
    } else {
        to_hsla_alpha(palette.accent, 0.12)
    };
    let tile_border = to_hsla_alpha(palette.accent, if palette.is_dark { 0.42 } else { 0.35 });
    div()
        .w(px(box_size))
        .h(px(box_size))
        .rounded(px(radius))
        .bg(tile_bg)
        .border_1()
        .border_color(tile_border)
        .flex()
        .items_center()
        .justify_center()
        .flex_shrink_0()
        .child(gles_brand_glyph(glyph_size, to_hsla(palette.accent)))
}
