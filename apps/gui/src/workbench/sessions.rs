use super::*;
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
enum Tab {
    File {
        path: Option<PathBuf>,
        #[serde(default)]
        backup: Option<Backup>,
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
struct Backup {
    text: String,
    original: String,
    title: String,
}

#[derive(Serialize, Deserialize)]
struct Session {
    #[serde(default)]
    last: bool,
    #[serde(default)]
    closed: Vec<(PathBuf, u32, u32)>,
    tabs: Vec<Tab>,
    active: Option<usize>,
    expanded: BTreeSet<PathBuf>,
    sidebar: SidebarTab,
    visible: bool,
    sizes: [f32; 3],
}

type Sessions = HashMap<PathBuf, Session>;

fn load(dir: &Path) -> anyhow::Result<Sessions> {
    match fs::read(dir.join("sessions.json")) {
        Ok(data) => Ok(serde_json::from_slice(&data)?),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(HashMap::new()),
        Err(e) => Err(e.into()),
    }
}

fn store(dir: &Path, all: &Sessions) -> anyhow::Result<()> {
    use std::io::Write;
    fs::create_dir_all(dir)?;
    let tmp = dir.join(format!("sessions-{}.tmp", std::process::id()));
    let mut file = fs::File::create(&tmp)?;
    serde_json::to_writer(&mut file, all)?;
    file.flush()?;
    file.sync_all()?;
    drop(file);
    fs::rename(tmp, dir.join("sessions.json"))?;
    Ok(())
}

pub(super) fn startup_root(dir: &Path, recent: &[String]) -> Option<PathBuf> {
    let all = load(dir).ok()?;
    if let Some((root, _)) = all.iter().find(|(_, s)| s.last) {
        return root.is_dir().then(|| root.clone());
    }
    recent.first().map(PathBuf::from).filter(|p| p.is_dir())
}

fn restore_document(
    path: Option<&Path>,
    backup: Option<Backup>,
    cpp: bool,
    seq: usize,
) -> anyhow::Result<Document> {
    let disk = path
        .map(|p| Document::open_with_header_cpp(p, cpp))
        .transpose();
    let Some(backup) = backup else {
        return Ok(disk?.unwrap_or_else(|| Document::new_untitled(seq)));
    };
    let mut doc = match disk {
        Ok(Some(doc)) if doc.saved_text() == backup.original || doc.saved_text() == backup.text => {
            doc
        }
        _ => {
            // 外部版本发生变化或原文件丢失时，恢复为独立草稿，避免覆盖磁盘版本。
            let mut draft = Document::new_untitled(seq);
            draft.title = if path.is_some() {
                format!("{}（恢复副本）", backup.title)
            } else {
                backup.title
            };
            draft
        }
    };
    doc.set_text(&backup.text);
    Ok(doc)
}

impl GlesWorkbench {
    pub(super) fn persist(&self, cx: &App) -> anyhow::Result<()> {
        // 空路径是没有打开文件夹的窗口，独立保存其草稿。
        let root = self.workspace_root.clone().unwrap_or_default();
        let mut all = match load(&self.data_dir) {
            Ok(sessions) => sessions,
            Err(err) if err.is::<serde_json::Error>() => {
                // 旧数据损坏时先保留完整副本，避免覆盖草稿或使窗口无法退出。
                let stamp = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)?
                    .as_nanos();
                let copy = self
                    .data_dir
                    .join(format!("sessions-unreadable-{stamp}.json"));
                fs::copy(self.data_dir.join("sessions.json"), copy)?;
                Sessions::new()
            }
            Err(err) => return Err(err),
        };
        for previous in all.values_mut() {
            previous.last = false;
        }
        let mut active = None;
        let mut tabs = vec![];
        for (index, tab) in self.tabs.iter().enumerate() {
            let saved = match &tab.kind {
                OpenTabKind::Code { doc, editor, .. } => {
                    let state = editor.read(cx);
                    let pos = state.cursor_position();
                    let offset = state.scroll_offset();
                    Tab::File {
                        path: doc.path.clone(),
                        backup: (doc.path.is_none() || self.is_tab_dirty_live(index, cx)).then(
                            || Backup {
                                text: state.value().to_string(),
                                original: doc.saved_text().to_owned(),
                                title: doc.title.clone(),
                            },
                        ),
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
            root,
            Session {
                last: true,
                closed: self
                    .closed_tabs
                    .iter()
                    .map(|r| (r.path.clone(), r.cursor.line, r.cursor.character))
                    .collect(),
                tabs,
                active,
                expanded: self.expanded_dirs.clone(),
                sidebar: self.active_sidebar,
                visible: self.sidebar_visible,
                sizes: [
                    self.settings.sidebar_width,
                    self.settings.panel_height,
                    self.settings.terminal_list_width,
                ],
            },
        );
        store(&self.data_dir, &all)
    }

    pub(super) fn restore_session(
        &mut self,
        root: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.closed_tabs.clear();
        self.terminal_groups.clear();
        self.active_terminal_group = 0;
        self.active_terminal_pane = 0;
        self.active_sidebar = SidebarTab::Explorer;
        self.sidebar_visible = true;
        self.panel_visible = false;
        self.panel_maximized = false;
        let defaults = AppSettings::default();
        self.settings.sidebar_width = defaults.sidebar_width;
        self.settings.panel_height = defaults.panel_height;
        self.settings.terminal_list_width = defaults.terminal_list_width;
        let mut sessions = match load(&self.data_dir) {
            Ok(all) => all,
            Err(error) => {
                self.set_error_toast(format!("无法读取会话，已保留原备份：{error}"), cx);
                return;
            }
        };
        if let Some(saved) = sessions.remove(root) {
            self.closed_tabs = saved
                .closed
                .into_iter()
                .map(|(path, line, character)| tabs::ClosedTabRecord {
                    path,
                    cursor: gpui_component::input::Position::new(line, character),
                })
                .collect();
            self.active_sidebar = saved.sidebar;
            self.sidebar_visible = saved.visible;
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
            let mut active = None;
            for (index, tab) in saved.tabs.into_iter().enumerate() {
                let before = self.tabs.len();
                match tab {
                    Tab::Settings => self.open_settings_tab(cx),
                    Tab::Diff(path, staged) => self.open_diff_tab(&path, staged, cx),
                    Tab::Commit(hash, path) => self.open_commit_diff_tab(&hash, &path, cx),
                    Tab::File {
                        path,
                        backup,
                        line,
                        column,
                        x,
                        y,
                    } => {
                        let Ok(doc) = restore_document(
                            path.as_deref(),
                            backup,
                            lsp_bridge::header_is_cpp(&self.settings),
                            self.untitled_seq,
                        ) else {
                            continue;
                        };
                        if doc.path.is_none() {
                            let previous = doc
                                .title
                                .strip_prefix("未命名-")
                                .and_then(|n| n.parse::<usize>().ok())
                                .unwrap_or_default();
                            self.untitled_seq = self.untitled_seq.max(previous).saturating_add(1);
                        }
                        self.open_document(doc, window, cx);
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
                        d.on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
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

#[cfg(test)]
mod tests {
    use super::*;

    fn backup() -> Backup {
        Backup {
            original: "base\n".into(),
            text: "草稿🦀\n".into(),
            title: "file.rs".into(),
        }
    }

    #[test]
    fn restore_never_overwrites_external_changes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("file.rs");
        fs::write(&path, "base\r\n").unwrap();
        let doc = restore_document(Some(&path), Some(backup()), false, 1).unwrap();
        assert!(doc.is_dirty());
        assert_eq!(doc.path.as_ref(), Some(&path));
        assert_eq!(doc.text(), backup().text);
        assert_eq!(fs::read_to_string(&path).unwrap(), "base\r\n");
        fs::write(&path, "external").unwrap();
        let copy = restore_document(Some(&path), Some(backup()), false, 1).unwrap();
        assert!(copy.path.is_none() && copy.is_dirty());
        assert_eq!(copy.text(), backup().text);
        assert_eq!(fs::read_to_string(&path).unwrap(), "external");
        fs::remove_file(&path).unwrap();
        assert!(
            restore_document(Some(&path), Some(backup()), false, 1)
                .unwrap()
                .path
                .is_none()
        );
        assert!(restore_document(Some(&path), None, false, 1).is_err());
        assert_eq!(
            restore_document(None, Some(backup()), false, 1)
                .unwrap()
                .text(),
            backup().text
        );
    }

    #[test]
    fn legacy_sessions_upgrade_without_terminals() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_owned();
        let recent = vec![root.display().to_string()];
        let mut session: Session = serde_json::from_str(r#"{"tabs":[{"File":{"path":"sample.rs","line":3,"column":2,"x":0,"y":4}}],"active":0,"expanded":[],"sidebar":"Explorer","visible":true,"panel":true,"maximized":true,"sizes":[250,150,100],"cwd":"old"}"#).unwrap();
        assert_eq!(startup_root(&root, &recent), Some(root.clone()));
        session.last = true;
        store(&root, &HashMap::from([(root.clone(), session)])).unwrap();
        assert_eq!(startup_root(&root, &[]), Some(root.clone()));
        let restored = load(&root).unwrap().remove(&root).unwrap();
        let json = serde_json::to_string(&restored).unwrap();
        assert!(!json.contains("cwd") && !json.contains("panel"));
        store(&root, &HashMap::from([(PathBuf::new(), restored)])).unwrap();
        assert_eq!(startup_root(&root, &recent), None);
    }
}
