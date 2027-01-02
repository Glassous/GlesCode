use std::path::Path;

use gles_git::{ChangeKind, FileChange};
use gpui::prelude::*;
use gpui::{AnimationExt, Context, div, px};
use gpui_component::input::Input;

use crate::icons::{GlesIcon, gles_icon};
use crate::theme::{to_hsla, to_hsla_alpha};
use crate::workbench::{DiscardTarget, GlesWorkbench};

fn change_color(palette: &gles_core::theme::GlesPalette, kind: &ChangeKind) -> gpui::Hsla {
    match kind {
        ChangeKind::Added | ChangeKind::Untracked => to_hsla(palette.added),
        ChangeKind::Deleted | ChangeKind::Conflicted => to_hsla(palette.deleted),
        ChangeKind::Modified | ChangeKind::Renamed => to_hsla(palette.modified),
    }
}

fn split_rel_path(rel: &str) -> (String, String) {
    let norm = rel.replace('\\', "/");
    match norm.rsplit_once('/') {
        Some((dir, name)) => (name.to_string(), dir.to_string()),
        None => (norm, String::new()),
    }
}

impl GlesWorkbench {
    /// 渲染对齐 VS Code 体验的源代码管理（SCM）侧栏面板。
    pub(crate) fn render_scm_sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = &self.palette;
        let bg = to_hsla(p.paper);

        let border = to_hsla(p.line);
        let text = to_hsla(p.text);
        let muted = to_hsla(p.text_muted);
        let accent = to_hsla(p.accent);
        let accent_text = to_hsla(p.accent_text);
        let hover_bg = to_hsla(p.surface_hover);
        let danger = to_hsla(p.danger);

        let Some(repo_root) = self.git_status.repo_root.clone() else {
            let has_workspace = self.workspace_root.is_some();
            return div()
                .size_full()
                .p_4()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap_3()
                .child(div().text_color(muted).child(gles_icon(GlesIcon::GitRepo, 32.0)))
                .child(
                    div()
                        .text_xs()
                        .text_color(muted)
                        .text_center()
                        .child(if has_workspace {
                            "当前文件夹尚未初始化 Git 仓库。"
                        } else {
                            "打开项目文件夹后即可使用源代码管理。"
                        }),
                )
                .when(has_workspace, |d| {
                    d.child(
                        div()
                            .id("scm-init-repo-btn")
                            .px_4()
                            .py_2()
                            .rounded(px(6.0))
                            .bg(accent)
                            .text_color(accent_text)
                            .text_xs()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .on_click(cx.listener(|this, _, _w, cx| {
                                this.run_git_init(cx);
                            }))
                            .child(gles_icon(GlesIcon::GitBranch, 13.0))
                            .child("初始化仓库"),
                    )
                })
                .into_any_element();
        };

        let branch_name = self.git_status.branch.clone();
        let ahead = self.git_status.ahead;
        let behind = self.git_status.behind;
        let has_sync = ahead > 0 || behind > 0;
        let staged_count = self.git_status.staged.len();
        let unstaged_count = self.git_status.unstaged.len();
        let conflicted_count = self.git_status.conflicted.len();
        let stash_count = self.git_status.stashes.len();
        let commit_count = self.git_status.commits.len();

