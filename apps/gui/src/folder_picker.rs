use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

use chrono::{DateTime, Local};
use gles_core::theme::GlesPalette;
use gpui::prelude::*;
use gpui::{App, Context, Entity, FocusHandle, Focusable, KeyDownEvent, SharedString, Window, div, px};
use gpui_component::input::{Input, InputEvent, InputState};

use crate::icons::{GlesIcon, gles_icon};
use crate::theme::{to_hsla, to_hsla_alpha};
use crate::win32_util::{QuickPlace, is_hidden_entry, local_drives, quick_places};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PickMode {
    Folder,
    File,
}

#[derive(Debug, Clone)]
pub struct PickerEntry {
    pub name: String,
    pub path: PathBuf,
    pub is_dir: bool,
    pub modified: Option<String>,
    pub hidden: bool,
}

type ConfirmCallback = Arc<dyn Fn(PathBuf, &mut Window, &mut App) + Send + Sync>;
type CancelCallback = Arc<dyn Fn(&mut Window, &mut App) + Send + Sync>;

/// 纯 Rust GPUI 自绘目录/文件选择器（1:1 复刻并增强原 GlesCode 自绘目录选择器）。
pub struct FolderPickerView {
    mode: PickMode,
    title: String,
    confirm_label: String,
    palette: GlesPalette,
    focus_handle: FocusHandle,

    places: Vec<QuickPlace>,
    drives: Vec<QuickPlace>,

    current_dir: PathBuf,
    path_input: Entity<InputState>,
    filter_input: Entity<InputState>,
    new_folder_input: Entity<InputState>,

    path_err: Option<String>,
    read_err: Option<String>,
    show_hidden: bool,
    new_folder_open: bool,
    new_folder_err: Option<String>,

    all_entries: Vec<PickerEntry>,
    filtered_entries: Vec<PickerEntry>,
    selected_idx: Option<usize>,

    history: Vec<PathBuf>,
    hist_idx: usize,

    on_confirm: ConfirmCallback,
    on_cancel: CancelCallback,
}

impl FolderPickerView {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        mode: PickMode,
        title: impl Into<String>,
        confirm_label: impl Into<String>,
        default_path: Option<&Path>,
        palette: GlesPalette,
        on_confirm: impl Fn(PathBuf, &mut Window, &mut App) + Send + Sync + 'static,
        on_cancel: impl Fn(&mut Window, &mut App) + Send + Sync + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let initial = resolve_initial_dir(default_path);
        let initial_str = gles_core::normalize_display_path(&initial);

