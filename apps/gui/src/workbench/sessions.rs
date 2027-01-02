use super::*;
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
enum Tab {
    File {
        path: PathBuf,
        line: u32,
        column: u32,
        x: f32,
        y: f32,
    },
    Diff(String, bool),
    Commit(String, String),
    Settings,
}

#[derive(Serialize, Deserialize)]
struct Session {
    tabs: Vec<Tab>,
    active: Option<usize>,
    expanded: BTreeSet<PathBuf>,
    sidebar: SidebarTab,
    visible: bool,
    panel: bool,
    maximized: bool,
    sizes: [f32; 3],
    cwd: Option<PathBuf>,
}

impl GlesWorkbench {
    fn sessions(&self) -> HashMap<PathBuf, Session> {
        fs::read(self.data_dir.join("sessions.json"))
            .ok()
            .and_then(|data| serde_json::from_slice(&data).ok())
            .unwrap_or_default()
    }
    pub(super) fn persist(&self, cx: &App) -> anyhow::Result<()> {
        let Some(root) = &self.workspace_root else {
            return Ok(());
        };
        let mut all = self.sessions();
        let mut active = None;
        let mut tabs = vec![];
        for (index, tab) in self.tabs.iter().enumerate() {
            let saved = match &tab.kind {
                OpenTabKind::Code { doc, editor, .. } => {
                    let Some(path) = doc.path.clone() else {
                        continue;
                    };
                    let state = editor.read(cx);
                    let pos = state.cursor_position();
                    let offset = state.scroll_offset();
                    Tab::File {
                        path,
                        line: pos.line,
                        column: pos.character,
                        x: offset.x.into(),
                        y: offset.y.into(),
                    }
                }
                OpenTabKind::Settings => Tab::Settings,
                OpenTabKind::Diff {
                    rel_path, staged, ..
                } => Tab::Diff(rel_path.clone(), *staged),
                OpenTabKind::CommitDiff { hash, rel_path, .. } => {
                    Tab::Commit(hash.clone(), rel_path.clone())
                }
            };
            if self.active_tab == Some(index) {
                active = Some(tabs.len());
            }
            tabs.push(saved);
        }
        all.insert(
            root.clone(),
            Session {
                tabs,
                active,
                expanded: self.expanded_dirs.clone(),
                sidebar: self.active_sidebar,
                visible: self.sidebar_visible,
                panel: self.panel_visible,
                maximized: self.panel_maximized,
                sizes: [
                    self.settings.sidebar_width,
                    self.settings.panel_height,
                    self.settings.terminal_list_width,
                ],
                cwd: self
                    .active_terminal_entity()
                    .map(|e| e.read(cx).working_directory()),
            },
        );
        fs::create_dir_all(&self.data_dir)?;
        let tmp = self
            .data_dir
            .join(format!("sessions-{}.tmp", std::process::id()));
        fs::write(&tmp, serde_json::to_vec(&all)?)?;
        fs::rename(tmp, self.data_dir.join("sessions.json"))?;
        Ok(())
    }

    pub(super) fn restore_session(
        &mut self,
        root: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut cwd = root.to_path_buf();
        self.active_sidebar = SidebarTab::Explorer;
        self.sidebar_visible = true;
        self.panel_visible = false;
        self.panel_maximized = false;
        let defaults = AppSettings::default();
        self.settings.sidebar_width = defaults.sidebar_width;
        self.settings.panel_height = defaults.panel_height;
        self.settings.terminal_list_width = defaults.terminal_list_width;
        if let Some(saved) = self.sessions().remove(root) {
            self.active_sidebar = saved.sidebar;
            self.sidebar_visible = saved.visible;
            self.panel_visible = saved.panel;
            self.panel_maximized = saved.maximized;
            [
                self.settings.sidebar_width,
                self.settings.panel_height,
                self.settings.terminal_list_width,
            ] = saved.sizes;
            self.expanded_dirs.extend(
                saved
                    .expanded
                    .into_iter()
                    .filter(|p| p.starts_with(root) && p.is_dir()),
            );
            if let Some(dir) = saved
                .cwd
                .filter(|p| self.workspace_trusted && p.starts_with(root) && p.is_dir())
            {
                cwd = dir;
            }
            let mut active = None;
            for (index, tab) in saved.tabs.into_iter().enumerate() {
                let before = self.tabs.len();
                match tab {
                    Tab::Settings => self.open_settings_tab(cx),
                    Tab::Diff(path, staged) => self.open_diff_tab(&path, staged, cx),
                    Tab::Commit(hash, path) => self.open_commit_diff_tab(&hash, &path, cx),
                    Tab::File {
                        path,
                        line,
                        column,
                        x,
                        y,
                    } => {
                        if !path.is_file() {
                            continue;
                        }
                        self.open_file_path(&path, window, cx);
                        if let Some(OpenTab {
                            kind: OpenTabKind::Code { editor, .. },
                            ..
                        }) = self.tabs.get(before)
                        {
                            editor.update(cx, |ed, cx| {
                                let mut pos = ed.cursor_position();
                                pos.line = line;
                                pos.character = column;
                                ed.set_cursor_position(pos, window, cx);
                                ed.set_scroll_offset(gpui::point(px(x), px(y)), cx);
                            });
                        }
                    }
                }
                if saved.active == Some(index) && self.tabs.len() > before {
                    active = Some(before);
                }
            }
            self.active_tab = active.or(self.active_tab);
            if let Some(OpenTabKind::Code { editor, .. }) =
                self.active_tab.map(|i| &self.tabs[i].kind)
            {
                editor.update(cx, |ed, cx| ed.focus(window, cx));
            }
        }
        if self.terminal_groups.is_empty() && self.panel_visible {
            self.create_terminal_group(None, window, cx);
        }
        self.terminal_groups.truncate(1);
        self.active_terminal_group = 0;
        self.active_terminal_pane = 0;
        if let Some(group) = self.terminal_groups.first_mut() {
            group.panes.truncate(1);
            group.ratios = vec![1.];
            if let Some(pane) = group.panes.first() {
                pane.update(cx, |t, _| t.restart(&cwd));
            }
        }
    }