        let mut tree = |group: &'static str, changes: &[FileChange]| {
            let mut rows = Vec::new();
            let mut paths = std::collections::BTreeSet::new();
            let mut files: Vec<_> = changes.iter().enumerate().collect();
            files.sort_by(|(_, a), (_, b)| a.rel_path.split('/').cmp(b.rel_path.split('/')));
            'files: for (i, c) in files {
                let mut parent = String::new();
                if self.scm_tree {
                    for (depth, part) in c
                        .rel_path
                        .split('/')
                        .take(c.rel_path.matches('/').count())
                        .enumerate()
                    {
                        if !parent.is_empty() {
                            parent.push('/');
                        }
                        parent.push_str(part);
                        let key = (group, parent.clone());
                        let closed = self.collapsed_git.contains(&key);
                        if paths.insert(parent.clone()) {
                            rows.push(
                                div()
                                    .id(gpui::SharedString::from(format!("{group}/{parent}")))
                                    .pl(px(8. + depth as f32 * 13.))
                                    .py_1()
                                    .flex_none()
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .text_xs()
                                    .cursor_pointer()
                                    .hover(|d| d.bg(hover_bg))
                                    .child(gles_icon(
                                        if closed {
                                            GlesIcon::ChevronRight
                                        } else {
                                            GlesIcon::ChevronDown
                                        },
                                        12.,
                                    ))
                                    .child(gles_icon(
                                        if closed {
                                            GlesIcon::Folder
                                        } else {
                                            GlesIcon::FolderOpen
                                        },
                                        13.,
                                    ))
                                    .child(part.to_string())
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if !this.collapsed_git.remove(&key) {
                                            this.collapsed_git.insert(key.clone());
                                        }
                                        cx.notify();
                                    }))
                                    .into_any_element(),
                            );
                        }
                        if closed {
                            continue 'files;
                        }
                    }
                }
                rows.push(
                    render_change_row(
                        (group, i, self.scm_tree),
                        c,
                        &repo_root,
                        p,
                        group == "scm-staged",
                        group == "scm-unstaged",
                        cx,
                    )
                    .into_any_element(),
                );
            }
            rows
        };
        let conflicted_rows = tree("scm-conf", &self.git_status.conflicted);
        let staged_rows = tree("scm-staged", &self.git_status.staged);
        let unstaged_rows = tree("scm-unstaged", &self.git_status.unstaged);

        let action_icon_btn =
            |id: &'static str, icon: GlesIcon, _tip: &'static str, active: bool| {
                div()
                    .id(id)
                    .w(px(22.0))
                    .h(px(22.0))
                    .rounded(px(4.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .text_color(if active { accent } else { muted })
                    .hover(|s| s.bg(hover_bg).text_color(text))
                    .child(gles_icon(icon, 13.5))
            };

        let root_for_open_file = repo_root.clone();
        let _ = root_for_open_file;
        let graph_colors = [
            accent,
            to_hsla(p.added),
            to_hsla(p.modified),
            to_hsla(p.deleted),
        ];

        div()
            .size_full()
            .flex()
            .flex_col()
            .relative()
            // 1. 顶部操作栏：分支 + 快捷 Git 动作图标
            .child(
                div()
                    .px_2p5()
                    .py_1p5()
                    .border_b_1()
                    .border_color(border)
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_1()
                    .child(
                        div()
                            .id("scm-branch-btn")
                            .px_2()
                            .py_0p5()
                            .rounded(px(4.0))
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .gap_1()
                            .text_xs()
                            .text_color(accent)
                            .hover(|s| s.bg(hover_bg))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.show_branches(window, cx);
                            }))
                            .child(gles_icon(GlesIcon::GitBranch, 13.0))
                            .child(
                                div()
                                    .max_w(px(110.0))
                                    .overflow_hidden()
                                    .child(branch_name.clone()),
                            )
                            .child(gles_icon(GlesIcon::ChevronDown, 11.0)),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_0p5()
                            .child(
                                action_icon_btn("scm-layout", if self.scm_tree {GlesIcon::Files} else {GlesIcon::Folder}, "切换列表/树视图", false)
                                    .on_click(cx.listener(|this, _, _, cx| {this.scm_tree = !this.scm_tree; cx.notify();})),
                            )
                            .child(
                                action_icon_btn("scm-pull", GlesIcon::CloudDownload, "拉取", false)
                                    .on_click(cx.listener(|this, _, _w, cx| {
                                        this.run_git_pull(cx);
                                    })),
                            )
                            .child(
                                action_icon_btn("scm-push", GlesIcon::CloudUpload, "推送", false)
                                    .on_click(cx.listener(|this, _, _w, cx| {
                                        this.run_git_push(cx);
                                    })),
                            )
                            .child(
                                action_icon_btn("scm-stash-new", GlesIcon::Archive, "储藏更改", false)
                                    .on_click(cx.listener(|this, _, _w, cx| {
                                        this.run_git_stash_save(cx);
                                    })),
                            )
                            .child(
                                action_icon_btn("scm-refresh", GlesIcon::Refresh, "刷新", false)
                                    .on_click(cx.listener(|this, _, _w, cx| {
                                        this.refresh_git_status();
                                        cx.notify();
                                    })),
                            ),
                    ),
            )
            // 2. 提交信息输入与 VS Code 风格拆分提交按钮
            .child(
                div()
                    .p_2p5()
                    .border_b_1()
                    .border_color(border)
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(gpui_component::input::Textarea::new(&self.commit_input))
                    .child(
                        div()
                            .relative()
                            .flex()
                            .items_center()
                            .w_full()
                            .child(
                                div()
                                    .id("scm-commit-btn")
                                    .flex_1()
                                    .h(px(28.0))
                                    .rounded_l(px(5.0))
                                    .bg(accent)
                                    .text_color(accent_text)
                                    .text_xs()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .gap_1p5()
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.commit_menu_open = false;
                                        this.run_git_commit(window, cx);
                                    }))
                                    .child(gles_icon(GlesIcon::Check, 13.0))
                                    .child(if staged_count > 0 {
                                        format!("提交 ({staged_count})")
                                    } else {
                                        "提交".to_string()
                                    }),
                            )
                            .child(
                                div()
                                    .id("scm-commit-dropdown")
                                    .w(px(26.0))
                                    .h(px(28.0))
                                    .rounded_r(px(5.0))
                                    .border_l_1()
                                    .border_color(to_hsla_alpha(p.paper, 0.25))
                                    .bg(accent)
                                    .text_color(accent_text)
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _w, cx| {
                                        this.commit_menu_open = !this.commit_menu_open;
                                        cx.notify();
                                    }))
                                    .child(gles_icon(GlesIcon::ChevronDown, 12.0)),
                            ),
                    )
                    .when(self.commit_menu_open, |d| {
                        d.child(
                            div()
                                .p_1()
                                .rounded(px(6.0))
                                .bg(bg)
                                .border_1()
                                .border_color(border)
                                .flex()
                                .flex_col()
                                .gap_0p5()
                                .text_xs()
                                .child(
                                    div()
                                        .id("scm-act-commit")
                                        .px_2()
                                        .py_1()
                                        .rounded(px(4.0))
                                        .cursor_pointer()
                                        .hover(|s| s.bg(hover_bg))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.commit_menu_open = false;
                                            this.run_git_commit(window, cx);
                                        }))
                                        .child("提交"),
                                )
                                .child(
                                    div()
                                        .id("scm-act-commit-push")
                                        .px_2()
                                        .py_1()
                                        .rounded(px(4.0))
                                        .cursor_pointer()
                                        .hover(|s| s.bg(hover_bg))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.commit_menu_open = false;
                                            this.run_git_commit_and_push(window, cx);
                                        }))
                                        .child("提交并推送"),
                                )
                                .child(
                                    div()
                                        .id("scm-act-commit-sync")
                                        .px_2()
                                        .py_1()
                                        .rounded(px(4.0))
                                        .cursor_pointer()
                                        .hover(|s| s.bg(hover_bg))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.commit_menu_open = false;
                                            this.run_git_commit_and_sync(window, cx);
                                        }))
                                        .child("提交并同步"),
                                )
                                .child(
                                    div()
                                        .id("scm-act-commit-amend")
                                        .px_2()
                                        .py_1()
                                        .rounded(px(4.0))
                                        .cursor_pointer()
                                        .hover(|s| s.bg(hover_bg))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.commit_menu_open = false;
                                            this.run_git_commit_amend(window, cx);
                                        }))
                                        .child("修改上次提交"),
                                ),
                        )
                    })
                    .when(has_sync, |d| {
                        d.child(
                            div()
                                .id("scm-sync-btn")
                                .w_full()
                                .h(px(26.0))
                                .rounded(px(5.0))
                                .border_1()
                                .border_color(accent)
                                .bg(bg)
                                .text_color(accent)
                                .text_xs()
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .flex()
                                .items_center()
                                .justify_center()
                                .gap_1p5()
                                .cursor_pointer()
                                .hover(|s| s.bg(hover_bg))
                                .on_click(cx.listener(|this, _, _w, cx| {
                                    this.run_git_sync(cx);
                                }))
                                .child(gles_icon(GlesIcon::Sync, 13.0))
                                .child(format!("同步更改 {behind}↓ {ahead}↑")),
                        )
                    }),
            )
            .child(self.render_scm_split(
                div().flex().flex_col().flex_none()
                    // 冲突合并区
                    .when(conflicted_count > 0, |d| {
                        d.child(
                            div()
                                .border_b_1()
                                .border_color(border)
                                .py_1()
                                .flex()
                                .flex_col()
                                .child(
                                    div()
                                        .px_2p5()
                                        .py_1()
                                        .flex()
                                        .items_center()
                                        .gap_1p5()
                                        .text_xs()
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(danger)
                                        .child(gles_icon(GlesIcon::AlertCircle, 13.0))
                                        .child(format!("合并冲突 ({conflicted_count})")),
                                )
                                .children(conflicted_rows),
                        )
                    })
                    // 暂存的更改
                    .when(staged_count > 0, |d| {
                        d.child(
                            div()
                                .border_b_1()
                                .border_color(border)
                                .py_1()
                                .flex()
                                .flex_col()
                                .child(
                                    div()
                                        .id("scm-hdr-staged")
                                        .px_2p5()
                                        .py_1()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .cursor_pointer()
                                        .hover(|s| s.bg(hover_bg))
                                        .on_click(cx.listener(|this, _, _w, cx| {
                                            this.scm_staged_expanded = !this.scm_staged_expanded;
                                            cx.notify();
                                        }))
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap_1()
                                                .text_xs()
                                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                                .text_color(text)
                                                .child(div().text_color(muted).child(gles_icon(
                                                    if self.scm_staged_expanded {
                                                        GlesIcon::ChevronDown
                                                    } else {
                                                        GlesIcon::ChevronRight
                                                    },
                                                    12.0,
                                                )))
                                                .child(format!("暂存的更改 ({staged_count})")),
                                        )
                                        .child(
                                            div()
                                                .id("scm-unstage-all-btn")
                                                .w(px(20.0))
                                                .h(px(20.0))
                                                .rounded(px(4.0))
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .text_color(muted)
                                                .hover(|s| s.bg(bg).text_color(text))
                                                .on_click(cx.listener(|this, _, _w, cx| {
                                                    this.run_git_unstage_all(cx);
                                                    cx.stop_propagation();
                                                }))
                                                .child(gles_icon(GlesIcon::Minus, 12.0)),
                                        ),
                                )
                                .when(self.scm_staged_expanded, |list| {
                                    list.children(staged_rows)
                                }),
                        )
                    })
                    // 工作区更改
                    .child(
                        div()
                            .border_b_1()
                            .border_color(border)
                            .py_1()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .id("scm-hdr-changes")
                                    .px_2p5()
                                    .py_1()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .cursor_pointer()
                                    .hover(|s| s.bg(hover_bg))
                                    .on_click(cx.listener(|this, _, _w, cx| {
                                        this.scm_changes_expanded = !this.scm_changes_expanded;
                                        cx.notify();
                                    }))
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_1()
                                            .text_xs()
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .text_color(text)
                                            .child(div().text_color(muted).child(gles_icon(
                                                if self.scm_changes_expanded {
                                                    GlesIcon::ChevronDown
                                                } else {
                                                    GlesIcon::ChevronRight
                                                },
                                                12.0,
                                            )))
                                            .child(format!("更改 ({unstaged_count})")),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_0p5()
                                            .when(unstaged_count > 0, |btns| {
                                                btns.child(
                                                    div()
                                                        .id("scm-discard-all-btn")
                                                        .w(px(20.0))
                                                        .h(px(20.0))
                                                        .rounded(px(4.0))
                                                        .flex()
                                                        .items_center()
                                                        .justify_center()
                                                        .text_color(muted)
                                                        .hover(|s| s.bg(bg).text_color(danger))
                                                        .on_click(cx.listener(|this, _, _w, cx| {
                                                            this.run_git_discard_all(cx);
                                                            cx.stop_propagation();
                                                        }))
                                                        .child(gles_icon(GlesIcon::Undo, 12.0)),
                                                )
                                                .child(
                                                    div()
                                                        .id("scm-stage-all-btn")
                                                        .w(px(20.0))
                                                        .h(px(20.0))
                                                        .rounded(px(4.0))
                                                        .flex()
                                                        .items_center()
                                                        .justify_center()
                                                        .text_color(muted)
                                                        .hover(|s| s.bg(bg).text_color(text))
                                                        .on_click(cx.listener(|this, _, _w, cx| {
                                                            this.run_git_stage_all(cx);
                                                            cx.stop_propagation();
                                                        }))
                                                        .child(gles_icon(GlesIcon::Plus, 12.0)),
                                                )
                                            }),
                                    ),
                            )
                            .when(self.scm_changes_expanded, |list| {
                                list.when(unstaged_count == 0, |empty| {
                                    empty.child(
                                        div()
                                            .px_4()
                                            .py_2()
                                            .text_xs()
                                            .text_color(muted)
                                            .child("工作区干净，没有未提交的更改。"),
                                    )
                                })
                                .children(unstaged_rows)
                            }),
                    )
                    // 储藏 (Stashes)
                    .when(stash_count > 0, |d| d.child(
                        div()
                            .border_b_1()
                            .border_color(border)
                            .py_1()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .id("scm-hdr-stashes")
                                    .px_2p5()
                                    .py_1()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .cursor_pointer()
                                    .hover(|s| s.bg(hover_bg))
                                    .on_click(cx.listener(|this, _, _w, cx| {
                                        this.scm_stashes_expanded = !this.scm_stashes_expanded;
                                        cx.notify();
                                    }))
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_1()
                                            .text_xs()
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .text_color(text)
                                            .child(div().text_color(muted).child(gles_icon(
                                                if self.scm_stashes_expanded {
                                                    GlesIcon::ChevronDown
                                                } else {
                                                    GlesIcon::ChevronRight
                                                },
                                                12.0,
                                            )))
                                            .child(format!("储藏 ({stash_count})")),
                                    ),
                            )
                            .when(self.scm_stashes_expanded, |list| {
                                list.when(stash_count == 0, |empty| {
                                    empty.child(
                                        div()
                                            .px_4()
                                            .py_1p5()
                                            .text_xs()
                                            .text_color(muted)
                                            .child("暂无储藏记录"),
                                    )
                                })
                                .children(self.git_status.stashes.iter().enumerate().map(|(i, st)| {
                                    let idx = st.index;
                                    div()
                                        .px_2p5()
                                        .py_1()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .gap_1()
                                        .text_xs()
                                        .hover(|s| s.bg(hover_bg))
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w(px(0.0))
                                                .flex()
                                                .items_center()
                                                .gap_1p5()
                                                .child(div().text_color(accent).child(gles_icon(GlesIcon::Archive, 12.0)))
                                                .child(
                                                    div()
                                                        .overflow_hidden()
                                                        .text_color(text)
                                                        .child(st.message.clone()),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap_0p5()
                                                .child(
                                                    div()
                                                        .id(("stash-pop", i))
                                                        .w(px(20.0))
                                                        .h(px(20.0))
                                                        .rounded(px(4.0))
                                                        .flex()
                                                        .items_center()
                                                        .justify_center()
                                                        .text_color(muted)
                                                        .cursor_pointer()
                                                        .hover(|s| s.bg(bg).text_color(accent))
                                                        .on_click(cx.listener(move |this, _, _w, cx| {
                                                            this.run_git_stash_pop(idx, cx);
                                                        }))
                                                        .child(gles_icon(GlesIcon::Undo, 11.5)),
                                                )
                                                .child(
                                                    div()
                                                        .id(("stash-drop", i))
                                                        .w(px(20.0))
                                                        .h(px(20.0))
                                                        .rounded(px(4.0))
                                                        .flex()
                                                        .items_center()
                                                        .justify_center()
                                                        .text_color(muted)
                                                        .cursor_pointer()
                                                        .hover(|s| s.bg(bg).text_color(danger))
                                                        .on_click(cx.listener(move |this, _, _w, cx| {
                                                            this.pending_discard = Some(DiscardTarget::Stash(idx));
                                                            cx.notify();
                                                        }))
                                                        .child(gles_icon(GlesIcon::Trash, 11.5)),
                                                ),
                                        )
                                }))
                            }),
                    )),
                div()
                    .py_1()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .id("scm-hdr-graph").flex_none()
                            .px_2p5()
                            .py_1()
                            .flex()
                            .items_center()
                            .justify_between()
                            .cursor_pointer()
                            .hover(|s| s.bg(hover_bg))
                            .on_click(cx.listener(|this, _, _w, cx| {
                                this.show_commit_history = !this.show_commit_history;
                                cx.notify();
                            }))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .text_xs()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(text)
                                    .child(div().text_color(muted).child(gles_icon(
                                        if self.show_commit_history {
                                            GlesIcon::ChevronDown
                                        } else {
                                            GlesIcon::ChevronRight
                                        },
                                        12.0,
                                    )))
                                    .child("源代码管理图"),
                            ).child(div().text_xs().text_color(muted).child(format!("{branch_name} · {commit_count}"))
                            ),
                    )
                    .when(self.show_commit_history, |list| {
                        let mut lanes = Vec::new();
                        list.child(div().id("history-scroll").flex_1().min_h_0().overflow_y_scroll().children(self.git_status.commits.iter().enumerate().map(|(i, c)| {
                            let is_expanded = self.expanded_commit_hash.as_deref() == Some(c.hash.as_str());
                            let graph = GraphRow::next(&mut lanes, &c.hash, &c.parents);
                            let width = graph.width();
                            let hash = c.hash.clone();
                            let hash_files = c.hash.clone();
                            let refs = c.refs.clone();
                            div().relative().flex_none()
                                .flex()
                                .flex_col()
                                .child(
                                    div()
                                        .id(("scm-commit-row", i)).pr_2().pl(px(width))
                                        .py_1()
                                        .flex()
                                        .h(px(28.)).items_center()
                                        .gap_2()
                                        .cursor_pointer()
                                        .bg(if is_expanded { to_hsla(p.selected) } else { gpui::transparent_black() })
                                        .hover(|s| s.bg(hover_bg))
                                        .on_click(cx.listener(move |this, _, _w, cx| {
                                            this.toggle_commit_expand(&hash, cx);
                                        }))
                                        .child(div().flex_1().min_w_0().truncate().text_sm().text_color(text).child(c.summary.clone()))
                                        .when_some(refs.first(), |d, name| d.child(
                                            div().max_w(px(92.)).truncate().px_1().rounded_sm().bg(to_hsla_alpha(p.accent, 0.16))
                                                .text_xs().text_color(accent).child(name.clone())
                                        ))
                                        .child(div().max_w(px(92.)).truncate().text_xs().text_color(muted).child(c.author.clone())),
                                )
                                .when(is_expanded, |col| {
                                    col.child(
                                        div()
                                            .pl(px(width))
                                            .pr_2()
                                            .py_1()
                                            .bg(bg)
                                            .border_y_1()
                                            .border_color(border)
                                            .flex()
                                            .flex_col()
                                            .gap_0p5()
                                            .child(div().text_color(muted).text_xs().child(format!("{} · {} · {}", c.short_hash, c.author, c.relative_date)))
                                            .children(refs.into_iter().map(|name| div().text_color(accent).text_xs().child(name)))
                                            .children(self.expanded_commit_files.iter().enumerate().map(|(fi, cf)| {
                                                let h_open = hash_files.clone();
                                                let rel_open = cf.rel_path.clone();
                                                let (fname, _) = split_rel_path(&cf.rel_path);
                                                div()
                                                    .id(("scm-cfile", i * 1000 + fi))
                                                    .px_2()
                                                    .py_0p5()
                                                    .rounded(px(4.0))
                                                    .flex()
                                                    .items_center()
                                                    .justify_between()
                                                    .text_xs()
                                                    .cursor_pointer()
                                                    .hover(|s| s.bg(hover_bg))
                                                    .on_click(cx.listener(move |this, _, _w, cx| {
                                                        this.open_commit_diff_tab(&h_open, &rel_open, cx);
                                                    }))
                                                    .child(
                                                        div()
                                                            .flex()
                                                            .items_center()
                                                            .gap_1p5()
                                                            .min_w(px(0.0))
                                                            .child(div().text_color(muted).child(gles_icon(GlesIcon::File, 12.0)))
                                                            .child(div().text_color(text).overflow_hidden().child(fname)),
                                                    )
                                                    .child(
                                                        div()
                                                            .font_weight(gpui::FontWeight::BOLD)
                                                            .text_color(change_color(p, &cf.kind))
                                                            .child(cf.kind.badge()),
                                                    )
                                            })),
                                    )
                                }).child(graph.paint(graph_colors))
                        })).when(self.git_status.more_commits,|d|d.child(
                            div().id("more-history").flex_none().p_2().text_xs().text_color(accent).cursor_pointer()
                            .child(if self.loading_history{"加载中…"}else{"加载更早的提交"})
                            .on_click(cx.listener(|this,_,_,cx|this.load_history(cx))))))
                    }),
                cx,
            ))
            .into_any_element()
    }

    pub(crate) fn render_discard_prompt(
        &self,
        target: &DiscardTarget,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let p = &self.palette;
        let message = match target {
            DiscardTarget::All => "放弃所有未暂存的更改并删除未跟踪的文件和目录？".to_string(),
            DiscardTarget::File(path, true) => format!("永久删除未跟踪的 {path}？"),
            DiscardTarget::File(path, false) => format!("放弃 {path} 的未暂存更改？"),
            DiscardTarget::Stash(index) => format!("删除储藏 stash@{{{index}}}？"),
        };
        div()
            .absolute()
            .inset_0()
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .bg(gpui::black().opacity(0.38))
            .child(
                div()
                    .w(px(420.))
                    .p_4()
                    .rounded_md()
                    .shadow_lg()
                    .bg(to_hsla(p.rail))
                    .text_color(to_hsla(p.text))
                    .flex()
                    .flex_col()
                    .gap_3()
                    .text_sm()
                    .child(message)
                    .child(
                        div()
                            .text_color(to_hsla(p.text_muted))
                            .child("此操作无法撤销。"),
                    )
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .gap_2()
                            .child(
                                div()
                                    .id("cancel-discard")
                                    .px_3()
                                    .py_1()
                                    .rounded_sm()
                                    .bg(to_hsla(p.surface_hover))
                                    .cursor_pointer()
                                    .child("取消")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.pending_discard = None;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                div()
                                    .id("confirm-discard")
                                    .px_3()
                                    .py_1()
                                    .rounded_sm()
                                    .bg(to_hsla(p.danger))
                                    .text_color(gpui::white())
                                    .cursor_pointer()
                                    .child("确认放弃")
                                    .on_click(
                                        cx.listener(|this, _, _, cx| this.confirm_discard(cx)),
                                    ),
                            ),
                    ),
            )
    }

    pub(crate) fn render_branch_picker(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = &self.palette;
        let query = self.new_branch_input.read(cx).value().trim().to_lowercase();
        let hover = to_hsla(p.surface_hover);
        let muted = to_hsla(p.text_muted);
        let merging = self.branch_merge;
        div()
            .absolute()
            .inset_0()
            .occlude()
            .flex()
            .items_start()
            .justify_center()
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.branch_picker_open = false;
                    cx.notify();
                }),
            )
            .child(
                div()
                    .id("branch-picker")
                    .relative()
                    .mt(px(35.))
                    .w(px(580.))
                    .max_w_full()
                    .h_auto()
                    .p_2()
                    .bg(to_hsla(p.rail))
                    .rounded_md()
                    .shadow_lg()
                    .border_1()
                    .border_color(to_hsla(p.line))
                    .flex()
                    .flex_col()
                    .gap_1()
                    .text_sm()
                    .text_color(to_hsla(p.text))
                    .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(Input::new(&self.new_branch_input))
                    .child(
                        div()
                            .id("branch-mode")
                            .flex()
                            .items_center()
                            .gap_2()
                            .px_2()
                            .h(px(26.))
                            .cursor_pointer()
                            .hover(move |s| s.bg(hover))
                            .child(gles_icon(GlesIcon::GitMerge, 15.))
                            .child(if merging {
                                "返回分支切换"
                            } else {
                                "合并分支…"
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.branch_merge = !this.branch_merge;
                                cx.notify();
                            })),
                    )
                    .when(!merging, |d| {
                        d.child(
                            div()
                                .id("branch-create")
                                .flex()
                                .items_center()
                                .gap_2()
                                .px_2()
                                .h(px(26.))
                                .cursor_pointer()
                                .hover(move |s| s.bg(hover))
                                .child(gles_icon(GlesIcon::Plus, 15.))
                                .child(format!(
                                    "创建新分支… {}",
                                    self.new_branch_input.read(cx).value()
                                ))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.run_git_create_branch(window, cx)
                                })),
                        )
                    })
                    .child(
                        div()
                            .border_t_1()
                            .border_color(to_hsla(p.line))
                            .px_2()
                            .text_xs()
                            .text_color(muted)
                            .child(if merging {
                                format!("选择要合并到 {} 的分支", self.git_status.branch)
                            } else {
                                "签出分支".to_owned()
                            }),
                    )
                    .child(
                        div()
                            .id("branch-list")
                            .max_h(px(288.))
                            .overflow_y_scroll()
                            .children(
                                self.git_status
                                    .branches
                                    .iter()
                                    .filter(|b| {
                                        (!merging || !b.is_current)
                                            && b.name.to_lowercase().contains(&query)
                                    })
                                    .enumerate()
                                    .map(|(i, b)| {
                                        let name = b.name.clone();
                                        div()
                                            .id(("branch", i))
                                            .flex()
                                            .items_center()
                                            .h(px(26.))
                                            .px_2()
                                            .gap_2()
                                            .cursor_pointer()
                                            .hover(move |s| s.bg(hover))
                                            .child(gles_icon(
                                                if b.is_current {
                                                    GlesIcon::Check
                                                } else {
                                                    GlesIcon::GitBranch
                                                },
                                                14.,
                                            ))
                                            .child(name.clone())
                                            .child(
                                                div()
                                                    .text_color(muted)
                                                    .text_xs()
                                                    .child(b.upstream.clone().unwrap_or_default()),
                                            )
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.select_branch(&name, cx)
                                            }))
                                    }),
                            ),
                    )
                    .with_animation(
                        "branch-enter",
                        gpui::Animation::new(std::time::Duration::from_millis(100)),
                        |d, t| d.opacity(t),
                    ),
            )
    }
}