        let path_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("输入绝对路径并按 Enter 跳转")
                .default_value(initial_str.clone())
        });
        let filter_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(if mode == PickMode::Folder {
                "筛选子文件夹..."
            } else {
                "筛选文件或文件夹..."
            })
        });
        let new_folder_input = cx.new(|cx| InputState::new(window, cx).placeholder("请输入新文件夹名称"));

        cx.subscribe_in(&path_input, window, |this, _, ev: &InputEvent, window, cx| {
            match ev {
                InputEvent::Change => {
                    this.path_err = None;
                    cx.notify();
                }
                InputEvent::PressEnter { .. } => {
                    this.submit_path_input(window, cx);
                }
                _ => {}
            }
        })
        .detach();

        cx.subscribe_in(&filter_input, window, |this, _, ev: &InputEvent, _window, cx| {
            if matches!(ev, InputEvent::Change) {
                this.apply_filter(false, cx);
                cx.notify();
            }
        })
        .detach();

        cx.subscribe_in(
            &new_folder_input,
            window,
            |this, _, ev: &InputEvent, window, cx| match ev {
                InputEvent::Change => {
                    this.new_folder_err = None;
                    cx.notify();
                }
                InputEvent::PressEnter { .. } => {
                    this.submit_new_folder(window, cx);
                }
                _ => {}
            },
        )
        .detach();

        let mut view = Self {
            mode,
            title: title.into(),
            confirm_label: confirm_label.into(),
            palette,
            focus_handle: cx.focus_handle(),
            places: quick_places(),
            drives: local_drives(),
            current_dir: initial.clone(),
            path_input,
            filter_input,
            new_folder_input,
            path_err: None,
            read_err: None,
            show_hidden: false,
            new_folder_open: false,
            new_folder_err: None,
            all_entries: Vec::new(),
            filtered_entries: Vec::new(),
            selected_idx: None,
            history: vec![initial],
            hist_idx: 0,
            on_confirm: Arc::new(on_confirm),
            on_cancel: Arc::new(on_cancel),
        };
        view.reload(cx);
        view
    }

    pub fn set_palette(&mut self, palette: GlesPalette) {
        self.palette = palette;
    }

    fn navigate(&mut self, dir: PathBuf, record_history: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !dir.is_dir() {
            self.path_err = Some(format!("目录不存在或无法访问：{}", dir.display()));
            cx.notify();
            return;
        }
        self.current_dir = dir.clone();
        self.path_err = None;
        let display = gles_core::normalize_display_path(&dir);
        self.path_input.update(cx, |st, cx| {
            st.set_value(display, window, cx);
        });
        self.filter_input.update(cx, |st, cx| {
            st.set_value("", window, cx);
        });

        if record_history {
            let same_cur = self
                .history
                .get(self.hist_idx)
                .is_some_and(|p| p.to_string_lossy().eq_ignore_ascii_case(&dir.to_string_lossy()));
            if !same_cur {
                self.history.truncate(self.hist_idx + 1);
                self.history.push(dir);
                self.hist_idx = self.history.len() - 1;
            }
        }
        self.reload(cx);
        cx.notify();
    }

    fn reload(&mut self, cx: &App) {
        match list_entries(&self.current_dir, self.mode, self.show_hidden) {
            Ok(list) => {
                self.read_err = None;
                self.all_entries = list;
                self.apply_filter(true, cx);
            }
            Err(err) => {
                self.read_err = Some(format!("无法读取目录内容：{err}"));
                self.all_entries.clear();
                self.filtered_entries.clear();
                self.selected_idx = None;
            }
        }
    }

    fn apply_filter(&mut self, reset_selection: bool, cx: &App) {
        let q = self
            .filter_input
            .read(cx)
            .value()
            .trim()
            .to_ascii_lowercase();
        if q.is_empty() {
            self.filtered_entries = self.all_entries.clone();
        } else {
            self.filtered_entries = self
                .all_entries
                .iter()
                .filter(|e| e.name.to_ascii_lowercase().contains(&q))
                .cloned()
                .collect();
        }
        if reset_selection {
            self.selected_idx = None;
        } else if let Some(idx) = self.selected_idx
            && idx >= self.filtered_entries.len()
        {
            self.selected_idx = None;
        }
    }

    fn can_go_back(&self) -> bool {
        self.hist_idx > 0
    }

    fn can_go_forward(&self) -> bool {
        self.hist_idx + 1 < self.history.len()
    }

    fn can_go_up(&self) -> bool {
        self.current_dir.parent().is_some()
    }

    fn go_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.can_go_back() {
            self.hist_idx -= 1;
            let target = self.history[self.hist_idx].clone();
            self.navigate(target, false, window, cx);
        }
    }

    fn go_forward(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.can_go_forward() {
            self.hist_idx += 1;
            let target = self.history[self.hist_idx].clone();
            self.navigate(target, false, window, cx);
        }
    }

    fn go_up(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(parent) = self.current_dir.parent().map(Path::to_path_buf) {
            self.navigate(parent, true, window, cx);
        }
    }

    fn submit_path_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let raw = self.path_input.read(cx).value().to_string();
        let expanded = expand_path(&raw);
        let Some(p) = expanded else {
            self.path_err = Some("请输入有效的绝对路径".to_string());
            cx.notify();
            return;
        };
        if !p.is_absolute() {
            self.path_err = Some(r"请输入完整的绝对路径（例如 D:\Projects）".to_string());
            cx.notify();
            return;
        }
        if self.mode == PickMode::File && p.is_file() {
            let cb = Arc::clone(&self.on_confirm);
            cb(p, window, cx);
            return;
        }
        self.navigate(p, true, window, cx);
    }

    fn submit_new_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.new_folder_input.read(cx).value().trim().to_string();
        if name.is_empty() {
            self.new_folder_err = Some("请输入文件夹名称".to_string());
            cx.notify();
            return;
        }
        if name == "."
            || name == ".."
            || name.contains(['\\', '/', ':', '*', '?', '"', '<', '>', '|'])
            || name.trim_end_matches(['.', ' ']) != name
        {
            self.new_folder_err =
                Some(r#"文件夹名称不能包含 \ / : * ? " < > |，也不能以空格或句点结尾"#.to_string());
            cx.notify();
            return;
        }
        let target = self.current_dir.join(&name);
        if target.exists() {
            self.new_folder_err = Some(format!("已存在同名项目：{name}"));
            cx.notify();
            return;
        }
        if let Err(err) = fs::create_dir(&target) {
            self.new_folder_err = Some(format!("创建文件夹失败：{err}"));
            cx.notify();
            return;
        }
        self.new_folder_open = false;
        self.new_folder_err = None;
        self.new_folder_input.update(cx, |st, cx| {
            st.set_value("", window, cx);
        });
        self.reload(cx);
        self.selected_idx = self
            .filtered_entries
            .iter()
            .position(|e| e.path == target);
        cx.notify();
    }

    fn selected_target(&self) -> Option<PathBuf> {
        match self.mode {
            PickMode::Folder => {
                if let Some(idx) = self.selected_idx
                    && let Some(entry) = self.filtered_entries.get(idx)
                    && entry.is_dir
                {
                    return Some(entry.path.clone());
                }
                Some(self.current_dir.clone())
            }
            PickMode::File => self
                .selected_idx
                .and_then(|idx| self.filtered_entries.get(idx))
                .filter(|e| !e.is_dir)
                .map(|e| e.path.clone()),
        }
    }

    fn confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(target) = self.selected_target() {
            let cb = Arc::clone(&self.on_confirm);
            cb(target, window, cx);
        }
    }

    fn cancel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let cb = Arc::clone(&self.on_cancel);
        cb(window, cx);
    }

    fn on_key_down(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.new_folder_open {
            if ev.keystroke.key == "escape" {
                self.new_folder_open = false;
                self.new_folder_err = None;
                cx.notify();
            }
            return;
        }
        match ev.keystroke.key.as_str() {
            "escape" => self.cancel(window, cx),
            "left" if ev.keystroke.modifiers.alt => self.go_back(window, cx),
            "right" if ev.keystroke.modifiers.alt => self.go_forward(window, cx),
            "up" if ev.keystroke.modifiers.alt => self.go_up(window, cx),
            "f5" => {
                self.reload(cx);
                cx.notify();
            }
            _ => {}
        }
    }
}

