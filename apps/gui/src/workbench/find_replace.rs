use std::ops::Range;

use gles_search::{SearchHit, SearchOptions};
use gpui::prelude::*;
use gpui::{Context, HighlightStyle, Window, div, px};
use gpui_component::input::{
    EditorState, Input, RangeDecoration, RangeDecorationStyle, RopeExt as _, TextDecoration,
};
use regex::RegexBuilder;

use super::{GlesWorkbench, OpenTabKind};
use crate::icons::{GlesIcon, gles_icon};
use crate::theme::{to_hsla, to_hsla_alpha};

#[derive(Debug, Clone, Default)]
pub(super) struct InFileFindOptions {
    pub case_sensitive: bool,
    pub whole_word: bool,
    pub use_regex: bool,
    pub show_replace: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ResolvedSearchJump {
    pub byte_range: Range<usize>,
    pub line_1based: usize,
    pub shifted_by_unsaved_edits: bool,
}

/// 在当前编辑器内存缓冲中核对全局搜索命中位置，避免对有未保存修改的文件跳到过期行号或旧文本。
pub(super) fn resolve_live_search_hit(
    live_text: &str,
    target_line_1based: usize,
    query: &str,
    opts: &SearchOptions,
) -> Option<ResolvedSearchJump> {
    if query.is_empty() || live_text.is_empty() {
        return None;
    }
    let pattern = if opts.use_regex {
        query.to_string()
    } else {
        regex::escape(query)
    };
    let wrapped = if opts.whole_word {
        format!(r"\b(?:{pattern})\b")
    } else {
        pattern
    };
    let re = RegexBuilder::new(&wrapped)
        .case_insensitive(!opts.case_sensitive)
        .multi_line(true)
        .build()
        .ok()?;

    // 预计算每行起止字节偏移（1-based）
    let mut line_starts = Vec::new();
    line_starts.push(0usize);
    for (idx, b) in live_text.bytes().enumerate() {
        if b == b'\n' {
            line_starts.push(idx + 1);
        }
    }
    let byte_to_line = |byte_off: usize| -> usize {
        match line_starts.binary_search(&byte_off) {
            Ok(i) => i + 1,
            Err(i) => i.max(1),
        }
    };

    let mut best: Option<(usize, Range<usize>, usize)> = None;
    for m in re.find_iter(live_text) {
        let line = byte_to_line(m.start());
        let dist = line.abs_diff(target_line_1based);
        if dist == 0 {
            return Some(ResolvedSearchJump {
                byte_range: m.start()..m.end(),
                line_1based: line,
                shifted_by_unsaved_edits: false,
            });
        }
        if best.as_ref().is_none_or(|(best_dist, _, _)| dist < *best_dist) {
            best = Some((dist, m.start()..m.end(), line));
        }
    }

    best.map(|(_, range, line)| ResolvedSearchJump {
        byte_range: range,
        line_1based: line,
        shifted_by_unsaved_edits: true,
    })
}

impl GlesWorkbench {
    /// 点击侧栏全局搜索结果时：复用已打开标签、核对未保存内容、展开折叠块、滚入视口并高亮命中词。
    pub(super) fn open_global_search_hit(
        &mut self,
        hit: &SearchHit,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let query = self.search_input.read(cx).value().to_string();
        let search_opts = self.search_opts.clone();
        self.open_file_path(&hit.path, window, cx);
        let Some(idx) = self.active_tab else {
            return;
        };
        let is_dirty = self.is_tab_dirty_live(idx, cx);
        let live_text = match self.tabs.get(idx).map(|t| &t.kind) {
            Some(OpenTabKind::Code { editor, .. }) => editor.read(cx).value().to_string(),
            _ => return,
        };

        let target_line = (hit.line_number as usize).max(1);
        let resolved = resolve_live_search_hit(&live_text, target_line, &query, &search_opts);

        // 同步到页内查找并高亮所有命中项，方便继续按 Enter / F3 跳转
        if !query.is_empty() {
            self.in_file_find_opts.case_sensitive = search_opts.case_sensitive;
            self.in_file_find_opts.whole_word = search_opts.whole_word;
            self.in_file_find_opts.use_regex = search_opts.use_regex;
            self.in_file_find_input
                .update(cx, |inp, cx| inp.set_value(query.clone(), window, cx));
        }

        if let Some(OpenTabKind::Code { editor, .. }) = self.tabs.get(idx).map(|t| &t.kind) {
            let editor = editor.clone();
            match resolved {
                Some(jump) => {
                    editor.update(cx, |ed, cx| {
                        let start_pos = ed.text().offset_to_position(jump.byte_range.start);
                        ed.unfold_at(start_pos, cx);
                        ed.set_search_whole_word(search_opts.whole_word, cx);
                        ed.set_search_regex(search_opts.use_regex, cx);
                        ed.set_search_query(query.clone(), !search_opts.case_sensitive, cx);
                        ed.set_cursor_position(start_pos, window, cx);
                        ed.set_selected_range(jump.byte_range.clone(), cx);
                        ed.focus(window, cx);
                    });
                    self.sync_search_decorations_for_tab(idx, cx);
                    if is_dirty && jump.shifted_by_unsaved_edits {
                        self.set_toast(
                            format!(
                                "文件含未保存修改，已自动核对并定位至第 {} 行",
                                jump.line_1based
                            ),
                            cx,
                        );
                    }
                }
                None => {
                    editor.update(cx, |ed, cx| {
                        let safe_line = target_line
                            .saturating_sub(1)
                            .min(ed.text().lines_len().saturating_sub(1)) as u32;
                        let pos = gpui_component::input::Position::new(safe_line, 0);
                        ed.unfold_at(pos, cx);
                        ed.set_cursor_position(pos, window, cx);
                        ed.focus(window, cx);
                    });
                    if is_dirty {
                        self.set_toast("文件有未保存修改，原搜索词在当前内容中已不存在", cx);
                    }
                }
            }
        }
        cx.notify();
    }

