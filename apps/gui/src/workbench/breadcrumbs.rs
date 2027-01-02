use std::fs;
use std::path::{Path, PathBuf};

use gpui::prelude::*;
use gpui::{Context, MouseButton, Window, div, px};

use super::{GlesWorkbench, OpenTabKind};
use crate::icons::{GlesIcon, gles_icon};
use crate::theme::to_hsla;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct BreadcrumbSegment {
    pub label: String,
    /// 点击该段后弹出的目录路径（对文件段为其所在父目录，便于切换同级文件）。
    pub browse_dir: PathBuf,
    pub is_file: bool,
}

#[derive(Debug, Clone)]
pub(super) struct BreadcrumbDropdown {
    pub segment_idx: usize,
    pub dir: PathBuf,
    pub entries: Vec<(bool, String, PathBuf)>,
}

/// 将文件路径拆分为相对工作区的面包屑段（工作区外文件保留父目录与文件名）。
pub(super) fn build_breadcrumb_segments(
    workspace_root: Option<&Path>,
    file_path: &Path,
) -> Vec<BreadcrumbSegment> {
    let mut out = Vec::new();
    if let Some(root) = workspace_root
        && let Ok(rel) = file_path.strip_prefix(root)
    {
        let mut acc = root.to_path_buf();
        let parts: Vec<_> = rel.components().collect();
        for (i, comp) in parts.iter().enumerate() {
            let label = comp.as_os_str().to_string_lossy().into_owned();
            let is_file = i + 1 == parts.len();
            if is_file {
                let browse_dir = file_path.parent().unwrap_or(root).to_path_buf();
                out.push(BreadcrumbSegment {
                    label,
                    browse_dir,
                    is_file: true,
                });
            } else {
                acc.push(comp.as_os_str());
                out.push(BreadcrumbSegment {
                    label,
                    browse_dir: acc.clone(),
                    is_file: false,
                });
            }
        }
        return out;
    }

    if let Some(parent) = file_path.parent()
        && let Some(parent_name) = parent.file_name().and_then(|s| s.to_str())
    {
        out.push(BreadcrumbSegment {
            label: parent_name.to_string(),
            browse_dir: parent.to_path_buf(),
            is_file: false,
        });
    }
    let name = file_path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("未命名")
        .to_string();
    out.push(BreadcrumbSegment {
        label: name,
        browse_dir: file_path.parent().unwrap_or(file_path).to_path_buf(),
        is_file: true,
    });
    out
}

pub(super) fn read_dir_entries(dir: &Path) -> Vec<(bool, String, PathBuf)> {
    let Ok(read) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut entries = Vec::new();
    for entry in read.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name == ".git" {
            continue;
        }
        let path = entry.path();
        let is_dir = path.is_dir();
        entries.push((is_dir, name, path));
    }
    entries.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then_with(|| a.1.to_ascii_lowercase().cmp(&b.1.to_ascii_lowercase()))
    });
    entries.truncate(120);
    entries
}

impl GlesWorkbench {
    pub(super) fn toggle_breadcrumb_dropdown(
        &mut self,
        segment_idx: usize,
        dir: PathBuf,
        cx: &mut Context<Self>,
    ) {
        if self
            .breadcrumb_dropdown
            .as_ref()
            .is_some_and(|d| d.segment_idx == segment_idx && d.dir == dir)
        {
            self.breadcrumb_dropdown = None;
        } else {
            let entries = read_dir_entries(&dir);
            self.breadcrumb_dropdown = Some(BreadcrumbDropdown {
                segment_idx,
                dir,
                entries,
            });
        }
        cx.notify();
    }

