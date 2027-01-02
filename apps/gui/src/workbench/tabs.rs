use std::collections::HashMap;
use std::path::{Path, PathBuf};

use gpui::prelude::*;
use gpui::{Context, MouseButton, Window, div, px};
use gpui_component::input::Position;

use super::{GlesWorkbench, OpenTab, OpenTabKind};
use crate::theme::to_hsla;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ClosedTabRecord {
    pub path: PathBuf,
    pub cursor: Position,
}

#[derive(Debug, Clone)]
pub(super) struct TabContextMenu {
    pub tab_idx: usize,
    pub x: f32,
    pub y: f32,
}

#[derive(Debug, Clone, Copy)]
pub(super) struct TabDragState {
    pub source_idx: usize,
    pub start_x: f32,
    pub current_x: f32,
    pub active: bool,
    pub target_idx: usize,
}

/// 同名文件标签消歧：当多个打开的代码标签拥有相同文件名时，附带最短父目录后缀（如 `a/mod.rs`、`b/mod.rs`）。
pub(super) fn disambiguated_tab_titles(tabs: &[OpenTab]) -> Vec<String> {
    let mut name_counts: HashMap<String, usize> = HashMap::new();
    for tab in tabs {
        if let OpenTabKind::Code { doc, .. } = &tab.kind {
            *name_counts
                .entry(doc.title.to_ascii_lowercase())
                .or_insert(0) += 1;
        }
    }

    tabs.iter()
        .map(|tab| match &tab.kind {
            OpenTabKind::Code { doc, .. } => {
                let dup = name_counts
                    .get(&doc.title.to_ascii_lowercase())
                    .copied()
                    .unwrap_or(0)
                    > 1;
                if dup
                    && let Some(path) = &doc.path
                    && let Some(parent_hint) = short_parent_hint(path)
                {
                    format!("{} · {parent_hint}", doc.title)
                } else {
                    doc.title.clone()
                }
            }
            _ => tab.title(),
        })
        .collect()
}

fn short_parent_hint(path: &Path) -> Option<String> {
    let parent = path.parent()?;
    let p1 = parent.file_name()?.to_string_lossy();
    if let Some(gp) = parent.parent().and_then(|p| p.file_name()) {
        let p0 = gp.to_string_lossy();
        if !p0.is_empty() && p1.len() <= 5 {
            return Some(format!("{p0}/{p1}"));
        }
    }
    (!p1.is_empty()).then(|| p1.into_owned())
}

/// 将 `source_idx` 移动到 `target_idx` 并返回新的活动标签下标。
pub(super) fn reorder_index(
    len: usize,
    source_idx: usize,
    target_idx: usize,
    active_idx: Option<usize>,
) -> Option<(usize, Option<usize>)> {
    if source_idx >= len || target_idx >= len || source_idx == target_idx {
        return None;
    }
    let next_active = active_idx.map(|cur| {
        if cur == source_idx {
            target_idx
        } else if source_idx < cur && cur <= target_idx {
            cur - 1
        } else if target_idx <= cur && cur < source_idx {
            cur + 1
        } else {
            cur
        }
    });
    Some((target_idx, next_active))
}

impl GlesWorkbench {
    pub(super) fn record_closed_tab(&mut self, tab: &OpenTab, cx: &App) {
        if let OpenTabKind::Code { doc, editor, .. } = &tab.kind
            && let Some(path) = doc.path.clone()
        {
            let cursor = editor.read(cx).cursor_position();
            self.closed_tabs
                .retain(|item| !item.path.to_string_lossy().eq_ignore_ascii_case(&path.to_string_lossy()));
            self.closed_tabs.push(ClosedTabRecord { path, cursor });
            if self.closed_tabs.len() > 30 {
                self.closed_tabs.remove(0);
            }
        }
    }

