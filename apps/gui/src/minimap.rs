use std::collections::HashMap;

use gles_core::theme::GlesPalette;
use gles_git::LineChangeKind;
use gpui::prelude::*;
use gpui::{
    Bounds, Context, Entity, Hsla, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    Pixels, Window, canvas, div, fill, point, px, size,
};
use gpui_component::input::{EditorState, RopeExt as _};

use crate::theme::{to_hsla, to_hsla_alpha};

pub const MINIMAP_WIDTH: f32 = 88.0;
const MAX_SAMPLED_ROWS: usize = 6000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SampleTone {
    Normal,
    Comment,
    Keyword,
    StringLit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MinimapLineSample {
    pub buffer_line: usize,
    pub indent: u8,
    pub len: u8,
    pub tone: SampleTone,
}

#[derive(Debug, Clone, Default)]
pub struct MinimapCache {
    pub doc_version: u64,
    pub display_map_version: usize,
    pub display_row_count: usize,
    pub step: usize,
    pub samples: Vec<MinimapLineSample>,
}

impl MinimapCache {
    pub fn ensure_updated(&mut self, doc_version: u64, state: &EditorState) {
        let map = state.display_map();
        let dm_ver = map.version();
        let total_rows = map.display_row_count().max(1);
        if self.doc_version == doc_version
            && self.display_map_version == dm_ver
            && self.display_row_count == total_rows
            && !self.samples.is_empty()
        {
            return;
        }
        self.doc_version = doc_version;
        self.display_map_version = dm_ver;
        self.display_row_count = total_rows;
        self.step = (total_rows / MAX_SAMPLED_ROWS).max(1);
        self.samples.clear();
        self.samples.reserve((total_rows / self.step).min(MAX_SAMPLED_ROWS) + 1);

        let rope = state.text();
        let line_count = rope.lines_len();
        let mut row = 0usize;
        while row < total_rows {
            let buf_line = map.display_row_to_buffer_line(row);
            let sample = if buf_line < line_count {
                sample_line_text(&rope.slice_line(buf_line).to_string(), buf_line)
            } else {
                MinimapLineSample {
                    buffer_line: buf_line,
                    indent: 0,
                    len: 0,
                    tone: SampleTone::Normal,
                }
            };
            self.samples.push(sample);
            row += self.step;
        }
    }
}

fn sample_line_text(line: &str, buffer_line: usize) -> MinimapLineSample {
    let mut indent = 0usize;
    let mut first_non_ws = None;
    for (idx, ch) in line.char_indices() {
        match ch {
            ' ' => indent += 1,
            '\t' => indent += 4,
            '\r' | '\n' => {}
            _ => {
                first_non_ws = Some(idx);
                break;
            }
        }
    }
    let Some(start) = first_non_ws else {
        return MinimapLineSample {
            buffer_line,
            indent: 0,
            len: 0,
            tone: SampleTone::Normal,
        };
    };
    let trimmed = line[start..].trim_end_matches(['\r', '\n', ' ', '\t']);
    let len = trimmed.chars().count().min(120) as u8;
    let tone = if trimmed.starts_with("//")
        || trimmed.starts_with('#')
        || trimmed.starts_with("/*")
        || trimmed.starts_with("--")
        || trimmed.starts_with('*')
    {
        SampleTone::Comment
    } else if trimmed.starts_with('"') || trimmed.starts_with('\'') || trimmed.starts_with('`') {
        SampleTone::StringLit
    } else if starts_with_keyword(trimmed) {
        SampleTone::Keyword
    } else {
        SampleTone::Normal
    };
    MinimapLineSample {
        buffer_line,
        indent: indent.min(48) as u8,
        len,
        tone,
    }
}

fn starts_with_keyword(s: &str) -> bool {
    let first_word = s
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
        .next()
        .unwrap_or("");
    matches!(
        first_word,
        "pub"
            | "fn"
            | "struct"
            | "enum"
            | "impl"
            | "trait"
            | "mod"
            | "use"
            | "let"
            | "const"
            | "async"
            | "def"
            | "class"
            | "import"
            | "from"
            | "return"
            | "function"
            | "export"
            | "interface"
            | "type"
            | "if"
            | "for"
            | "while"
            | "match"
            | "namespace"
            | "template"
            | "void"
            | "int"
    )
}

/// 纯函数：计算小地图视口滑块几何与点击 Y 到编辑器 `scroll_y` 的精确映射，
/// 正确处理超长文件（首尾均可精确定位）、折叠行与自动换行。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MinimapLayout {
    pub row_pitch: f32,
    pub total_content_h: f32,
    pub minimap_scroll_y: f32,
    pub slider_top: f32,
    pub slider_height: f32,
    pub max_editor_scroll: f32,
}