    pub(super) fn open_in_file_find(
        &mut self,
        with_replace: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(idx) = self.active_tab else {
            return;
        };
        if !matches!(self.tabs.get(idx).map(|t| &t.kind), Some(OpenTabKind::Code { .. })) {
            return;
        }
        self.in_file_find_open = true;
        self.in_file_find_opts.show_replace = with_replace;

        // 若编辑器已有单行选区，自动带入查找框
        let selected = match &self.tabs[idx].kind {
            OpenTabKind::Code { editor, .. } => {
                let s = editor.read(cx).selected_text().to_string();
                (!s.is_empty() && !s.contains('\n')).then_some(s)
            }
            _ => None,
        };
        if let Some(sel) = selected {
            self.in_file_find_input.update(cx, |inp, cx| {
                inp.set_value(sel, window, cx);
                inp.select_all(window, cx);
                inp.focus(window, cx);
            });
        } else {
            self.in_file_find_input.update(cx, |inp, cx| {
                inp.select_all(window, cx);
                inp.focus(window, cx);
            });
        }
        self.apply_in_file_find_query(cx);
    }

    pub(super) fn close_in_file_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.in_file_find_open = false;
        if let Some(idx) = self.active_tab
            && let Some(OpenTabKind::Code {
                editor,
                search_text_dec,
                search_range_dec,
                ..
            }) = self.tabs.get(idx).map(|t| &t.kind)
        {
            search_text_dec.clear(cx);
            search_range_dec.clear(cx);
            editor.update(cx, |ed, cx| {
                ed.close_search(cx);
                ed.focus(window, cx);
            });
        }
        cx.notify();
    }

    pub(super) fn apply_in_file_find_query(&mut self, cx: &mut Context<Self>) {
        let Some(idx) = self.active_tab else {
            self.in_file_find_status = None;
            return;
        };
        let query = self.in_file_find_input.read(cx).value().to_string();
        let opts = self.in_file_find_opts.clone();
        let Some(OpenTabKind::Code { editor, .. }) = self.tabs.get(idx).map(|t| &t.kind) else {
            return;
        };
        let editor = editor.clone();
        editor.update(cx, |ed, cx| {
            if query.is_empty() {
                ed.close_search(cx);
            } else {
                ed.set_search_whole_word(opts.whole_word, cx);
                ed.set_search_regex(opts.use_regex, cx);
                ed.set_search_query(query.clone(), !opts.case_sensitive, cx);
            }
        });
        self.sync_search_decorations_for_tab(idx, cx);
        cx.notify();
    }

