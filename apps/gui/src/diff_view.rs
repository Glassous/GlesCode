use gles_core::theme::GlesPalette;
use gles_git::{DiffKind, FileDiff};
use gpui::prelude::*;
use gpui::{AnyElement, div, px};

use crate::icons::{GlesIcon, gles_icon};
use crate::theme::{to_hsla, to_hsla_alpha};

/// 在 GPUI 中渲染高精度并排（Side-by-Side）与内联（Inline）代码 Diff 视图。
pub fn render_diff_view(
    diff: &FileDiff,
    side_by_side: bool,
    palette: &GlesPalette,
    font_family: &str,
    font_size: f32,
    staged: Option<bool>,
    cx: &mut gpui::Context<crate::workbench::GlesWorkbench>,
) -> AnyElement {
    let bg = to_hsla(palette.paper);
    let rail = to_hsla(palette.rail);
    let border = to_hsla(palette.line);
    let text = to_hsla(palette.text);
    let muted = to_hsla(palette.text_muted);
    let add_fg = to_hsla(palette.added);

    let del_fg = to_hsla(palette.deleted);
    let add_bg = to_hsla_alpha(palette.added, if palette.is_dark { 0.14 } else { 0.12 });

    let del_bg = to_hsla_alpha(palette.deleted, if palette.is_dark { 0.15 } else { 0.12 });
    let font = font_family.to_string();

    let action = |idx: usize, changed: bool| {
        div()
            .w(px(if staged.is_some() { 24. } else { 0. }))
            .flex_none()
            .when(changed && staged.is_some(), |d| {
                d.child(
                    div()
                        .id(("diff-index", idx))
                        .cursor_pointer()
                        .size(px(19.))
                        .rounded_sm()
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_color(muted)
                        .hover(|s| s.bg(border).text_color(text))
                        .child(gles_icon(
                            if staged == Some(true) {
                                GlesIcon::Minus
                            } else {
                                GlesIcon::Plus
                            },
                            14.,
                        ))
                        .on_click(
                            cx.listener(move |this, _, _, cx| this.toggle_diff_line(idx, cx)),
                        ),
                )
            })
    };
    let header = div()
        .px_3()
        .py_1p5()
        .bg(rail)
        .border_b_1()
        .border_color(border)
        .flex()
        .items_center()
        .justify_between()
        .text_xs()
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(text)
                        .child(diff.rel_path.clone()),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .text_color(muted)
                        .child(diff.old_label.clone())
                        .child(gles_icon(GlesIcon::ArrowLeftRight, 12.0))
                        .child(diff.new_label.clone()),
                ),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .when_some(staged, |d, staged| {
                    d.child(div().text_color(muted).child(if staged {
                        "− 取消暂存行"
                    } else {
                        "+ 暂存行"
                    }))
                })
                .child(
                    div()
                        .text_color(add_fg)
                        .child(format!("+{}", diff.additions)),
                )
                .child(
                    div()
                        .text_color(del_fg)
                        .child(format!("-{}", diff.deletions)),
                ),
        );

    let body =
        if side_by_side {
            div()
                .id("diff-scroll-sbs")
                .flex_1()
                .overflow_y_scroll()
                .font_family(font)
                .text_size(px(font_size))
                .children(diff.rows.iter().enumerate().map(|(idx, row)| {
                    let (left_bg, right_bg, left_color, right_color, left_mark, right_mark) =
                        match row.kind {
                            DiffKind::Equal => (bg, bg, muted, muted, " ", " "),
                            DiffKind::Delete => (del_bg, rail, del_fg, muted, "-", " "),
                            DiffKind::Insert => (rail, add_bg, muted, add_fg, " ", "+"),
                            DiffKind::Replace => (del_bg, add_bg, del_fg, add_fg, "-", "+"),
                        };
                    div()
                        .w_full()
                        .flex()
                        .child(
                            div()
                                .w_1_2()
                                .bg(left_bg)
                                .border_r_1()
                                .border_color(border)
                                .flex()
                                .px_2()
                                .py_0p5()
                                .gap_2()
                                .child(action(idx, row.kind != DiffKind::Equal))
                                .child(
                                    div().w(px(36.0)).text_right().text_color(muted).child(
                                        row.old_line.map(|n| n.to_string()).unwrap_or_default(),
                                    ),
                                )
                                .child(
                                    div()
                                        .w(px(12.0))
                                        .font_weight(gpui::FontWeight::BOLD)
                                        .text_color(left_color)
                                        .child(left_mark),
                                )
                                .child(div().flex_1().text_color(text).child(row.old_text.clone())),
                        )
                        .child(
                            div()
                                .w_1_2()
                                .bg(right_bg)
                                .flex()
                                .px_2()
                                .py_0p5()
                                .gap_2()
                                .child(
                                    div().w(px(36.0)).text_right().text_color(muted).child(
                                        row.new_line.map(|n| n.to_string()).unwrap_or_default(),
                                    ),
                                )
                                .child(
                                    div()
                                        .w(px(12.0))
                                        .font_weight(gpui::FontWeight::BOLD)
                                        .text_color(right_color)
                                        .child(right_mark),
                                )
                                .child(div().flex_1().text_color(text).child(row.new_text.clone())),
                        )
                }))
        } else {
            let mut inline_rows = Vec::new();
            for (idx, row) in diff.rows.iter().enumerate() {
                match row.kind {
                    DiffKind::Equal => {
                        inline_rows.push((
                            idx,
                            false,
                            bg,
                            muted,
                            " ",
                            row.old_line,
                            row.new_line,
                            row.new_text.clone(),
                        ));
                    }
                    DiffKind::Delete => {
                        inline_rows.push((
                            idx,
                            row.kind == DiffKind::Delete,
                            del_bg,
                            del_fg,
                            "-",
                            row.old_line,
                            None,
                            row.old_text.clone(),
                        ));
                    }
                    DiffKind::Insert => {
                        inline_rows.push((
                            idx,
                            true,
                            add_bg,
                            add_fg,
                            "+",
                            None,
                            row.new_line,
                            row.new_text.clone(),
                        ));
                    }
                    DiffKind::Replace => {
                        inline_rows.push((
                            idx,
                            row.kind == DiffKind::Delete,
                            del_bg,
                            del_fg,
                            "-",
                            row.old_line,
                            None,
                            row.old_text.clone(),
                        ));
                        inline_rows.push((
                            idx,
                            true,
                            add_bg,
                            add_fg,
                            "+",
                            None,
                            row.new_line,
                            row.new_text.clone(),
                        ));
                    }
                }
            }
            div()
                .id("diff-scroll-inline")
                .flex_1()
                .overflow_y_scroll()
                .font_family(font)
                .text_size(px(font_size))
                .children(inline_rows.into_iter().map(
                    |(idx, changed, row_bg, mark_color, mark, old_l, new_l, content)| {
                        div()
                            .w_full()
                            .bg(row_bg)
                            .flex()
                            .child(action(idx, changed))
                            .px_2()
                            .py_0p5()
                            .gap_2()
                            .child(
                                div()
                                    .w(px(36.0))
                                    .text_right()
                                    .text_color(muted)
                                    .child(old_l.map(|n| n.to_string()).unwrap_or_default()),
                            )
                            .child(
                                div()
                                    .w(px(36.0))
                                    .text_right()
                                    .text_color(muted)
                                    .child(new_l.map(|n| n.to_string()).unwrap_or_default()),
                            )
                            .child(
                                div()
                                    .w(px(12.0))
                                    .font_weight(gpui::FontWeight::BOLD)
                                    .text_color(mark_color)
                                    .child(mark),
                            )
                            .child(div().flex_1().text_color(text).child(content))
                    },
                ))
        };

    div()
        .size_full()
        .bg(bg)
        .flex()
        .flex_col()
        .child(header)
        .child(body)
        .into_any_element()
}