    pub(super) fn render_breadcrumbs(
        &self,
        active_idx: usize,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        let tab = self.tabs.get(active_idx)?;
        let path = match &tab.kind {
            OpenTabKind::Code { doc, .. } => doc.path.clone()?,
            OpenTabKind::Diff { rel_path, .. } | OpenTabKind::CommitDiff { rel_path, .. } => {
                self.workspace_root.as_ref()?.join(rel_path)
            }
            OpenTabKind::Settings => return None,
        };
        let segments = build_breadcrumb_segments(self.workspace_root.as_deref(), &path);
        if segments.is_empty() {
            return None;
        }

        let p = &self.palette;
        let bg = to_hsla(p.paper);
        let rail = to_hsla(p.rail);
        let border = to_hsla(p.line);
        let text = to_hsla(p.text);
        let muted = to_hsla(p.text_muted);
        let accent = to_hsla(p.accent);
        let hover_bg = to_hsla(p.surface_hover);

        let open_seg = self.breadcrumb_dropdown.as_ref().map(|d| d.segment_idx);

        let bar = div()
            .h(px(24.0))
            .w_full()
            .px_3()
            .bg(bg)
            .border_b_1()
            .border_color(border)
            .flex()
            .items_center()
            .gap_1()
            .text_size(px(11.5))
            .relative()
            .children(segments.into_iter().enumerate().map(|(i, seg)| {
                let is_active = open_seg == Some(i);
                let dir_for_click = seg.browse_dir.clone();
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .when(i > 0, |d| {
                        d.child(div().text_color(muted).child(gles_icon(GlesIcon::ChevronRight, 11.0)))
                    })
                    .child(
                        div()
                            .id(("bc-seg", i))
                            .px_1p5()
                            .py_0p5()
                            .rounded(px(4.0))
                            .cursor_pointer()
                            .bg(if is_active { hover_bg } else { gpui::transparent_black() })
                            .text_color(if seg.is_file || is_active { text } else { muted })
                            .hover(move |s| s.bg(hover_bg).text_color(text))
                            .on_click(cx.listener(move |this, _, _w, cx| {
                                this.toggle_breadcrumb_dropdown(i, dir_for_click.clone(), cx);
                                cx.stop_propagation();
                            }))
                            .flex()
                            .items_center()
                            .gap_1()
                            .when(seg.is_file, |d| {
                                d.child(div().text_color(accent).child(gles_icon(GlesIcon::File, 11.5)))
                            })
                            .child(seg.label),
                    )
            }))
            .when_some(self.breadcrumb_dropdown.clone(), |d, drop| {
                let offset_x = (12.0 + drop.segment_idx as f32 * 64.0).min(420.0);
                d.child(
                    div()
                        .id("bc-dropdown")
                        .occlude()
                        .absolute()
                        .top(px(24.0))
                        .left(px(offset_x))
                        .w(px(250.0))
                        .max_h(px(300.0))
                        .overflow_y_scroll()
                        .p_1()
                        .rounded(px(7.0))
                        .bg(rail)
                        .border_1()
                        .border_color(accent)
                        .shadow_lg()
                        .flex()
                        .flex_col()
                        .gap_0p5()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .when(drop.entries.is_empty(), |el| {
                            el.child(div().px_2().py_1().text_xs().text_color(muted).child("空目录"))
                        })
                        .children(drop.entries.into_iter().enumerate().map(|(ei, (is_dir, name, entry_path))| {
                            let is_current = entry_path == path;
                            let seg_idx = drop.segment_idx;
                            div()
                                .id(("bc-entry", ei))
                                .px_2()
                                .py_1()
                                .rounded(px(4.0))
                                .cursor_pointer()
                                .bg(if is_current {
                                    to_hsla(p.selected)
                                } else {
                                    gpui::transparent_black()
                                })
                                .hover(move |s| s.bg(hover_bg))
                                .flex()
                                .items_center()
                                .gap_1p5()
                                .text_xs()
                                .text_color(if is_current { accent } else { text })
                                .on_click(cx.listener(move |this, _, window: &mut Window, cx| {
                                    if is_dir {
                                        let next_entries = read_dir_entries(&entry_path);
                                        this.breadcrumb_dropdown = Some(BreadcrumbDropdown {
                                            segment_idx: seg_idx,
                                            dir: entry_path.clone(),
                                            entries: next_entries,
                                        });
                                        cx.notify();
                                    } else {
                                        this.breadcrumb_dropdown = None;
                                        this.open_file_path(&entry_path, window, cx);
                                    }
                                }))
                                .child(div().text_color(if is_dir { accent } else { muted }).child(
                                    gles_icon(
                                        if is_dir { GlesIcon::Folder } else { GlesIcon::File },
                                        12.5,
                                    ),
                                ))
                                .child(div().truncate().child(name))
                        })),
                )
            });

        Some(bar.into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_workspace_relative_breadcrumb_segments() {
        let root = Path::new(r"D:\Proj");
        let file = Path::new(r"D:\Proj\apps\gui\src\theme.rs");
        let segs = build_breadcrumb_segments(Some(root), file);
        let labels: Vec<&str> = segs.iter().map(|s| s.label.as_str()).collect();
        assert_eq!(labels, vec!["apps", "gui", "src", "theme.rs"]);
        assert!(!segs[0].is_file);
        assert!(segs[3].is_file);
        assert_eq!(segs[3].browse_dir, Path::new(r"D:\Proj\apps\gui\src"));
    }
}