    pub(super) fn find_next_in_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(idx) = self.active_tab else {
            return;
        };
        let Some(OpenTabKind::Code { editor, .. }) = self.tabs.get(idx).map(|t| &t.kind) else {
            return;
        };
        let editor = editor.clone();
        editor.update(cx, |ed, cx| {
            if let Some(range) = ed.next_search_match(cx) {
                let pos = ed.text().offset_to_position(range.start);
                ed.unfold_at(pos, cx);
                ed.set_cursor_position(pos, window, cx);
                ed.set_selected_range(range, cx);
            }
        });
        self.sync_search_decorations_for_tab(idx, cx);
        cx.notify();
    }

    pub(super) fn find_prev_in_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(idx) = self.active_tab else {
            return;
        };
        let Some(OpenTabKind::Code { editor, .. }) = self.tabs.get(idx).map(|t| &t.kind) else {
            return;
        };
        let editor = editor.clone();
        editor.update(cx, |ed, cx| {
            if let Some(range) = ed.previous_search_match(cx) {
                let pos = ed.text().offset_to_position(range.start);
                ed.unfold_at(pos, cx);
                ed.set_cursor_position(pos, window, cx);
                ed.set_selected_range(range, cx);
            }
        });
        self.sync_search_decorations_for_tab(idx, cx);
        cx.notify();
    }

    pub(super) fn replace_one_in_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(idx) = self.active_tab else {
            return;
        };
        let replacement = self.in_file_replace_input.read(cx).value().to_string();
        let Some(OpenTabKind::Code { editor, .. }) = self.tabs.get(idx).map(|t| &t.kind) else {
            return;
        };
        let editor = editor.clone();
        editor.update(cx, |ed, cx| {
            ed.replace_current_search_match(&replacement, window, cx);
        });
        self.sync_search_decorations_for_tab(idx, cx);
        cx.notify();
    }

    pub(super) fn replace_all_in_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(idx) = self.active_tab else {
            return;
        };
        let replacement = self.in_file_replace_input.read(cx).value().to_string();
        let Some(OpenTabKind::Code { editor, .. }) = self.tabs.get(idx).map(|t| &t.kind) else {
            return;
        };
        let editor = editor.clone();
        let count = editor.update(cx, |ed, cx| {
            ed.replace_all_search_matches(&replacement, window, cx)
        });
        self.sync_search_decorations_for_tab(idx, cx);
        self.in_file_find_status = Some(format!("已替换 {count} 处"));
        cx.notify();
    }

    /// 同步搜索命中词的高对比装饰：
    /// 命中词在 `#35517D` 底上强制使用正文色 `#E2E7F0`（避免关键字淡紫在命中底对比度仅 4.1:1），
    /// 并叠加雾蓝 `#91BAFF` 描边。
    pub(super) fn sync_search_decorations_for_tab(&mut self, idx: usize, cx: &mut Context<Self>) {
        let Some(OpenTabKind::Code {
            editor,
            search_text_dec,
            search_range_dec,
            ..
        }) = self.tabs.get(idx).map(|t| &t.kind)
        else {
            return;
        };
        let search_text_dec = search_text_dec.clone();
        let search_range_dec = search_range_dec.clone();
        let (active, invalid, label, ranges, cur_ix) = {
            let ed = editor.read(cx);
            let sess = ed.search_session();
            let active = sess.is_active() && !sess.query.is_empty();
            let invalid = sess.matcher.is_invalid();
            let label = sess.matcher.label();
            let ranges = if active {
                sess.matcher.matched_ranges().to_vec()
            } else {
                Vec::new()
            };
            let cur_ix = sess.matcher.current_match_index();
            (active, invalid, label, ranges, cur_ix)
        };

        if !active {
            search_text_dec.clear(cx);
            search_range_dec.clear(cx);
            self.in_file_find_status = None;
            return;
        }
        if invalid {
            search_text_dec.clear(cx);
            search_range_dec.clear(cx);
            self.in_file_find_status = Some("正则无效".to_string());
            return;
        }

        let p = &self.palette;
        let text_fg = to_hsla(p.text);
        let match_bg = to_hsla(p.match_bg);
        let other_bg = to_hsla_alpha(p.match_bg, if p.is_dark { 0.72 } else { 0.65 });
        let border_col = to_hsla(p.match_border);
        let other_border = to_hsla_alpha(p.match_border, 0.55);

        let mut text_decs = Vec::with_capacity(ranges.len());
        let mut range_decs = Vec::with_capacity(ranges.len());
        for (i, range) in ranges.into_iter().enumerate() {
            let is_cur = i == cur_ix;
            text_decs.push(TextDecoration::new(
                range.clone(),
                HighlightStyle {
                    color: Some(text_fg),
                    background_color: Some(if is_cur { match_bg } else { other_bg }),
                    ..Default::default()
                },
            ));
            range_decs.push(
                RangeDecoration::new(range)
                    .with_style(RangeDecorationStyle::Frame)
                    .with_color(if is_cur { border_col } else { other_border }),
            );
        }
        search_text_dec.set(text_decs, cx);
        search_range_dec.set(range_decs, cx);
        self.in_file_find_status = Some(if label == "0/0" {
            "无匹配".to_string()
        } else {
            label
        });
    }

    pub(super) fn search_match_display_rows(&self, editor: &EditorState) -> Vec<usize> {
        let sess = editor.search_session();
        if !sess.is_active() || sess.query.is_empty() {
            return Vec::new();
        }
        let dm = editor.display_map();
        let mut rows = Vec::new();
        for range in sess.matcher.matched_ranges().iter().take(400) {
            let row = dm.offset_to_display_row(range.start, false);
            if rows.last().copied() != Some(row) {
                rows.push(row);
            }
        }
        rows
    }

    pub(super) fn render_in_file_find_bar(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = &self.palette;
        let bg = to_hsla(p.paper);
        let rail = to_hsla(p.rail);
        let border = to_hsla(p.line);
        let text = to_hsla(p.text);
        let muted = to_hsla(p.text_muted);
        let accent = to_hsla(p.accent);
        let accent_text = to_hsla(p.accent_text);
        let hover_bg = to_hsla(p.surface_hover);

        let opt_btn = |id: &'static str, label: &'static str, active: bool| {
            div()
                .id(id)
                .px_1p5()
                .py_0p5()
                .rounded(px(4.0))
                .border_1()
                .border_color(if active { accent } else { border })
                .bg(if active { accent } else { bg })
                .text_color(if active { accent_text } else { text })
                .text_xs()
                .cursor_pointer()
                .child(label)
        };

        let icon_btn = |id: &'static str, icon: GlesIcon| {
            div()
                .id(id)
                .w(px(24.0))
                .h(px(24.0))
                .rounded(px(4.0))
                .flex()
                .items_center()
                .justify_center()
                .text_color(text)
                .cursor_pointer()
                .hover(move |s| s.bg(hover_bg))
                .child(gles_icon(icon, 13.0))
        };

        div()
            .px_3()
            .py_1p5()
            .bg(rail)
            .border_b_1()
            .border_color(border)
            .flex()
            .flex_col()
            .gap_1p5()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .child(
                        icon_btn(
                            "find-toggle-replace",
                            if self.in_file_find_opts.show_replace {
                                GlesIcon::ChevronDown
                            } else {
                                GlesIcon::ChevronRight
                            },
                        )
                        .on_click(cx.listener(|this, _, _w, cx| {
                            this.in_file_find_opts.show_replace =
                                !this.in_file_find_opts.show_replace;
                            cx.notify();
                        })),
                    )
                    .child(div().w(px(230.0)).child(Input::new(&self.in_file_find_input)))
                    .child(
                        opt_btn("find-case", "Aa", self.in_file_find_opts.case_sensitive).on_click(
                            cx.listener(|this, _, _w, cx| {
                                this.in_file_find_opts.case_sensitive =
                                    !this.in_file_find_opts.case_sensitive;
                                this.apply_in_file_find_query(cx);
                            }),
                        ),
                    )
                    .child(
                        opt_btn("find-word", "全词", self.in_file_find_opts.whole_word).on_click(
                            cx.listener(|this, _, _w, cx| {
                                this.in_file_find_opts.whole_word =
                                    !this.in_file_find_opts.whole_word;
                                this.apply_in_file_find_query(cx);
                            }),
                        ),
                    )
                    .child(
                        opt_btn("find-regex", ".*", self.in_file_find_opts.use_regex).on_click(
                            cx.listener(|this, _, _w, cx| {
                                this.in_file_find_opts.use_regex =
                                    !this.in_file_find_opts.use_regex;
                                this.apply_in_file_find_query(cx);
                            }),
                        ),
                    )
                    .child(
                        icon_btn("find-prev", GlesIcon::ChevronUp).on_click(cx.listener(
                            |this, _, window, cx| {
                                this.find_prev_in_file(window, cx);
                            },
                        )),
                    )
                    .child(
                        icon_btn("find-next", GlesIcon::ChevronDown).on_click(cx.listener(
                            |this, _, window, cx| {
                                this.find_next_in_file(window, cx);
                            },
                        )),
                    )
                    .when_some(self.in_file_find_status.clone(), |el, st| {
                        el.child(div().min_w(px(52.0)).text_xs().text_color(muted).child(st))
                    })
                    .child(
                        div()
                            .id("in-file-find-close")
                            .ml_auto()
                            .w(px(22.0))
                            .h(px(22.0))
                            .rounded(px(4.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .text_color(muted)
                            .hover(move |s| s.bg(hover_bg).text_color(text))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.close_in_file_find(window, cx);
                            }))
                            .child(gles_icon(GlesIcon::Close, 12.0)),
                    ),
            )
            .when(self.in_file_find_opts.show_replace, |d| {
                d.child(
                    div()
                        .pl(px(30.0))
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .child(div().w(px(230.0)).child(Input::new(&self.in_file_replace_input)))
                        .child(
                            div()
                                .id("in-file-replace-one")
                                .px_2p5()
                                .py_1()
                                .rounded(px(5.0))
                                .border_1()
                                .border_color(border)
                                .bg(bg)
                                .text_color(text)
                                .text_xs()
                                .cursor_pointer()
                                .hover(move |s| s.bg(hover_bg))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.replace_one_in_file(window, cx);
                                }))
                                .child("替换"),
                        )
                        .child(
                            div()
                                .id("in-file-replace-all")
                                .px_2p5()
                                .py_1()
                                .rounded(px(5.0))
                                .bg(accent)
                                .text_color(accent_text)
                                .text_xs()
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.replace_all_in_file(window, cx);
                                }))
                                .child("全部替换"),
                        ),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verifies_search_hit_against_unsaved_line_shifts_and_chinese() {
        let live = "// 新增三行\n// line 2\n// line 3\nlet accent = 0x91BAFF;\nlet 雾蓝 = accent;\n";
        // 原磁盘行号是第 1 行，但在内存中已下移到第 4 行
        let jump = resolve_live_search_hit(live, 1, "accent", &SearchOptions::default()).unwrap();
        assert_eq!(jump.line_1based, 4);
        assert!(jump.shifted_by_unsaved_edits);
        assert_eq!(&live[jump.byte_range], "accent");

        // 中文精确匹配
        let cn = resolve_live_search_hit(live, 5, "雾蓝", &SearchOptions::default()).unwrap();
        assert_eq!(cn.line_1based, 5);
        assert!(!cn.shifted_by_unsaved_edits);
        assert_eq!(&live[cn.byte_range], "雾蓝");
    }
}