    pub(super) fn recent_projects(
        &self,
        compact: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let p = &self.palette;
        let accent = to_hsla(p.accent);
        let muted = to_hsla(p.text_muted);
        let hover = to_hsla(p.surface_hover);
        div()
            .flex()
            .flex_col()
            .min_h_0()
            .child(div().p_2().text_xs().text_color(muted).child("最近打开"))
            .child(
                div()
                    .id(if compact {
                        "welcome-recent"
                    } else {
                        "workspace-recent"
                    })
                    .max_h(px(if compact { 145. } else { 350. }))
                    .overflow_y_scroll()
                    .children(
                        self.settings
                            .recent_folders
                            .iter()
                            .enumerate()
                            .map(|(i, path)| {
                                let path = PathBuf::from(path);
                                let name = path
                                    .file_name()
                                    .unwrap_or(path.as_os_str())
                                    .to_string_lossy()
                                    .to_string();
                                let current = self.workspace_root.as_ref() == Some(&path);
                                let color =
                                    to_hsla([p.accent, p.modified, p.added, p.deleted][i % 4]);
                                div()
                                    .id(("recent", i))
                                    .px_2()
                                    .h(px(46.))
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .rounded_md()
                                    .cursor_pointer()
                                    .hover(move |d| d.bg(hover))
                                    .child(
                                        div()
                                            .size(px(25.))
                                            .rounded_md()
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .bg(color)
                                            .text_color(to_hsla(p.paper))
                                            .child(name.chars().take(1).collect::<String>()),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .overflow_hidden()
                                            .text_xs()
                                            .child(div().truncate().child(name))
                                            .child(
                                                div()
                                                    .truncate()
                                                    .text_color(muted)
                                                    .child(path.display().to_string()),
                                            ),
                                    )
                                    .when(current, |d| d.child(div().text_color(accent).child("✓")))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.open_workspace(path.clone(), window, cx)
                                    }))
                            }),
                    ),
            )
    }
    pub(super) fn workspace_popup(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = &self.palette;
                div()
                    .id("workspace-popup-backdrop")
                    .absolute()
                    .inset_0()
                    .when(self.workspace_menu_motion.is_interactive(), |d| {
                        d.occlude().on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, window, cx| {
                                this.close_workspace_menu(window, cx);
                            }),
                        )
                    })
                    .child({
                        let (opacity, offset_y) =
                            self.workspace_menu_motion.sample(self.is_reduced_motion());
                        div()
                            .absolute()
                            .top(px(37.0 + offset_y))
                            .left(px(92.0))
                            .w(px(375.0))
                            .p_2()
                            .rounded_lg()
                            .shadow_lg()
                            .opacity(opacity)
                            .bg(to_hsla(p.rail))
                            .border_1()
                            .border_color(to_hsla(p.line))
                            .when(self.workspace_menu_motion.is_interactive(), |d| {
                                d.on_mouse_down(MouseButton::Left, |_, _, cx| {
                                    cx.stop_propagation()
                                })
                            })
                            .child(
                                div()
                                    .id("open-local")
                                    .p_2()
                                    .text_sm()
                                    .cursor_pointer()
                                    .text_color(to_hsla(p.accent))
                                    .child("打开本地文件夹…")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.close_workspace_menu(window, cx);
                                        this.execute_command(CommandId::OpenFolder, window, cx);
                                    })),
                            )
                            .child(self.recent_projects(false, cx))
                    })
    }
}

pub(super) fn untitled_path(folder: &Path, index: usize) -> PathBuf {
    let mut n = index + 1;
    while folder.join(format!("untitled-{n}.txt")).exists() {
        n += 1;
    }
    folder.join(format!("untitled-{n}.txt"))
}

pub(super) fn save_without_workspace(
    wb: &mut GlesWorkbench,
    window: &mut Window,
    cx: &mut Context<GlesWorkbench>,
) {
    let weak = cx.weak_entity();
    let cancel = weak.clone();
    let palette = wb.palette.clone();
    let picker = cx.new(|cx| {
        FolderPickerView::new(
            PickMode::Folder,
            "选择未命名文件的保存目录",
            "保存到此目录",
            None,
            palette,
            move |folder, _window, cx| {
                let _ = weak.update(cx, |wb, cx| {
                    wb.folder_picker = None;
                    if let Some(idx) = wb.active_tab {
                        let target = untitled_path(&folder, idx);
                        if let Err(e) = wb.save_tab_as_at_index(idx, &target, cx) {
                            wb.set_error_toast(format!("保存失败：{e}"), cx);
                        } else {
                            wb.set_toast(format!("已保存：{}", target.display()), cx);
                        }
                    }
                    cx.notify();
                });
            },
            move |_, cx| {
                let _ = cancel.update(cx, |wb, cx| {
                    wb.folder_picker = None;
                    cx.notify();
                });
            },
            window,
            cx,
        )
    });
    wb.folder_picker = Some(picker);
    cx.notify();
}