impl Focusable for FolderPickerView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for FolderPickerView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = &self.palette;
        let bg = to_hsla(p.paper);
        let rail = to_hsla(p.rail);
        let border = to_hsla(p.line);
        let text = to_hsla(p.text);
        let muted = to_hsla(p.text_muted);
        let accent = to_hsla(p.accent);
        let accent_text = to_hsla(p.accent_text);
        let sel_bg = to_hsla(p.selected);
        let hover_bg = to_hsla(p.surface_hover);
        let danger = to_hsla(p.danger);

        let crumbs = path_crumbs(&self.current_dir);
        let target_display = self
            .selected_target()
            .map(|t| gles_core::normalize_display_path(&t))
            .unwrap_or_else(|| "请选择一个文件".to_string());
        let can_confirm = self.selected_target().is_some();

        let nav_btn = |id: &'static str, label: &'static str, enabled: bool| {
            div()
                .id(id)
                .px_2()
                .py_1()
                .rounded(px(5.0))
                .border_1()
                .border_color(border)
                .bg(bg)
                .text_xs()
                .text_color(if enabled { text } else { muted })
                .when(enabled, |d| d.cursor_pointer().hover(|s| s.bg(hover_bg)))
                .child(label)
        };

        div()
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key_down))
            .size_full()
            .flex()
            .flex_col()
            .bg(bg)
            .text_color(text)
            .relative()
            // 顶部标题与导航栏
            .child(
                div()
                    .px_3()
                    .py_2()
                    .bg(rail)
                    .border_b_1()
                    .border_color(border)
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .child(self.title.clone()),
                            )
                            .child(
                                div()
                                    .id("fp-close")
                                    .px_2()
                                    .py_0p5()
                                    .rounded(px(4.0))
                                    .cursor_pointer()
                                    .text_xs()
                                    .text_color(muted)
                                    .hover(|s| s.bg(hover_bg).text_color(text))
                                    .on_click(cx.listener(|this, _, window, cx| this.cancel(window, cx)))
                                    .child(gles_icon(GlesIcon::Close, 13.0)),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .id("fp-back")
                                    .w(px(28.0))
                                    .h(px(26.0))
                                    .rounded(px(5.0))
                                    .border_1()
                                    .border_color(border)
                                    .bg(bg)
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_color(if self.can_go_back() { text } else { muted })
                                    .cursor_pointer()
                                    .when(self.can_go_back(), |d| d.hover(|s| s.bg(hover_bg)))
                                    .on_click(cx.listener(|this, _, window, cx| this.go_back(window, cx)))
                                    .child(gles_icon(GlesIcon::ArrowLeft, 13.0)),
                            )
                            .child(
                                div()
                                    .id("fp-fwd")
                                    .w(px(28.0))
                                    .h(px(26.0))
                                    .rounded(px(5.0))
                                    .border_1()
                                    .border_color(border)
                                    .bg(bg)
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_color(if self.can_go_forward() { text } else { muted })
                                    .cursor_pointer()
                                    .when(self.can_go_forward(), |d| d.hover(|s| s.bg(hover_bg)))
                                    .on_click(cx.listener(|this, _, window, cx| this.go_forward(window, cx)))
                                    .child(gles_icon(GlesIcon::ArrowRight, 13.0)),
                            )
                            .child(
                                div()
                                    .id("fp-up")
                                    .w(px(28.0))
                                    .h(px(26.0))
                                    .rounded(px(5.0))
                                    .border_1()
                                    .border_color(border)
                                    .bg(bg)
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_color(if self.can_go_up() { text } else { muted })
                                    .cursor_pointer()
                                    .when(self.can_go_up(), |d| d.hover(|s| s.bg(hover_bg)))
                                    .on_click(cx.listener(|this, _, window, cx| this.go_up(window, cx)))
                                    .child(gles_icon(GlesIcon::ArrowUp, 13.0)),
                            )
                            .child(nav_btn("fp-refresh", "刷新", true).on_click(
                                cx.listener(|this, _, _window, cx| {
                                    this.reload(cx);
                                    cx.notify();
                                }),
                            ))
                            .child(div().flex_1().child(Input::new(&self.path_input)))
                            .child(nav_btn("fp-new-dir", "+ 新建文件夹", true).on_click(
                                cx.listener(|this, _, _window, cx| {
                                    this.new_folder_open = true;
                                    this.new_folder_err = None;
                                    cx.notify();
                                }),
                            )),
                    )
                    .when_some(self.path_err.clone(), |d, err| {
                        d.child(div().text_xs().text_color(danger).child(err))
                    }),
            )
            // 面包屑 + 筛选条
            .child(
                div()
                    .px_3()
                    .py_1p5()
                    .bg(bg)
                    .border_b_1()
                    .border_color(border)
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .overflow_x_hidden()
                            .children(crumbs.into_iter().enumerate().map(|(i, (label, path))| {
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .when(i > 0, |d| {
                                        d.child(
                                            div()
                                                .text_color(muted)
                                                .child(gles_icon(GlesIcon::ChevronRight, 11.0)),
                                        )
                                    })
                                    .child(
                                        div()
                                            .id(("fp-crumb", i))
                                            .px_1p5()
                                            .py_0p5()
                                            .rounded(px(4.0))
                                            .text_xs()
                                            .cursor_pointer()
                                            .hover(|s| s.bg(hover_bg))
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.navigate(path.clone(), true, window, cx);
                                            }))
                                            .child(label),
                                    )
                            })),
                    )
                    .child(div().w(px(210.0)).child(Input::new(&self.filter_input))),
            )
            // 中部：左侧快捷位置 + 右侧文件/目录列表
            .child(
                div()
                    .flex_1()
                    .min_h(px(0.0))
                    .flex()
                    .child(
                        div()
                            .id("fp-sidebar")
                            .w(px(204.0))
                            .h_full()
                            .bg(rail)
                            .border_r_1()
                            .border_color(border)
                            .p_2()
                            .overflow_y_scroll()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .px_2()
                                    .py_1()
                                    .text_xs()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(muted)
                                    .child("快捷位置"),
                            )
                            .children(self.places.iter().enumerate().map(|(i, place)| {
                                let active = self
                                    .current_dir
                                    .to_string_lossy()
                                    .eq_ignore_ascii_case(&place.path.to_string_lossy());
                                let target = place.path.clone();
                                div()
                                    .id(("fp-place", i))
                                    .px_2p5()
                                    .py_1p5()
                                    .rounded(px(6.0))
                                    .text_xs()
                                    .cursor_pointer()
                                    .bg(if active { sel_bg } else { gpui::transparent_black() })
                                    .text_color(if active { accent } else { text })
                                    .hover(|s| s.bg(if active { sel_bg } else { hover_bg }))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.navigate(target.clone(), true, window, cx);
                                    }))
                                    .child(place.label.clone())
                            }))
                            .child(
                                div()
                                    .px_2()
                                    .pt_3()
                                    .pb_1()
                                    .text_xs()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(muted)
                                    .child("此电脑"),
                            )
                            .children(self.drives.iter().enumerate().map(|(i, drive)| {
                                let active = self
                                    .current_dir
                                    .to_string_lossy()
                                    .eq_ignore_ascii_case(&drive.path.to_string_lossy());
                                let target = drive.path.clone();
                                div()
                                    .id(("fp-drive", i))
                                    .px_2p5()
                                    .py_1p5()
                                    .rounded(px(6.0))
                                    .text_xs()
                                    .cursor_pointer()
                                    .bg(if active { sel_bg } else { gpui::transparent_black() })
                                    .text_color(if active { accent } else { text })
                                    .hover(|s| s.bg(if active { sel_bg } else { hover_bg }))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.navigate(target.clone(), true, window, cx);
                                    }))
                                    .child(drive.label.clone())
                            })),
                    )
                    .child(
                        div()
                            .id("fp-list")
                            .flex_1()
                            .h_full()
                            .bg(bg)
                            .p_2()
                            .overflow_y_scroll()
                            .flex()
                            .flex_col()
                            .gap_0p5()
                            .when_some(self.read_err.clone(), |d, err| {
                                d.child(div().p_4().text_sm().text_color(danger).child(err))
                            })
                            .when(self.read_err.is_none() && self.filtered_entries.is_empty(), |d| {
                                d.child(
                                    div()
                                        .p_6()
                                        .text_xs()
                                        .text_color(muted)
                                        .child(if self.mode == PickMode::Folder {
                                            "此文件夹中没有子文件夹，可直接点击右下角按钮选用当前目录。"
                                        } else {
                                            "此文件夹为空或无匹配项。"
                                        }),
                                )
                            })
                            .children(self.filtered_entries.iter().enumerate().map(|(idx, entry)| {
                                let selected = self.selected_idx == Some(idx);
                                let path = entry.path.clone();
                                let is_dir = entry.is_dir;
                                div()
                                    .id(("fp-row", idx))
                                    .px_3()
                                    .py_1p5()
                                    .rounded(px(5.0))
                                    .cursor_pointer()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap_2()
                                    .bg(if selected { sel_bg } else { gpui::transparent_black() })
                                    .hover(|s| s.bg(if selected { sel_bg } else { hover_bg }))
                                    .on_click(cx.listener(move |this, ev: &gpui::ClickEvent, window, cx| {
                                        if ev.click_count() >= 2 {
                                            if is_dir {
                                                this.navigate(path.clone(), true, window, cx);
                                            } else {
                                                let cb = Arc::clone(&this.on_confirm);
                                                cb(path.clone(), window, cx);
                                            }
                                        } else {
                                            this.selected_idx = Some(idx);
                                            cx.notify();
                                        }
                                    }))
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_2()
                                            .child(div().text_color(if is_dir { accent } else { muted }).child(
                                                gles_icon(
                                                    if is_dir {
                                                        GlesIcon::Folder
                                                    } else {
                                                        GlesIcon::File
                                                    },
                                                    14.0,
                                                ),
                                            ))
                                            .child(
                                                div()
                                                    .text_sm()
                                                    .text_color(if entry.hidden { muted } else { text })
                                                    .child(entry.name.clone()),
                                            ),
                                    )
                                    .when_some(entry.modified.clone(), |d, ts| {
                                        d.child(div().text_xs().text_color(muted).child(ts))
                                    })
                            })),
                    ),
            )
            // 底部栏
            .child(
                div()
                    .px_3()
                    .py_2p5()
                    .bg(rail)
                    .border_t_1()
                    .border_color(border)
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .text_xs()
                            .child(div().text_color(muted).child("已选位置："))
                            .child(
                                div()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(text)
                                    .child(target_display),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .id("fp-hidden-toggle")
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .cursor_pointer()
                                    .text_xs()
                                    .text_color(text)
                                    .on_click(cx.listener(|this, _, _window, cx| {
                                        this.show_hidden = !this.show_hidden;
                                        this.reload(cx);
                                        cx.notify();
                                    }))
                                    .child(div().text_color(accent).child(gles_icon(
                                        if self.show_hidden {
                                            GlesIcon::CheckSquare
                                        } else {
                                            GlesIcon::SquareUnchecked
                                        },
                                        14.0,
                                    )))
                                    .child("显示隐藏项目"),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        div()
                                            .id("fp-cancel-btn")
                                            .px_4()
                                            .py_1p5()
                                            .rounded(px(6.0))
                                            .border_1()
                                            .border_color(border)
                                            .bg(bg)
                                            .text_xs()
                                            .cursor_pointer()
                                            .hover(|s| s.bg(hover_bg))
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.cancel(window, cx);
                                            }))
                                            .child("取消"),
                                    )
                                    .child(
                                        div()
                                            .id("fp-confirm-btn")
                                            .px_4()
                                            .py_1p5()
                                            .rounded(px(6.0))
                                            .bg(if can_confirm { accent } else { border })
                                            .text_color(if can_confirm { accent_text } else { muted })
                                            .text_xs()
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .when(can_confirm, |d| {
                                                d.cursor_pointer().on_click(cx.listener(
                                                    |this, _, window, cx| this.confirm(window, cx),
                                                ))
                                            })
                                            .child(SharedString::from(self.confirm_label.clone())),
                                    ),
                            ),
                    ),
            )
            // 新建文件夹模态弹窗
            .when(self.new_folder_open, |d| {
                d.child(
                    div()
                        .absolute()
                        .inset_0()
                        .bg(to_hsla_alpha(p.paper, 0.72))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(
                            div()
                                .w(px(380.0))
                                .p_4()
                                .rounded(px(8.0))
                                .bg(rail)
                                .border_1()
                                .border_color(border)
                                .flex()
                                .flex_col()
                                .gap_3()
                                .child(
                                    div()
                                        .text_sm()
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .child("新建文件夹"),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(muted)
                                        .child(format!(
                                            "位置：{}",
                                            gles_core::normalize_display_path(&self.current_dir)
                                        )),
                                )
                                .child(Input::new(&self.new_folder_input))
                                .when_some(self.new_folder_err.clone(), |el, err| {
                                    el.child(div().text_xs().text_color(danger).child(err))
                                })
                                .child(
                                    div()
                                        .flex()
                                        .justify_end()
                                        .gap_2()
                                        .child(
                                            div()
                                                .id("fp-nf-cancel")
                                                .px_3()
                                                .py_1()
                                                .rounded(px(5.0))
                                                .border_1()
                                                .border_color(border)
                                                .bg(bg)
                                                .text_xs()
                                                .cursor_pointer()
                                                .on_click(cx.listener(|this, _, _w, cx| {
                                                    this.new_folder_open = false;
                                                    this.new_folder_err = None;
                                                    cx.notify();
                                                }))
                                                .child("取消"),
                                        )
                                        .child(
                                            div()
                                                .id("fp-nf-create")
                                                .px_3()
                                                .py_1()
                                                .rounded(px(5.0))
                                                .bg(accent)
                                                .text_color(accent_text)
                                                .text_xs()
                                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                                .cursor_pointer()
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    this.submit_new_folder(window, cx);
                                                }))
                                                .child("创建"),
                                        ),
                                ),
                        ),
                )
            })
    }
}