pub fn compute_minimap_layout(
    total_display_rows: usize,
    editor_line_height: f32,
    viewport_height: f32,
    current_scroll_y: f32,
    minimap_height: f32,
) -> MinimapLayout {
    let rows = total_display_rows.max(1) as f32;
    let line_h = editor_line_height.max(12.0);
    let vp_h = viewport_height.max(line_h);
    let mm_h = minimap_height.max(40.0);
    let total_editor_h = (rows * line_h).max(vp_h);
    let max_editor_scroll = (total_editor_h - vp_h).max(0.0);
    // 每显示行在小地图中占 2.5px；超大文件由小地图自身按比例滚窗
    let row_pitch = 2.5_f32;
    let total_content_h = rows * row_pitch;
    let scroll_pos = (-current_scroll_y).clamp(0.0, max_editor_scroll);
    let scroll_ratio = if max_editor_scroll > 0.5 {
        scroll_pos / max_editor_scroll
    } else {
        0.0
    };
    let slider_height = ((vp_h / total_editor_h) * total_content_h.min(mm_h)).clamp(18.0, mm_h);
    let max_mm_scroll = (total_content_h - mm_h).max(0.0);
    let minimap_scroll_y = scroll_ratio * max_mm_scroll;

    let slider_top = if total_content_h <= mm_h {
        let visible_track = (total_content_h - slider_height).max(0.0);
        scroll_ratio * visible_track
    } else {
        scroll_ratio * (mm_h - slider_height).max(0.0)
    };

    MinimapLayout {
        row_pitch,
        total_content_h,
        minimap_scroll_y,
        slider_top,
        slider_height,
        max_editor_scroll,
    }
}

/// 将小地图上的鼠标 Y 坐标转换为编辑器目标 `scroll_offset.y`（<= 0.0）。
/// 拖动和点击小地图仅移动视口，不修改光标或选区。
pub fn pointer_y_to_editor_scroll_y(local_y: f32, layout: &MinimapLayout, minimap_height: f32) -> f32 {
    if layout.max_editor_scroll <= 0.5 {
        return 0.0;
    }
    let mm_h = minimap_height.max(40.0);
    let track = if layout.total_content_h <= mm_h {
        (layout.total_content_h - layout.slider_height).max(1.0)
    } else {
        (mm_h - layout.slider_height).max(1.0)
    };
    let centered = (local_y - layout.slider_height * 0.5).clamp(0.0, track);
    let ratio = (centered / track).clamp(0.0, 1.0);
    -(ratio * layout.max_editor_scroll)
}

#[derive(Default)]
pub struct MinimapInteraction {
    pub dragging: bool,
    pub last_bounds: Option<Bounds<Pixels>>,
}