    pub(super) fn reopen_last_closed_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        while let Some(rec) = self.closed_tabs.pop() {
            if !rec.path.is_file() {
                continue;
            }
            self.open_file_path(&rec.path, window, cx);
            if let Some(idx) = self.active_tab
                && let Some(OpenTabKind::Code { editor, .. }) = self.tabs.get(idx).map(|t| &t.kind)
            {
                let pos = rec.cursor;
                editor.update(cx, |ed, cx| {
                    ed.set_cursor_position(pos, window, cx);
                    ed.focus(window, cx);
                });
            }
            return;
        }
        self.set_toast("没有可重新打开的已关闭文件", cx);
    }

    pub(super) fn commit_tab_reorder(&mut self, source_idx: usize, target_idx: usize, cx: &mut Context<Self>) {
        if let Some((dest, next_active)) =
            reorder_index(self.tabs.len(), source_idx, target_idx, self.active_tab)
        {
            let item = self.tabs.remove(source_idx);
            self.tabs.insert(dest, item);
            self.active_tab = next_active;
            self.tab_bounds.clear();
            cx.notify();
        }
    }

    pub(super) fn render_tab_context_menu(
        &self,
        menu: TabContextMenu,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let p = &self.palette;
        let rail = to_hsla(p.rail);
        let border = to_hsla(p.line);
        let text = to_hsla(p.text);
        let muted = to_hsla(p.text_muted);
        let hover_bg = to_hsla(p.surface_hover);
        let has_closed = !self.closed_tabs.is_empty();
        let tab_idx = menu.tab_idx;

        let item = |id: &'static str, label: &'static str, shortcut: &'static str, enabled: bool| {
            div()
                .id(id)
                .px_2p5()
                .py_1()
                .rounded(px(4.0))
                .flex()
                .items_center()
                .justify_between()
                .gap_4()
                .text_xs()
                .text_color(if enabled { text } else { muted })
                .when(enabled, |d| d.cursor_pointer().hover(move |s| s.bg(hover_bg)))
                .child(label)
                .when(!shortcut.is_empty(), |d| {
                    d.child(div().text_size(px(10.5)).text_color(muted).child(shortcut))
                })
        };

        div()
            .id("tab-ctx-backdrop")
            .absolute()
            .inset_0()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.tab_context_menu = None;
                    cx.notify();
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, _, _, cx| {
                    this.tab_context_menu = None;
                    cx.notify();
                }),
            )
            .child(
                div()
                    .absolute()
                    .left(px(menu.x.max(8.0)))
                    .top(px(menu.y.max(36.0)))
                    .w(px(210.0))
                    .p_1()
                    .rounded(px(7.0))
                    .bg(rail)
                    .border_1()
                    .border_color(border)
                    .shadow_lg()
                    .flex()
                    .flex_col()
                    .gap_0p5()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(item("tctx-close", "关闭", "Ctrl+W", true).on_click(cx.listener(
                        move |this, _, window, cx| {
                            this.tab_context_menu = None;
                            this.request_close_tab(tab_idx, window, cx);
                        },
                    )))
                    .child(
                        item("tctx-close-others", "关闭其他标签", "", self.tabs.len() > 1).on_click(
                            cx.listener(move |this, _, window, cx| {
                                this.tab_context_menu = None;
                                this.request_close_other_tabs(tab_idx, window, cx);
                            }),
                        ),
                    )
                    .child(
                        item(
                            "tctx-close-right",
                            "关闭右侧标签",
                            "",
                            tab_idx + 1 < self.tabs.len(),
                        )
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.tab_context_menu = None;
                            this.request_close_tabs_to_right(tab_idx, window, cx);
                        })),
                    )
                    .child(item("tctx-close-all", "关闭全部标签", "", !self.tabs.is_empty()).on_click(
                        cx.listener(|this, _, window, cx| {
                            this.tab_context_menu = None;
                            this.request_close_all_tabs(window, cx);
                        }),
                    ))
                    .child(div().h(px(1.0)).my_0p5().bg(border))
                    .child(
                        item(
                            "tctx-reopen",
                            "重新打开已关闭文件",
                            "Ctrl+Shift+T",
                            has_closed,
                        )
                        .when(has_closed, |d| {
                            d.on_click(cx.listener(|this, _, window, cx| {
                                this.tab_context_menu = None;
                                this.reopen_last_closed_tab(window, cx);
                            }))
                        }),
                    ),
            )
    }
}

use gpui::App;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reorders_tabs_and_preserves_active_tab_identity() {
        // 把索引 0 拖到索引 2，原激活在 1 -> 新激活应左移到 0
        assert_eq!(reorder_index(4, 0, 2, Some(1)), Some((2, Some(0))));
        // 把激活标签 0 拖到 2 -> 新激活为 2
        assert_eq!(reorder_index(4, 0, 2, Some(0)), Some((2, Some(2))));
        // 把索引 3 拖到 1，原激活在 2 -> 新激活右移到 3
        assert_eq!(reorder_index(4, 3, 1, Some(2)), Some((1, Some(3))));
        // 相同索引返回 None
        assert_eq!(reorder_index(4, 2, 2, Some(2)), None);
    }

    #[test]
    fn computes_short_parent_hint_for_duplicate_filenames() {
        assert_eq!(
            short_parent_hint(Path::new(r"D:\repo\apps\gui\src\mod.rs")).as_deref(),
            Some("gui/src")
        );
        assert_eq!(
            short_parent_hint(Path::new(r"D:\repo\workbench\theme.rs")).as_deref(),
            Some("workbench")
        );
    }
}