fn list_entries(dir: &Path, mode: PickMode, show_hidden: bool) -> anyhow::Result<Vec<PickerEntry>> {
    let mut out = Vec::new();
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        let is_dir = path.is_dir();
        if mode == PickMode::Folder && !is_dir {
            continue;
        }
        let hidden = is_hidden_entry(&path);
        if hidden && !show_hidden {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        let modified = entry
            .metadata()
            .ok()
            .and_then(|m| m.modified().ok())
            .map(format_time);
        out.push(PickerEntry {
            name,
            path,
            is_dir,
            modified,
            hidden,
        });
    }
    out.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()))
    });
    Ok(out)
}

fn format_time(st: SystemTime) -> String {
    let dt: DateTime<Local> = st.into();
    dt.format("%Y-%m-%d %H:%M").to_string()
}

fn resolve_initial_dir(requested: Option<&Path>) -> PathBuf {
    let mut candidates = Vec::new();
    if let Some(p) = requested {
        candidates.push(p.to_path_buf());
    }
    if let Ok(home) = std::env::var("USERPROFILE") {
        candidates.push(PathBuf::from(home));
    }
    if let Ok(cwd) = std::env::current_dir() {
        candidates.push(cwd);
    }
    for c in candidates {
        let mut cur = c;
        loop {
            if cur.is_dir() {
                return cur;
            }
            if let Some(parent) = cur.parent()
                && parent != cur
            {
                cur = parent.to_path_buf();
            } else {
                break;
            }
        }
    }
    PathBuf::from(r"C:\")
}

fn expand_path(raw: &str) -> Option<PathBuf> {
    let s = raw.trim().trim_matches('"');
    if s.is_empty() {
        return None;
    }
    if (s == "~" || s.starts_with("~/") || s.starts_with(r"~\"))
        && let Ok(home) = std::env::var("USERPROFILE")
    {
        return Some(if s.len() == 1 {
            PathBuf::from(home)
        } else {
            PathBuf::from(home).join(&s[2..])
        });
    }
    if s.len() == 2 && s.as_bytes()[1] == b':' && s.as_bytes()[0].is_ascii_alphabetic() {
        return Some(PathBuf::from(format!(r"{}\", s.to_ascii_uppercase())));
    }
    Some(PathBuf::from(s))
}

fn path_crumbs(dir: &Path) -> Vec<(String, PathBuf)> {
    let clean = gles_core::normalize_display_path(dir);
    let mut parts = Vec::new();
    let mut acc = PathBuf::new();
    for (idx, seg) in clean.split(['\\', '/']).filter(|s| !s.is_empty()).enumerate() {
        if idx == 0 && seg.ends_with(':') {
            let root = format!(r"{seg}\");
            acc = PathBuf::from(&root);
            parts.push((root, acc.clone()));
        } else {
            acc.push(seg);
            parts.push((seg.to_string(), acc.clone()));
        }
    }
    if parts.len() > 5 {
        let first = parts[0].clone();
        let tail = parts[parts.len() - 3..].to_vec();
        let mut collapsed = vec![first, ("…".to_string(), parts[parts.len() - 4].1.clone())];
        collapsed.extend(tail);
        return collapsed;
    }
    parts
}