#[allow(clippy::too_many_arguments)]
pub fn render_minimap<V: 'static>(
    editor: Entity<EditorState>,
    cache: MinimapCache,
    git_markers: HashMap<usize, LineChangeKind>,
    search_rows: Vec<usize>,
    palette: &GlesPalette,
    cx: &mut Context<V>,
    on_drag_start: impl Fn(&mut V, f32, &mut Window, &mut Context<V>) + 'static,
    on_drag_move: impl Fn(&mut V, f32, &mut Window, &mut Context<V>) + 'static,
    on_drag_end: impl Fn(&mut V, &mut Window, &mut Context<V>) + 'static,
) -> impl IntoElement {
    let bg = to_hsla(palette.paper);
    let border = to_hsla(palette.line);
    let text_col = to_hsla_alpha(palette.text, 0.34);
    let comment_col = to_hsla_alpha(palette.syntax_comment, 0.32);
    let kw_col = to_hsla_alpha(palette.syntax_keyword, 0.45);
    let str_col = to_hsla_alpha(palette.syntax_string, 0.42);
    let accent = to_hsla(palette.accent);
    let slider_bg = to_hsla_alpha(palette.accent, if palette.is_dark { 0.16 } else { 0.14 });
    let slider_border = to_hsla_alpha(palette.accent, if palette.is_dark { 0.45 } else { 0.4 });
    let added_col = to_hsla(palette.added);
    let mod_col = to_hsla(palette.modified);
    let del_col = to_hsla(palette.deleted);
    let match_col = to_hsla(palette.accent);
    let err_col = to_hsla(palette.deleted);
    let warn_col = to_hsla(palette.warning);

    let state = editor.read(cx);
    let editor_line_h = state.line_height().map(f32::from).unwrap_or(22.0);
    let editor_vp_h = f32::from(state.input_bounds().size.height).max(200.0);
    let cur_scroll_y = f32::from(state.scroll_offset().y);
    let cur_display_row = state
        .display_map()
        .buffer_line_to_display_row(state.cursor_position().line as usize);
    let mut diag_rows: Vec<(usize, bool)> = Vec::new();
    if let Some(diags) = state.diagnostics() {
        let max_len = state.text().len();
        for entry in diags.iter() {
            let row = state
                .display_map()
                .offset_to_display_row(entry.range.start.min(max_len), false);
            let is_err = matches!(
                entry.diagnostic.severity,
                gpui_component::highlighter::DiagnosticSeverity::Error
            );
            diag_rows.push((row, is_err));
        }
    }

    let paint_canvas = canvas(
        move |bounds, _, _| bounds,
        move |bounds, _, window, _| {
            let mm_h = f32::from(bounds.size.height);
            let mm_w = f32::from(bounds.size.width);
            if mm_h <= 2.0 || mm_w <= 2.0 {
                return;
            }
            let layout = compute_minimap_layout(
                cache.display_row_count,
                editor_line_h,
                editor_vp_h,
                cur_scroll_y,
                mm_h,
            );
            let ox = f32::from(bounds.origin.x);
            let oy = f32::from(bounds.origin.y);
            let code_x = ox + 8.0;
            let max_code_w = (mm_w - 14.0).max(16.0);
            let step = cache.step.max(1);

            // 1. 绘制采样代码行缩略条
            let first_vis_row = (layout.minimap_scroll_y / layout.row_pitch).floor() as usize;
            let max_vis_rows = (mm_h / layout.row_pitch).ceil() as usize + 2;
            let first_sample_idx = first_vis_row / step;
            let last_sample_idx = ((first_vis_row + max_vis_rows) / step + 1).min(cache.samples.len());

            for (offset, sample) in cache.samples[first_sample_idx..last_sample_idx]
                .iter()
                .enumerate()
            {
                let display_row = (first_sample_idx + offset) * step;
                let y = oy + (display_row as f32) * layout.row_pitch - layout.minimap_scroll_y;
                if y < oy - 2.0 || y > oy + mm_h {
                    continue;
                }
                if let Some(kind) = git_markers.get(&sample.buffer_line) {
                    let gc = match kind {
                        LineChangeKind::Added => added_col,
                        LineChangeKind::Modified => mod_col,
                        LineChangeKind::Deleted => del_col,
                    };
                    window.paint_quad(fill(
                        Bounds::new(point(px(ox + 2.0), px(y)), size(px(2.5), px(2.0))),
                        gc,
                    ));
                }
                if sample.len == 0 {
                    continue;
                }
                let x = code_x + (sample.indent as f32 * 0.9).min(max_code_w * 0.45);
                let w = ((sample.len as f32) * 0.72).clamp(3.0, max_code_w - (x - code_x));
                let color: Hsla = match sample.tone {
                    SampleTone::Normal => text_col,
                    SampleTone::Comment => comment_col,
                    SampleTone::Keyword => kw_col,
                    SampleTone::StringLit => str_col,
                };
                window.paint_quad(fill(
                    Bounds::new(point(px(x), px(y)), size(px(w), px(1.6))),
                    color,
                ));
            }

            // 2. 绘制搜索命中标记与诊断标记
            for row in &search_rows {
                let y = oy + (*row as f32) * layout.row_pitch - layout.minimap_scroll_y;
                if y >= oy && y <= oy + mm_h {
                    window.paint_quad(fill(
                        Bounds::new(point(px(ox + mm_w - 8.0), px(y)), size(px(6.0), px(2.2))),
                        match_col,
                    ));
                }
            }
            for &(row, is_err) in &diag_rows {
                let y = oy + (row as f32) * layout.row_pitch - layout.minimap_scroll_y;
                if y >= oy && y <= oy + mm_h {
                    window.paint_quad(fill(
                        Bounds::new(point(px(ox + mm_w - 5.0), px(y)), size(px(4.0), px(2.5))),
                        if is_err { err_col } else { warn_col },
                    ));
                }
            }

            // 3. 当前光标行微弱高亮条
            let cur_y = oy + (cur_display_row as f32) * layout.row_pitch - layout.minimap_scroll_y;
            if cur_y >= oy && cur_y <= oy + mm_h {
                window.paint_quad(fill(
                    Bounds::new(point(px(ox + 1.0), px(cur_y)), size(px(mm_w - 2.0), px(2.0))),
                    to_hsla_alpha(
                        gles_core::theme::Rgb::hex(0x91BAFF),
                        0.38,
                    ),
                ));
            }

            // 4. 视口滑块
            let slider_bounds = Bounds::new(
                point(px(ox), px(oy + layout.slider_top)),
                size(px(mm_w), px(layout.slider_height)),
            );
            window.paint_quad(fill(slider_bounds, slider_bg));
            window.paint_quad(fill(
                Bounds::new(
                    point(px(ox), px(oy + layout.slider_top)),
                    size(px(2.0), px(layout.slider_height)),
                ),
                accent,
            ));
            window.paint_quad(fill(
                Bounds::new(
                    point(px(ox), px(oy + layout.slider_top)),
                    size(px(mm_w), px(1.0)),
                ),
                slider_border,
            ));
            window.paint_quad(fill(
                Bounds::new(
                    point(px(ox), px(oy + layout.slider_top + layout.slider_height - 1.0)),
                    size(px(mm_w), px(1.0)),
                ),
                slider_border,
            ));
        },
    )
    .size_full();

    let on_drag_end = std::rc::Rc::new(on_drag_end);
    let on_drag_end_out = on_drag_end.clone();

    div()
        .id("editor-minimap")
        .w(px(MINIMAP_WIDTH))
        .h_full()
        .flex_shrink_0()
        .bg(bg)
        .border_l_1()
        .border_color(border)
        .cursor_pointer()
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                on_drag_start(this, f32::from(ev.position.y), window, cx);
                cx.stop_propagation();
            }),
        )
        .on_mouse_move(cx.listener(move |this, ev: &MouseMoveEvent, window, cx| {
            on_drag_move(this, f32::from(ev.position.y), window, cx);
        }))
        .on_mouse_up(
            MouseButton::Left,
            cx.listener(move |this, _ev: &MouseUpEvent, window, cx| {
                on_drag_end(this, window, cx);
            }),
        )
        .on_mouse_up_out(
            MouseButton::Left,
            cx.listener(move |this, _ev: &MouseUpEvent, window, cx| {
                on_drag_end_out(this, window, cx);
            }),
        )
        .child(paint_canvas)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn minimap_maps_top_middle_and_bottom_accurately_for_large_files() {
        let layout = compute_minimap_layout(20_000, 22.0, 600.0, 0.0, 600.0);
        assert!(layout.max_editor_scroll > 400_000.0);
        assert_eq!(pointer_y_to_editor_scroll_y(0.0, &layout, 600.0), 0.0);
        let bottom = pointer_y_to_editor_scroll_y(600.0, &layout, 600.0);
        assert!((bottom + layout.max_editor_scroll).abs() < 1.0);
        let mid = pointer_y_to_editor_scroll_y(300.0, &layout, 600.0);
        assert!((mid + layout.max_editor_scroll * 0.5).abs() < 2000.0);
    }

    #[test]
    fn minimap_samples_comment_keyword_and_indentation() {
        let s1 = sample_line_text("    pub fn demo() {}", 3);
        assert_eq!(s1.indent, 4);
        assert_eq!(s1.tone, SampleTone::Keyword);
        let s2 = sample_line_text("\t// 注释内容", 4);
        assert_eq!(s2.indent, 4);
        assert_eq!(s2.tone, SampleTone::Comment);
        let s3 = sample_line_text("   ", 5);
        assert_eq!(s3.len, 0);
    }
}