fn render_change_row(
    id: (&'static str, usize, bool),
    change: &FileChange,
    repo_root: &Path,
    palette: &gles_core::theme::GlesPalette,
    is_staged: bool,
    allow_discard: bool,
    cx: &mut Context<GlesWorkbench>,
) -> impl IntoElement + use<> {
    let text = to_hsla(palette.text);
    let muted = to_hsla(palette.text_muted);
    let hover_bg = to_hsla(palette.surface_hover);
    let bg = to_hsla(palette.paper);
    let danger = to_hsla(palette.danger);

    let rel_diff = change.rel_path.clone();
    let rel_open = change.rel_path.clone();
    let rel_toggle = change.rel_path.clone();
    let rel_discard = change.rel_path.clone();
    let is_untracked = change.kind == ChangeKind::Untracked;

    let root_open = repo_root.to_path_buf();
    let root_toggle = repo_root.to_path_buf();

    let (file_name, directory) = split_rel_path(&change.rel_path);
    let badge_color = change_color(palette, &change.kind);
    let row_idx = id.1;

    div()
        .id((id.0, id.1))
        .group("change-row")
        .flex_none()
        .pr_2()
        .pl(px(if id.2 {
            10. + 13. * change.rel_path.matches('/').count() as f32
        } else {
            20.
        }))
        .h(px(22.))
        .cursor_pointer()
        .hover(|s| s.bg(hover_bg))
        .flex()
        .items_center()
        .justify_between()
        .gap_1()
        .text_xs()
        .on_click(cx.listener(move |this, _, _w, cx| {
            this.open_diff_tab(&rel_diff, is_staged, cx);
        }))
        .child(
            div()
                .flex_1()
                .min_w(px(0.0))
                .flex()
                .items_center()
                .gap_1p5()
                .overflow_hidden()
                .child(
                    div()
                        .text_color(muted)
                        .child(gles_icon(GlesIcon::File, 12.5)),
                )
                .child(div().text_color(badge_color).truncate().child(file_name))
                .when(!id.2, |d| {
                    d.child(div().text_color(muted).truncate().child(directory))
                }),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap_0p5()
                .invisible()
                .group_hover("change-row", |s| s.visible())
                .child(
                    div()
                        .id((if is_staged { "scm-open-s" } else { "scm-open-u" }, row_idx))
                        .w(px(18.0))
                        .h(px(18.0))
                        .rounded(px(3.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_color(muted)
                        .hover(|s| s.bg(bg).text_color(text))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            let full = root_open.join(&rel_open);
                            this.open_file_path(&full, window, cx);
                            cx.stop_propagation();
                        }))
                        .child(gles_icon(GlesIcon::ExternalLink, 11.0)),
                )
                .when(allow_discard, |btns| {
                    btns.child(
                        div()
                            .id(("scm-discard-one", row_idx))
                            .w(px(18.0))
                            .h(px(18.0))
                            .rounded(px(3.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_color(muted)
                            .hover(|s| s.bg(bg).text_color(danger))
                            .on_click(cx.listener(move |this, _, _w, cx| {
                                this.pending_discard =
                                    Some(DiscardTarget::File(rel_discard.clone(), is_untracked));
                                cx.notify();
                                cx.stop_propagation();
                            }))
                            .child(gles_icon(GlesIcon::Undo, 11.0)),
                    )
                })
                .child(
                    div()
                        .id((if is_staged { "scm-unstage-one" } else { "scm-stage-one" }, row_idx))
                        .w(px(18.0))
                        .h(px(18.0))
                        .rounded(px(3.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_color(muted)
                        .hover(|s| s.bg(bg).text_color(text))
                        .on_click(cx.listener(move |this, _, _w, cx| {
                            let result = if is_staged {
                                gles_git::unstage_file(&root_toggle, &rel_toggle)
                            } else {
                                gles_git::stage_file(&root_toggle, &rel_toggle)
                            };
                            if let Err(err) = result {
                                this.set_error_toast(format!("更新暂存区失败：{err}"), cx);
                            }
                            this.refresh_git_status();
                            cx.notify();
                            cx.stop_propagation();
                        }))
                        .child(gles_icon(
                            if is_staged {
                                GlesIcon::Minus
                            } else {
                                GlesIcon::Plus
                            },
                            11.5,
                        )),
                ),
        )
        .child(
            div()
                .w(px(14.0))
                .text_right()
                .font_weight(gpui::FontWeight::BOLD)
                .text_color(badge_color)
                .child(change.kind.badge()),
        )
}

#[derive(Default)]
struct GraphRow {
    lane: usize,
    // 上方轨道到下方轨道，标记与本次提交相连的边。
    edges: Vec<(usize, usize, bool)>,
}
impl GraphRow {
    fn next(lanes: &mut Vec<String>, hash: &str, parents: &[String]) -> Self {
        let lane = lanes.iter().position(|h| h == hash).unwrap_or(lanes.len());
        let before = lanes.clone();
        if lane < lanes.len() {
            lanes.remove(lane);
        }
        for parent in parents.iter().rev() {
            if !lanes.contains(parent) {
                lanes.insert(lane, parent.clone());
            }
        }
        let mut edges = Vec::new();
        for (i, h) in before.iter().enumerate() {
            if i != lane
                && let Some(j) = lanes.iter().position(|n| n == h)
            {
                edges.push((i, j, false));
            }
        }
        for parent in parents {
            if let Some(j) = lanes.iter().position(|h| h == parent) {
                edges.push((lane, j, true));
            }
        }
        Self { lane, edges }
    }
    fn width(&self) -> f32 {
        24. + self
            .edges
            .iter()
            .map(|(i, j, _)| (*i).max(*j))
            .fold(self.lane, usize::max) as f32
            * 11.
    }
    fn paint(self, colors: [gpui::Hsla; 4]) -> impl IntoElement {
        use gpui::{PathBuilder, canvas, point};
        let width = self.width();
        div()
            .absolute()
            .left_0()
            .top_0()
            .bottom_0()
            .w(px(width))
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, window, _| {
                        let x = |i: usize| bounds.left() + px(11. + 11. * i as f32);
                        let mid = bounds.top() + px(14.);
                        for (i, j, from_node) in self.edges {
                            let mut path = PathBuilder::stroke(px(1.6));
                            path.move_to(point(x(i), if from_node { mid } else { bounds.top() }));
                            path.line_to(point(x(i), mid));
                            path.line_to(point(x(j), (mid + px(14.)).min(bounds.bottom())));
                            path.line_to(point(x(j), bounds.bottom()));
                            if let Ok(path) = path.build() {
                                window.paint_path(path, colors[j % 4]);
                            }
                        }
                        let mut line = PathBuilder::stroke(px(1.6));
                        line.move_to(point(x(self.lane), bounds.top()));
                        line.line_to(point(x(self.lane), mid));
                        if let Ok(path) = line.build() {
                            window.paint_path(path, colors[self.lane % 4]);
                        }
                    },
                )
                .size_full(),
            )
            .child(
                div()
                    .absolute()
                    .top(px(10.))
                    .left(px(7. + 11. * self.lane as f32))
                    .size(px(8.))
                    .rounded_full()
                    .bg(colors[self.lane % 4]),
            )
    }
}

#[test]
fn graph_rejoins_shared_parent() {
    let mut lanes = vec![];
    GraphRow::next(&mut lanes, "merge", &["main".into(), "side".into()]);
    assert_eq!(lanes, ["main", "side"]);
    let side = GraphRow::next(&mut lanes, "side", &["base".into()]);
    assert_eq!(side.lane, 1);
    let main = GraphRow::next(&mut lanes, "main", &["base".into()]);
    assert_eq!(lanes, ["base"]);
    assert!(main.edges.contains(&(1, 0, false)));
    assert!(main.edges.contains(&(0, 0, true)));
    GraphRow::next(&mut lanes, "base", &[]);
    assert!(lanes.is_empty());
}
