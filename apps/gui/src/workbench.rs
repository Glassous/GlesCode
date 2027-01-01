use std::collections::{BTreeSet, HashMap};
use std::fs;
use std::path::{Path, PathBuf};

use gles_core::cli::LaunchArgs;
use gles_core::i18n::{self, COMMANDS, CommandId};
use gles_core::settings::AppSettings;
use gles_core::theme::{GlesPalette, ThemeMode};
use gles_core::trust::WorkspaceTrustStore;
use gles_editor::{Document, FindOptions};
use gles_extensions::{ExtensionManager, InstalledExtension, RegistryExtension, search_zed_registry};
use gles_git::{FileDiff, RepoStatus};
use gles_search::{FileSearchHit, SearchHit, SearchOptions};
use gpui::prelude::*;
use gpui::{App, Context, Entity, FocusHandle, Focusable, KeyDownEvent, SharedString, Window, div, px};
use gpui_component::input::{Editor, EditorState, Input, InputEvent, InputState};

use crate::diff_view::render_diff_view;
use crate::folder_picker::{FolderPickerView, PickMode};
use crate::terminal_view::TerminalView;
use crate::theme::{apply_palette_to_component_theme, to_hsla, to_hsla_alpha};
use crate::win32_util::is_system_dark_mode;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SidebarTab {
    Explorer,
    Search,
    Scm,
    Extensions,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PaletteOverlayMode {
    Commands,
    QuickOpen,
}

enum OpenTabKind {
    Code {
        doc: Document,
        editor: Entity<EditorState>,
    },
    Diff {
        rel_path: String,
        staged: bool,
        diff: FileDiff,
    },
    Settings,
}

struct OpenTab {
    id: usize,
    kind: OpenTabKind,
}

impl OpenTab {
    fn title(&self) -> String {
        match &self.kind {
            OpenTabKind::Code { doc, .. } => doc.title.clone(),
            OpenTabKind::Diff { rel_path, staged, .. } => {
                let name = Path::new(rel_path)
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or(rel_path);
                if *staged {
                    format!("{name} (暂存对比)")
                } else {
                    format!("{name} (更改对比)")
                }
            }
            OpenTabKind::Settings => "设置与工作区信任".to_string(),
        }
    }

    fn is_dirty(&self) -> bool {
        matches!(&self.kind, OpenTabKind::Code { doc, .. } if doc.is_dirty())
    }
}

#[derive(Debug, Clone)]
struct TreeRow {
    path: PathBuf,
    name: String,
    depth: usize,
    is_dir: bool,
    expanded: bool,
}

pub struct GlesWorkbench {
    focus_handle: FocusHandle,
    data_dir: PathBuf,
    settings: AppSettings,
    trust_store: WorkspaceTrustStore,
    ext_manager: ExtensionManager,
    system_dark: bool,
    palette: GlesPalette,

    workspace_root: Option<PathBuf>,
    workspace_trusted: bool,
    trust_modal_open: bool,
    restricted_banner_dismissed: bool,

    active_sidebar: SidebarTab,
    sidebar_visible: bool,
    panel_visible: bool,

    expanded_dirs: BTreeSet<PathBuf>,
    tree_rows: Vec<TreeRow>,
    new_item_creating: Option<(PathBuf, bool)>,
    new_item_input: Entity<InputState>,

    search_input: Entity<InputState>,
    replace_input: Entity<InputState>,
    search_opts: SearchOptions,
    search_hits: Vec<SearchHit>,
    search_status: Option<String>,

    git_status: RepoStatus,
    commit_input: Entity<InputState>,
    show_commit_history: bool,

    ext_search_input: Entity<InputState>,
    installed_exts: Vec<InstalledExtension>,
    registry_exts: Vec<RegistryExtension>,
    ext_status: Option<String>,

    tabs: Vec<OpenTab>,
    active_tab: Option<usize>,
    next_tab_id: usize,
    untitled_seq: usize,

    in_file_find_open: bool,
    in_file_find_input: Entity<InputState>,
    in_file_replace_input: Entity<InputState>,
    in_file_find_status: Option<String>,

    terminal: Entity<TerminalView>,

    overlay_mode: Option<PaletteOverlayMode>,
    overlay_input: Entity<InputState>,
    overlay_files: Vec<FileSearchHit>,

    folder_picker: Option<Entity<FolderPickerView>>,
    status_toast: Option<String>,
}

impl GlesWorkbench {
    pub fn new(args: LaunchArgs, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let data_dir = args
            .isolated_data_dir
            .clone()
            .unwrap_or_else(gles_core::user_data_dir);
        let settings = AppSettings::load_from(&data_dir.join("settings.json"));
        let trust_store = WorkspaceTrustStore::load_from(data_dir.join("trusted-workspaces.json"));
        let ext_manager = ExtensionManager::new(data_dir.join("extensions"));

        let system_dark = is_system_dark_mode();
        let mut palette = GlesPalette::for_mode(settings.theme_mode, system_dark);
        if let Some(custom_name) = &settings.custom_theme_name
            && let Some(found) = ext_manager
                .load_installed_themes()
                .into_iter()
                .find(|t| &t.name == custom_name)
        {
            palette = found;
        }
        apply_palette_to_component_theme(&palette, cx);

        let search_input = cx.new(|cx| InputState::new(window, cx).placeholder("在项目中搜索..."));
        let replace_input = cx.new(|cx| InputState::new(window, cx).placeholder("替换为..."));
        let commit_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("输入提交说明（按 Enter 或点击提交）")
        });
        let ext_search_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("搜索 Zed 官方扩展（按 Enter 检索）")
        });
        let overlay_input = cx.new(|cx| InputState::new(window, cx).placeholder("输入命令或文件名..."));
        let new_item_input = cx.new(|cx| InputState::new(window, cx).placeholder("输入名称按 Enter 创建"));
        let in_file_find_input = cx.new(|cx| InputState::new(window, cx).placeholder("在当前文件中查找..."));
        let in_file_replace_input = cx.new(|cx| InputState::new(window, cx).placeholder("替换为..."));

        cx.subscribe_in(&search_input, window, |this, _, ev: &InputEvent, _w, cx| {
            if matches!(ev, InputEvent::Change | InputEvent::PressEnter { .. }) {
                this.run_global_search(cx);
            }
        })
        .detach();

        cx.subscribe_in(&commit_input, window, |this, _, ev: &InputEvent, window, cx| {
            if matches!(ev, InputEvent::PressEnter { .. }) {
                this.run_git_commit(window, cx);
            }
        })
        .detach();

        cx.subscribe_in(&ext_search_input, window, |this, _, ev: &InputEvent, _w, cx| {
            if matches!(ev, InputEvent::PressEnter { .. }) {
                this.run_extension_search(cx);
            }
        })
        .detach();

        cx.subscribe_in(&overlay_input, window, |this, _, ev: &InputEvent, window, cx| {
            match ev {
                InputEvent::Change => {
                    this.refresh_overlay_results(cx);
                }
                InputEvent::PressEnter { .. } => {
                    this.accept_first_overlay_result(window, cx);
                }
                _ => {}
            }
        })
        .detach();

        cx.subscribe_in(&new_item_input, window, |this, _, ev: &InputEvent, window, cx| {
            if matches!(ev, InputEvent::PressEnter { .. }) {
                this.commit_new_item(window, cx);
            }
        })
        .detach();

        cx.subscribe_in(&in_file_find_input, window, |this, _, ev: &InputEvent, _w, cx| {
            if matches!(ev, InputEvent::Change | InputEvent::PressEnter { .. }) {
                this.update_in_file_find_count(cx);
            }
        })
        .detach();

        let initial_cwd = args
            .folder
            .clone()
            .or_else(|| std::env::current_dir().ok())
            .unwrap_or_else(|| PathBuf::from(r"C:\"));
        let terminal = cx.new(|cx| {
            TerminalView::new(
                settings.terminal_shell.clone(),
                initial_cwd,
                palette.clone(),
                settings.editor_font_family.clone(),
                settings.terminal_font_size,
                cx,
            )
        });

        let installed_exts = ext_manager.list_installed();
        let mut wb = Self {
            focus_handle: cx.focus_handle(),
            data_dir,
            settings,
            trust_store,
            ext_manager,
            system_dark,
            palette,
            workspace_root: None,
            workspace_trusted: true,
            trust_modal_open: false,
            restricted_banner_dismissed: false,
            active_sidebar: SidebarTab::Explorer,
            sidebar_visible: true,
            panel_visible: false,
            expanded_dirs: BTreeSet::new(),
            tree_rows: Vec::new(),
            new_item_creating: None,
            new_item_input,
            search_input,
            replace_input,
            search_opts: SearchOptions::default(),
            search_hits: Vec::new(),
            search_status: None,
            git_status: RepoStatus::default(),
            commit_input,
            show_commit_history: true,
            ext_search_input,
            installed_exts,
            registry_exts: Vec::new(),
            ext_status: None,
            tabs: Vec::new(),
            active_tab: None,
            next_tab_id: 1,
            untitled_seq: 1,
            in_file_find_open: false,
            in_file_find_input,
            in_file_replace_input,
            in_file_find_status: None,
            terminal,
            overlay_mode: None,
            overlay_input,
            overlay_files: Vec::new(),
            folder_picker: None,
            status_toast: None,
        };

        if let Some(folder) = args.folder {
            wb.open_workspace(folder, window, cx);
        }
        if let Some(file) = args.open_file {
            wb.open_file_path(&file, window, cx);
        }
        wb
    }

    fn save_settings(&self) {
        let _ = self.settings.save_to(&self.data_dir.join("settings.json"));
    }

    fn apply_theme(&mut self, palette: GlesPalette, cx: &mut Context<Self>) {
        self.palette = palette.clone();
        apply_palette_to_component_theme(&palette, cx);
        self.terminal.update(cx, |t, _| t.set_palette(palette.clone()));
        if let Some(fp) = &self.folder_picker {
            fp.update(cx, |f, _| f.set_palette(palette));
        }
        cx.notify();
    }

    fn toggle_theme(&mut self, cx: &mut Context<Self>) {
        self.settings.custom_theme_name = None;
        let next_mode = if self.palette.is_dark {
            ThemeMode::Light
        } else {
            ThemeMode::Dark
        };
        self.settings.theme_mode = next_mode;
        self.save_settings();
        let next_palette = GlesPalette::for_mode(next_mode, self.system_dark);
        self.apply_theme(next_palette, cx);
    }

    fn set_theme_mode(&mut self, mode: ThemeMode, cx: &mut Context<Self>) {
        self.settings.theme_mode = mode;
        self.settings.custom_theme_name = None;
        self.save_settings();
        let next = GlesPalette::for_mode(mode, self.system_dark);
        self.apply_theme(next, cx);
    }

    pub fn open_workspace(&mut self, folder: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let trusted = !self.settings.workspace_trust_enabled || self.trust_store.is_trusted(&folder);
        self.workspace_root = Some(folder.clone());
        self.workspace_trusted = trusted;
        self.trust_modal_open = !trusted;
        self.restricted_banner_dismissed = false;
        self.expanded_dirs.clear();
        self.expanded_dirs.insert(folder.clone());
        self.settings.push_recent_folder(&folder);
        self.save_settings();
        window.set_window_title(&gles_core::window_title(Some(&folder)));

        self.rebuild_file_tree();
        self.refresh_git_status();
        self.terminal.update(cx, |t, _| t.restart(&folder));
        self.status_toast = Some(format!(
            "已打开项目：{}",
            gles_core::normalize_display_path(&folder)
        ));
        cx.notify();
    }

    fn rebuild_file_tree(&mut self) {
        self.tree_rows.clear();
        let Some(root) = self.workspace_root.clone() else {
            return;
        };
        self.walk_tree_dir(&root, 0);
    }

    fn walk_tree_dir(&mut self, dir: &Path, depth: usize) {
        let Ok(read) = fs::read_dir(dir) else {
            return;
        };
        let mut entries: Vec<(bool, String, PathBuf)> = Vec::new();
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
        for (is_dir, name, path) in entries {
            let expanded = is_dir && self.expanded_dirs.contains(&path);
            self.tree_rows.push(TreeRow {
                path: path.clone(),
                name,
                depth,
                is_dir,
                expanded,
            });
            if expanded && depth < 12 {
                self.walk_tree_dir(&path, depth + 1);
            }
        }
    }

    fn refresh_git_status(&mut self) {
        self.git_status = self
            .workspace_root
            .as_deref()
            .map(gles_git::read_status)
            .unwrap_or_default();
    }

    fn create_code_editor_entity(
        doc: &Document,
        tab_id: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<EditorState> {
        let initial_text = doc.text();
        let lang = doc.language.id.to_string();
        let editor = cx.new(|cx| {
            let mut st = EditorState::new(window, cx)
                .language(lang)
                .line_number(true)
                .searchable(true)
                .default_value(initial_text);
            st.set_soft_wrap(false, window, cx);
            st
        });
        cx.subscribe_in(&editor, window, move |this, ed, ev: &InputEvent, _w, cx| {
            if matches!(ev, InputEvent::Change) {
                let value = ed.read(cx).value().to_string();
                if let Some(tab) = this.tabs.iter_mut().find(|t| t.id == tab_id)
                    && let OpenTabKind::Code { doc, .. } = &mut tab.kind
                {
                    doc.set_text(&value);
                }
                cx.notify();
            }
        })
        .detach();
        editor
    }

    pub fn open_file_path(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(idx) = self.tabs.iter().position(|t| {
            matches!(&t.kind, OpenTabKind::Code { doc, .. } if doc.path.as_deref() == Some(path))
        }) {
            self.active_tab = Some(idx);
            cx.notify();
            return;
        }
        match Document::open(path) {
            Ok(doc) => {
                let id = self.next_tab_id;
                self.next_tab_id += 1;
                let editor = Self::create_code_editor_entity(&doc, id, window, cx);
                self.tabs.push(OpenTab {
                    id,
                    kind: OpenTabKind::Code { doc, editor },
                });
                self.active_tab = Some(self.tabs.len() - 1);
                cx.notify();
            }
            Err(err) => {
                self.status_toast = Some(format!("打开文件失败：{err}"));
                cx.notify();
            }
        }
    }

    fn new_untitled_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let doc = Document::new_untitled(self.untitled_seq);
        self.untitled_seq += 1;
        let id = self.next_tab_id;
        self.next_tab_id += 1;
        let editor = Self::create_code_editor_entity(&doc, id, window, cx);
        self.tabs.push(OpenTab {
            id,
            kind: OpenTabKind::Code { doc, editor },
        });
        self.active_tab = Some(self.tabs.len() - 1);
        cx.notify();
    }

    fn save_active_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(idx) = self.active_tab else {
            return;
        };
        let needs_path = matches!(
            self.tabs.get(idx).map(|t| &t.kind),
            Some(OpenTabKind::Code { doc, .. }) if doc.path.is_none()
        );
        if needs_path {
            if let Some(root) = &self.workspace_root {
                let fallback = root.join(format!("untitled-{}.txt", idx + 1));
                if let Some(OpenTabKind::Code { doc, .. }) = self.tabs.get_mut(idx).map(|t| &mut t.kind) {
                    if let Err(err) = doc.save_as(&fallback) {
                        self.status_toast = Some(format!("保存失败：{err}"));
                    } else {
                        self.status_toast = Some(format!("已保存：{}", fallback.display()));
                        self.rebuild_file_tree();
                        self.refresh_git_status();
                    }
                }
            } else {
                self.open_custom_picker(PickMode::Folder, "选择保存目录", "保存到此目录", window, cx);
            }
            cx.notify();
            return;
        }

        if let Some(OpenTabKind::Code { doc, editor }) = self.tabs.get_mut(idx).map(|t| &mut t.kind) {
            let latest = editor.read(cx).value().to_string();
            doc.set_text(&latest);
            match doc.save() {
                Ok(saved_path) => {
                    self.status_toast = Some(format!(
                        "已保存：{}",
                        saved_path.file_name().and_then(|s| s.to_str()).unwrap_or("")
                    ));
                    self.refresh_git_status();
                }
                Err(err) => {
                    self.status_toast = Some(format!("保存失败：{err}"));
                }
            }
            cx.notify();
        }
    }

    fn open_diff_tab(&mut self, rel_path: &str, staged: bool, cx: &mut Context<Self>) {
        let Some(root) = self.git_status.repo_root.clone() else {
            return;
        };
        match gles_git::file_diff(&root, rel_path, staged) {
            Ok(diff) => {
                if let Some(existing) = self.tabs.iter_mut().position(|t| {
                    matches!(&t.kind, OpenTabKind::Diff { rel_path: r, staged: s, .. } if r == rel_path && *s == staged)
                }) {
                    if let OpenTabKind::Diff { diff: d, .. } = &mut self.tabs[existing].kind {
                        *d = diff;
                    }
                    self.active_tab = Some(existing);
                } else {
                    let id = self.next_tab_id;
                    self.next_tab_id += 1;
                    self.tabs.push(OpenTab {
                        id,
                        kind: OpenTabKind::Diff {
                            rel_path: rel_path.to_string(),
                            staged,
                            diff,
                        },
                    });
                    self.active_tab = Some(self.tabs.len() - 1);
                }
                cx.notify();
            }
            Err(err) => {
                self.status_toast = Some(format!("生成 Diff 失败：{err}"));
                cx.notify();
            }
        }
    }

    fn open_settings_tab(&mut self, cx: &mut Context<Self>) {
        if let Some(idx) = self
            .tabs
            .iter()
            .position(|t| matches!(t.kind, OpenTabKind::Settings))
        {
            self.active_tab = Some(idx);
        } else {
            let id = self.next_tab_id;
            self.next_tab_id += 1;
            self.tabs.push(OpenTab {
                id,
                kind: OpenTabKind::Settings,
            });
            self.active_tab = Some(self.tabs.len() - 1);
        }
        cx.notify();
    }

    fn close_tab(&mut self, idx: usize, cx: &mut Context<Self>) {
        if idx >= self.tabs.len() {
            return;
        }
        self.tabs.remove(idx);
        if self.tabs.is_empty() {
            self.active_tab = None;
        } else if let Some(cur) = self.active_tab {
            if cur >= self.tabs.len() {
                self.active_tab = Some(self.tabs.len() - 1);
            } else if cur > idx {
                self.active_tab = Some(cur - 1);
            }
        }
        cx.notify();
    }

    fn run_global_search(&mut self, cx: &mut Context<Self>) {
        let Some(root) = self.workspace_root.as_deref() else {
            self.search_hits.clear();
            self.search_status = Some("请先打开项目文件夹".to_string());
            cx.notify();
            return;
        };
        let query = self.search_input.read(cx).value().to_string();
        if query.is_empty() {
            self.search_hits.clear();
            self.search_status = None;
            cx.notify();
            return;
        }
        match gles_search::search_in_files(root, &query, &self.search_opts) {
            Ok(hits) => {
                self.search_status = Some(format!("找到 {} 处匹配", hits.len()));
                self.search_hits = hits;
            }
            Err(err) => {
                self.search_hits.clear();
                self.search_status = Some(format!("搜索错误：{err}"));
            }
        }
        cx.notify();
    }

    fn run_global_replace(&mut self, cx: &mut Context<Self>) {
        let Some(root) = self.workspace_root.as_deref() else {
            return;
        };
        let query = self.search_input.read(cx).value().to_string();
        let replacement = self.replace_input.read(cx).value().to_string();
        match gles_search::replace_in_files(root, &query, &replacement, &self.search_opts) {
            Ok((files, count)) => {
                self.search_status = Some(format!("已在 {files} 个文件中替换 {count} 处"));
                self.run_global_search(cx);
                self.refresh_git_status();
            }
            Err(err) => {
                self.search_status = Some(format!("替换失败：{err}"));
                cx.notify();
            }
        }
    }

    fn run_git_stage_all(&mut self, cx: &mut Context<Self>) {
        let Some(root) = self.git_status.repo_root.clone() else {
            return;
        };
        match gles_git::stage_all(&root) {
            Ok(()) => {
                self.refresh_git_status();
                self.status_toast = Some("已暂存所有更改".to_string());
            }
            Err(err) => self.status_toast = Some(format!("暂存失败：{err}")),
        }
        cx.notify();
    }

    fn run_git_unstage_all(&mut self, cx: &mut Context<Self>) {
        let Some(root) = self.git_status.repo_root.clone() else {
            return;
        };
        let _ = gles_git::unstage_all(&root);
        self.refresh_git_status();
        cx.notify();
    }

    fn run_git_commit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(root) = self.git_status.repo_root.clone() else {
            self.status_toast = Some("当前目录不是 Git 仓库".to_string());
            cx.notify();
            return;
        };
        let msg = self.commit_input.read(cx).value().to_string();
        if self.git_status.staged.is_empty() && !self.git_status.unstaged.is_empty() {
            let _ = gles_git::stage_all(&root);
        }
        match gles_git::commit(&root, &msg) {
            Ok(_) => {
                self.commit_input.update(cx, |st, cx| st.set_value("", window, cx));
                self.refresh_git_status();
                self.status_toast = Some("Git 提交成功".to_string());
            }
            Err(err) => {
                self.status_toast = Some(format!("Git 提交失败：{err}"));
            }
        }
        cx.notify();
    }

    fn run_extension_search(&mut self, cx: &mut Context<Self>) {
        let query = self.ext_search_input.read(cx).value().to_string();
        self.ext_status = Some("正在查询 Zed 官方扩展索引...".to_string());
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { search_zed_registry(&query) })
                .await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(list) => {
                        this.ext_status = Some(format!("已检索到 {} 个 Zed 扩展", list.len()));
                        this.registry_exts = list;
                    }
                    Err(err) => {
                        this.ext_status = Some(format!("离线或索引暂不可用（可安装本地 Zed 扩展）：{err}"));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn open_custom_picker(
        &mut self,
        mode: PickMode,
        title: &str,
        confirm_label: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let parent_entity = cx.entity().downgrade();
        let default_path = self.workspace_root.clone();
        let palette = self.palette.clone();

        let picker = cx.new(|cx| {
            let on_confirm_parent = parent_entity.clone();
            let on_cancel_parent = parent_entity;
            FolderPickerView::new(
                mode,
                title,
                confirm_label,
                default_path.as_deref(),
                palette,
                move |chosen, window, cx| {
                    let _ = on_confirm_parent.update(cx, |wb, cx| {
                        wb.folder_picker = None;
                        match mode {
                            PickMode::Folder => wb.open_workspace(chosen, window, cx),
                            PickMode::File => {
                                if wb.workspace_root.is_none()
                                    && let Some(parent) = chosen.parent()
                                {
                                    wb.open_workspace(parent.to_path_buf(), window, cx);
                                }
                                wb.open_file_path(&chosen, window, cx);
                            }
                        }
                    });
                },
                move |_window, cx| {
                    let _ = on_cancel_parent.update(cx, |wb, cx| {
                        wb.folder_picker = None;
                        cx.notify();
                    });
                },
                window,
                cx,
            )
        });
        self.folder_picker = Some(picker);
        cx.notify();
    }

    fn open_zed_ext_dir_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let parent_entity = cx.entity().downgrade();
        let palette = self.palette.clone();
        let picker = cx.new(|cx| {
            let ok_parent = parent_entity.clone();
            let cancel_parent = parent_entity;
            FolderPickerView::new(
                PickMode::Folder,
                "选择本地 Zed WASM 扩展目录（需含 extension.toml）",
                "安装此扩展",
                self.workspace_root.as_deref(),
                palette,
                move |chosen, _window, cx| {
                    let _ = ok_parent.update(cx, |wb, cx| {
                        wb.folder_picker = None;
                        match wb.ext_manager.install_from_dir(&chosen) {
                            Ok(ext) => {
                                wb.installed_exts = wb.ext_manager.list_installed();
                                wb.status_toast =
                                    Some(format!("已安装 Zed 扩展：{}", ext.manifest.name));
                            }
                            Err(err) => {
                                wb.status_toast = Some(format!("扩展安装失败：{err}"));
                            }
                        }
                        cx.notify();
                    });
                },
                move |_window, cx| {
                    let _ = cancel_parent.update(cx, |wb, cx| {
                        wb.folder_picker = None;
                        cx.notify();
                    });
                },
                window,
                cx,
            )
        });
        self.folder_picker = Some(picker);
        cx.notify();
    }

    fn open_overlay(&mut self, mode: PaletteOverlayMode, window: &mut Window, cx: &mut Context<Self>) {
        self.overlay_mode = Some(mode);
        self.overlay_input.update(cx, |st, cx| {
            st.set_value("", window, cx);
            st.focus(window, cx);
        });
        self.refresh_overlay_results(cx);
        cx.notify();
    }

    fn refresh_overlay_results(&mut self, cx: &mut Context<Self>) {
        if self.overlay_mode == Some(PaletteOverlayMode::QuickOpen) {
            let query = self.overlay_input.read(cx).value().to_string();
            self.overlay_files = self
                .workspace_root
                .as_deref()
                .map(|root| gles_search::fuzzy_find_files(root, &query, 40))
                .unwrap_or_default();
        }
        cx.notify();
    }

    fn accept_first_overlay_result(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.overlay_mode {
            Some(PaletteOverlayMode::Commands) => {
                let q = self.overlay_input.read(cx).value().trim().to_ascii_lowercase();
                if let Some(cmd) = COMMANDS.iter().find(|c| {
                    q.is_empty()
                        || c.label.to_ascii_lowercase().contains(&q)
                        || c.category.to_ascii_lowercase().contains(&q)
                }) {
                    let id = cmd.id;
                    self.overlay_mode = None;
                    self.execute_command(id, window, cx);
                }
            }
            Some(PaletteOverlayMode::QuickOpen) => {
                if let Some(first) = self.overlay_files.first().cloned() {
                    self.overlay_mode = None;
                    self.open_file_path(&first.path, window, cx);
                }
            }
            None => {}
        }
    }

    fn commit_new_item(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((parent, is_dir)) = self.new_item_creating.take() else {
            return;
        };
        let name = self.new_item_input.read(cx).value().trim().to_string();
        self.new_item_input.update(cx, |st, cx| st.set_value("", window, cx));
        if name.is_empty() {
            cx.notify();
            return;
        }
        let target = parent.join(&name);
        let res = if is_dir {
            fs::create_dir_all(&target)
        } else {
            fs::write(&target, "")
        };
        match res {
            Ok(()) => {
                self.expanded_dirs.insert(parent);
                self.rebuild_file_tree();
                if !is_dir {
                    self.open_file_path(&target, window, cx);
                }
            }
            Err(err) => {
                self.status_toast = Some(format!("创建失败：{err}"));
            }
        }
        cx.notify();
    }

    fn update_in_file_find_count(&mut self, cx: &mut Context<Self>) {
        let query = self.in_file_find_input.read(cx).value().to_string();
        let Some(idx) = self.active_tab else {
            self.in_file_find_status = None;
            return;
        };
        if let Some(OpenTabKind::Code { doc, .. }) = self.tabs.get(idx).map(|t| &t.kind) {
            if query.is_empty() {
                self.in_file_find_status = None;
            } else if let Ok(hits) = doc.find_all(&query, &FindOptions::default()) {
                self.in_file_find_status = Some(format!("{} 处匹配", hits.len()));
            }
        }
        cx.notify();
    }

    fn execute_in_file_replace_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let query = self.in_file_find_input.read(cx).value().to_string();
        let replacement = self.in_file_replace_input.read(cx).value().to_string();
        let Some(idx) = self.active_tab else {
            return;
        };
        if let Some(OpenTabKind::Code { doc, editor }) = self.tabs.get_mut(idx).map(|t| &mut t.kind) {
            let current = editor.read(cx).value().to_string();
            doc.set_text(&current);
            if let Ok(count) = doc.replace_all(&query, &replacement, &FindOptions::default()) {
                let updated = doc.text();
                editor.update(cx, |ed, cx| ed.set_value(updated, window, cx));
                self.in_file_find_status = Some(format!("已替换 {count} 处"));
            }
        }
        cx.notify();
    }

    pub fn execute_command(&mut self, cmd: CommandId, window: &mut Window, cx: &mut Context<Self>) {
        match cmd {
            CommandId::OpenFolder => {
                self.open_custom_picker(PickMode::Folder, "GlesCode · 打开项目文件夹", "打开文件夹", window, cx);
            }
            CommandId::OpenFile => {
                self.open_custom_picker(PickMode::File, "GlesCode · 打开文件", "打开文件", window, cx);
            }
            CommandId::NewUntitledFile => self.new_untitled_file(window, cx),
            CommandId::SaveFile => self.save_active_file(window, cx),
            CommandId::SaveAll => {
                let indices: Vec<usize> = (0..self.tabs.len()).collect();
                let prev = self.active_tab;
                for i in indices {
                    self.active_tab = Some(i);
                    self.save_active_file(window, cx);
                }
                self.active_tab = prev;
                cx.notify();
            }
            CommandId::CloseTab => {
                if let Some(idx) = self.active_tab {
                    self.close_tab(idx, cx);
                }
            }
            CommandId::QuickOpen => self.open_overlay(PaletteOverlayMode::QuickOpen, window, cx),
            CommandId::FindInFiles => {
                self.active_sidebar = SidebarTab::Search;
                self.sidebar_visible = true;
                self.search_input.update(cx, |st, cx| st.focus(window, cx));
                cx.notify();
            }
            CommandId::FindInFile => {
                self.in_file_find_open = !self.in_file_find_open;
                if self.in_file_find_open {
                    self.in_file_find_input.update(cx, |st, cx| st.focus(window, cx));
                }
                cx.notify();
            }
            CommandId::ShowExplorer => {
                self.active_sidebar = SidebarTab::Explorer;
                self.sidebar_visible = true;
                cx.notify();
            }
            CommandId::ShowSearch => {
                self.active_sidebar = SidebarTab::Search;
                self.sidebar_visible = true;
                cx.notify();
            }
            CommandId::ShowScm => {
                self.active_sidebar = SidebarTab::Scm;
                self.sidebar_visible = true;
                self.refresh_git_status();
                cx.notify();
            }
            CommandId::ShowExtensions => {
                self.active_sidebar = SidebarTab::Extensions;
                self.sidebar_visible = true;
                self.installed_exts = self.ext_manager.list_installed();
                cx.notify();
            }
            CommandId::ToggleSidebar => {
                self.sidebar_visible = !self.sidebar_visible;
                cx.notify();
            }
            CommandId::TogglePanel | CommandId::ToggleTerminal => {
                self.panel_visible = !self.panel_visible;
                if self.panel_visible {
                    let fh = self.terminal.read(cx).focus_handle(cx);
                    fh.focus(window, cx);
                }
                cx.notify();
            }
            CommandId::ToggleTheme => self.toggle_theme(cx),
            CommandId::OpenSettings | CommandId::ManageWorkspaceTrust => {
                self.open_settings_tab(cx);
            }
            CommandId::GitStageAll => self.run_git_stage_all(cx),
            CommandId::GitUnstageAll => self.run_git_unstage_all(cx),
            CommandId::GitCommit => self.run_git_commit(window, cx),
            CommandId::GitRefresh => {
                self.refresh_git_status();
                cx.notify();
            }
            CommandId::ToggleDiffMode => {
                self.settings.diff_side_by_side = !self.settings.diff_side_by_side;
                self.save_settings();
                cx.notify();
            }
            CommandId::ShowCommandPalette => {
                self.open_overlay(PaletteOverlayMode::Commands, window, cx);
            }
        }
    }

    fn on_global_key_down(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.folder_picker.is_some() {
            return;
        }
        let mods = ev.keystroke.modifiers;
        let key = ev.keystroke.key.as_str();

        if key == "escape" {
            if self.overlay_mode.is_some() {
                self.overlay_mode = None;
                cx.notify();
                return;
            }
            if self.in_file_find_open {
                self.in_file_find_open = false;
                cx.notify();
                return;
            }
        }

        if mods.control && mods.shift {
            match key.to_ascii_lowercase().as_str() {
                "p" => self.execute_command(CommandId::ShowCommandPalette, window, cx),
                "e" => self.execute_command(CommandId::ShowExplorer, window, cx),
                "f" => self.execute_command(CommandId::FindInFiles, window, cx),
                "g" => self.execute_command(CommandId::ShowScm, window, cx),
                "x" => self.execute_command(CommandId::ShowExtensions, window, cx),
                "s" => self.execute_command(CommandId::SaveAll, window, cx),
                _ => {}
            }
        } else if mods.control && !mods.alt {
            match key.to_ascii_lowercase().as_str() {
                "p" => self.execute_command(CommandId::QuickOpen, window, cx),
                "s" => self.execute_command(CommandId::SaveFile, window, cx),
                "n" => self.execute_command(CommandId::NewUntitledFile, window, cx),
                "o" => self.execute_command(CommandId::OpenFile, window, cx),
                "w" => self.execute_command(CommandId::CloseTab, window, cx),
                "b" => self.execute_command(CommandId::ToggleSidebar, window, cx),
                "j" => self.execute_command(CommandId::TogglePanel, window, cx),
                "`" => self.execute_command(CommandId::ToggleTerminal, window, cx),
                "," => self.execute_command(CommandId::OpenSettings, window, cx),
                "f" => self.execute_command(CommandId::FindInFile, window, cx),
                "enter" if self.active_sidebar == SidebarTab::Scm => {
                    self.execute_command(CommandId::GitCommit, window, cx);
                }
                _ => {}
            }
        }
    }

    fn trust_current_workspace(&mut self, cx: &mut Context<Self>) {
        if let Some(root) = self.workspace_root.clone() {
            let _ = self.trust_store.trust(&root);
            self.workspace_trusted = true;
            self.trust_modal_open = false;
            self.restricted_banner_dismissed = false;
            self.status_toast = Some("已信任当前工作区".to_string());
            cx.notify();
        }
    }

    fn git_badge_map(&self) -> HashMap<String, &'static str> {
        let mut map = HashMap::new();
        for c in &self.git_status.unstaged {
            map.insert(c.rel_path.replace('/', "\\").to_ascii_lowercase(), c.kind.badge());
        }
        for c in &self.git_status.staged {
            map.insert(c.rel_path.replace('/', "\\").to_ascii_lowercase(), c.kind.badge());
        }
        map
    }
}

impl Focusable for GlesWorkbench {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for GlesWorkbench {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette.clone();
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

        let show_restricted_banner =
            self.workspace_root.is_some() && !self.workspace_trusted && !self.restricted_banner_dismissed;

        div()
            .id("gles-workbench-root")
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_global_key_down))
            .size_full()
            .bg(bg)
            .text_color(text)
            .font_family("Segoe UI")
            .flex()
            .flex_col()
            .relative()
            // 1. 顶部 35px 自定义标题栏（贴顶 y=0）
            .child(self.render_titlebar(window, cx))
            // 2. 受限模式横幅（严格位于标题栏正下方，永不遮挡标题栏控制按钮）
            .when(show_restricted_banner, |d| {
                d.child(
                    div()
                        .w_full()
                        .h(px(30.0))
                        .px_4()
                        .bg(sel_bg)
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
                                .child(div().text_color(accent).child("🛡"))
                                .child(i18n::RESTRICTED_BANNER),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_3()
                                .child(
                                    div()
                                        .id("banner-trust-now")
                                        .px_2p5()
                                        .py_0p5()
                                        .rounded(px(4.0))
                                        .bg(accent)
                                        .text_color(accent_text)
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .cursor_pointer()
                                        .on_click(cx.listener(|this, _, _w, cx| {
                                            this.trust_current_workspace(cx);
                                        }))
                                        .child("信任"),
                                )
                                .child(
                                    div()
                                        .id("banner-manage")
                                        .cursor_pointer()
                                        .text_color(accent)
                                        .on_click(cx.listener(|this, _, _w, cx| {
                                            this.open_settings_tab(cx);
                                        }))
                                        .child("管理"),
                                )
                                .child(
                                    div()
                                        .id("banner-dismiss")
                                        .cursor_pointer()
                                        .text_color(muted)
                                        .on_click(cx.listener(|this, _, _w, cx| {
                                            this.restricted_banner_dismissed = true;
                                            cx.notify();
                                        }))
                                        .child("✕"),
                                ),
                        ),
                )
            })
            // 3. 主体区域（左侧 4 图标活动栏 + 可折叠侧栏 + 中央编辑/Diff + 底部终端面板）
            .child(
                div()
                    .flex_1()
                    .min_h(px(0.0))
                    .flex()
                    .flex_row()
                    .child(self.render_activity_bar(cx))
                    .when(self.sidebar_visible, |d| d.child(self.render_sidebar(cx)))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .h_full()
                            .flex()
                            .flex_col()
                            .child(div().flex_1().min_h(px(0.0)).child(self.render_editor_area(cx)))
                            .when(self.panel_visible, |d| d.child(self.render_bottom_panel(cx))),
                    ),
            )
            // 4. 底部 24px 状态栏
            .child(self.render_status_bar(cx))
            // 5. 未信任工作区启动弹窗
            .when(self.trust_modal_open, |d| {
                let folder_name = self
                    .workspace_root
                    .as_deref()
                    .map(gles_core::normalize_display_path)
                    .unwrap_or_default();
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
                                .w(px(460.0))
                                .p_5()
                                .rounded(px(10.0))
                                .bg(rail)
                                .border_1()
                                .border_color(border)
                                .flex()
                                .flex_col()
                                .gap_3()
                                .child(
                                    div()
                                        .text_base()
                                        .font_weight(gpui::FontWeight::BOLD)
                                        .child(i18n::TRUST_DIALOG_TITLE),
                                )
                                .child(
                                    div()
                                        .px_3()
                                        .py_2()
                                        .rounded(px(6.0))
                                        .bg(bg)
                                        .border_1()
                                        .border_color(border)
                                        .text_xs()
                                        .child(folder_name),
                                )
                                .child(div().text_xs().text_color(muted).child(i18n::TRUST_DIALOG_BODY))
                                .child(
                                    div()
                                        .pt_2()
                                        .flex()
                                        .justify_end()
                                        .gap_2()
                                        .child(
                                            div()
                                                .id("trust-decline-btn")
                                                .px_3()
                                                .py_1p5()
                                                .rounded(px(6.0))
                                                .border_1()
                                                .border_color(border)
                                                .bg(bg)
                                                .text_xs()
                                                .cursor_pointer()
                                                .hover(|s| s.bg(hover_bg))
                                                .on_click(cx.listener(|this, _, _w, cx| {
                                                    this.trust_modal_open = false;
                                                    this.workspace_trusted = false;
                                                    cx.notify();
                                                }))
                                                .child(i18n::TRUST_DECLINE),
                                        )
                                        .child(
                                            div()
                                                .id("trust-accept-btn")
                                                .px_3()
                                                .py_1p5()
                                                .rounded(px(6.0))
                                                .bg(accent)
                                                .text_color(accent_text)
                                                .text_xs()
                                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                                .cursor_pointer()
                                                .on_click(cx.listener(|this, _, _w, cx| {
                                                    this.trust_current_workspace(cx);
                                                }))
                                                .child(i18n::TRUST_ACCEPT),
                                        ),
                                ),
                        ),
                )
            })
            // 6. 命令面板 / 快速打开文件浮层
            .when_some(self.overlay_mode, |d, mode| {
                d.child(self.render_command_overlay(mode, cx))
            })
            // 7. 纯 Rust GPUI 自绘目录/文件选择器浮层
            .when_some(self.folder_picker.clone(), |d, picker| {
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
                                .w(px(840.0))
                                .h(px(560.0))
                                .rounded(px(10.0))
                                .overflow_hidden()
                                .border_1()
                                .border_color(border)
                                .bg(bg)
                                .child(picker),
                        ),
                )
            })
            // 轻提示条
            .when_some(self.status_toast.clone(), |d, msg| {
                d.child(
                    div()
                        .absolute()
                        .bottom(px(34.0))
                        .right(px(16.0))
                        .px_3()
                        .py_1p5()
                        .rounded(px(6.0))
                        .bg(rail)
                        .border_1()
                        .border_color(if msg.contains("失败") || msg.contains("错误") {
                            danger
                        } else {
                            accent
                        })
                        .text_xs()
                        .flex()
                        .items_center()
                        .gap_3()
                        .child(msg)
                        .child(
                            div()
                                .id("toast-close")
                                .cursor_pointer()
                                .text_color(muted)
                                .on_click(cx.listener(|this, _, _w, cx| {
                                    this.status_toast = None;
                                    cx.notify();
                                }))
                                .child("✕"),
                        ),
                )
            })
    }
}

impl GlesWorkbench {
    fn render_titlebar(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = &self.palette;
        let rail = to_hsla(p.rail);
        let bg = to_hsla(p.paper);
        let border = to_hsla(p.line);
        let text = to_hsla(p.text);
        let muted = to_hsla(p.text_muted);
        let accent = to_hsla(p.accent);
        let hover_bg = to_hsla(p.surface_hover);
        let danger = to_hsla(p.danger);

        let center_label = self
            .workspace_root
            .as_deref()
            .and_then(|r| r.file_name())
            .and_then(|s| s.to_str())
            .map(|name| format!("🔍  {name}  (Ctrl+P 转到文件)"))
            .unwrap_or_else(|| "🔍  GlesCode  (Ctrl+Shift+P 命令面板)".to_string());

        let tool_btn = |id: &'static str, label: &'static str, cmd: CommandId, cx: &mut Context<Self>| {
            div()
                .id(id)
                .px_2()
                .h(px(26.0))
                .rounded(px(5.0))
                .flex()
                .items_center()
                .justify_center()
                .text_xs()
                .text_color(text)
                .cursor_pointer()
                .hover(|s| s.bg(hover_bg))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.execute_command(cmd, window, cx);
                }))
                .child(label)
        };

        let is_max = window.is_maximized();

        div()
            .w_full()
            .h(px(35.0))
            .bg(rail)
            .border_b_1()
            .border_color(border)
            .px_3()
            .flex()
            .items_center()
            .justify_between()
            .gap_3()
            // 左侧品牌标记
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .w(px(18.0))
                            .h(px(18.0))
                            .rounded(px(4.0))
                            .bg(accent)
                            .text_color(to_hsla(p.accent_text))
                            .text_xs()
                            .font_weight(gpui::FontWeight::BOLD)
                            .flex()
                            .items_center()
                            .justify_center()
                            .child("G"),
                    )
                    .child(
                        div()
                            .text_sm()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child("GlesCode"),
                    ),
            )
            // 居中命令中心条
            .child(
                div()
                    .id("gles-command-center")
                    .w(px(360.0))
                    .h(px(24.0))
                    .px_3()
                    .rounded(px(7.0))
                    .bg(bg)
                    .border_1()
                    .border_color(border)
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_xs()
                    .text_color(muted)
                    .cursor_pointer()
                    .hover(|s| s.border_color(accent).text_color(text))
                    .on_click(cx.listener(|this, _, window, cx| {
                        let mode = if this.workspace_root.is_some() {
                            PaletteOverlayMode::QuickOpen
                        } else {
                            PaletteOverlayMode::Commands
                        };
                        this.open_overlay(mode, window, cx);
                    }))
                    .child(center_label),
            )
            // 右侧 6 快捷工具 + 原生窗口按钮
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(tool_btn("tb-open-folder", "📁", CommandId::OpenFolder, cx))
                    .child(tool_btn("tb-sidebar", "◧", CommandId::ToggleSidebar, cx))
                    .child(tool_btn("tb-panel", "◫", CommandId::TogglePanel, cx))
                    .child(tool_btn("tb-term", ">_", CommandId::ToggleTerminal, cx))
                    .child(tool_btn(
                        "tb-theme",
                        if p.is_dark { "☀" } else { "☾" },
                        CommandId::ToggleTheme,
                        cx,
                    ))
                    .child(tool_btn("tb-cmd", "⌘", CommandId::ShowCommandPalette, cx))
                    .child(div().w(px(1.0)).h(px(16.0)).mx_1().bg(border))
                    .child(
                        div()
                            .id("win-min")
                            .w(px(32.0))
                            .h(px(26.0))
                            .rounded(px(4.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_xs()
                            .cursor_pointer()
                            .hover(|s| s.bg(hover_bg))
                            .on_click(|_, window, _| window.minimize_window())
                            .child("─"),
                    )
                    .child(
                        div()
                            .id("win-max")
                            .w(px(32.0))
                            .h(px(26.0))
                            .rounded(px(4.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_xs()
                            .cursor_pointer()
                            .hover(|s| s.bg(hover_bg))
                            .on_click(|_, window, _| window.zoom_window())
                            .child(if is_max { "❐" } else { "☐" }),
                    )
                    .child(
                        div()
                            .id("win-close")
                            .w(px(32.0))
                            .h(px(26.0))
                            .rounded(px(4.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_xs()
                            .cursor_pointer()
                            .hover(|s| s.bg(danger).text_color(gpui::white()))
                            .on_click(|_, window, _| window.remove_window())
                            .child("✕"),
                    ),
            )
    }

    fn render_activity_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = &self.palette;
        let rail = to_hsla(p.rail);
        let border = to_hsla(p.line);
        let text = to_hsla(p.text);
        let accent = to_hsla(p.accent);
        let sel_bg = to_hsla(p.selected);
        let hover_bg = to_hsla(p.surface_hover);

        let git_count = self.git_status.staged.len() + self.git_status.unstaged.len();

        let items = [
            (SidebarTab::Explorer, "ab-explorer", "📁", "资源管理器 (Ctrl+Shift+E)"),
            (SidebarTab::Search, "ab-search", "🔍", "全局搜索 (Ctrl+Shift+F)"),
            (SidebarTab::Scm, "ab-scm", "⎇", "源代码管理 (Ctrl+Shift+G)"),
            (SidebarTab::Extensions, "ab-ext", "❖", "扩展 (Ctrl+Shift+X)"),
        ];

        div()
            .w(px(48.0))
            .h_full()
            .bg(rail)
            .border_r_1()
            .border_color(border)
            .py_2()
            .flex()
            .flex_col()
            .items_center()
            .gap_1p5()
            .children(items.into_iter().map(|(tab, id, icon, _tip)| {
                let active = self.sidebar_visible && self.active_sidebar == tab;
                div()
                    .id(id)
                    .w(px(38.0))
                    .h(px(38.0))
                    .rounded(px(7.0))
                    .relative()
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .bg(if active { sel_bg } else { gpui::transparent_black() })
                    .text_color(if active { accent } else { text })
                    .hover(|s| s.bg(if active { sel_bg } else { hover_bg }))
                    .on_click(cx.listener(move |this, _, _window, cx| {
                        if this.sidebar_visible && this.active_sidebar == tab {
                            this.sidebar_visible = false;
                        } else {
                            this.active_sidebar = tab;
                            this.sidebar_visible = true;
                            if tab == SidebarTab::Scm {
                                this.refresh_git_status();
                            } else if tab == SidebarTab::Extensions {
                                this.installed_exts = this.ext_manager.list_installed();
                            }
                        }
                        cx.notify();
                    }))
                    .child(div().text_base().child(icon))
                    .when(tab == SidebarTab::Scm && git_count > 0, |d| {
                        d.child(
                            div()
                                .absolute()
                                .bottom(px(2.0))
                                .right(px(2.0))
                                .px_1()
                                .rounded(px(6.0))
                                .bg(accent)
                                .text_color(to_hsla(p.accent_text))
                                .text_size(px(10.0))
                                .font_weight(gpui::FontWeight::BOLD)
                                .child(git_count.to_string()),
                        )
                    })
            }))
    }

    fn render_sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = &self.palette;
        let rail = to_hsla(p.rail);
        let border = to_hsla(p.line);
        let text = to_hsla(p.text);

        let header_title = match self.active_sidebar {
            SidebarTab::Explorer => i18n::SIDEBAR_EXPLORER,
            SidebarTab::Search => i18n::SIDEBAR_SEARCH,
            SidebarTab::Scm => i18n::SIDEBAR_SCM,
            SidebarTab::Extensions => i18n::SIDEBAR_EXTENSIONS,
        };

        div()
            .w(px(self.settings.sidebar_width.clamp(200.0, 420.0)))
            .h_full()
            .bg(rail)
            .border_r_1()
            .border_color(border)
            .flex()
            .flex_col()
            .child(
                div()
                    .h(px(34.0))
                    .px_3()
                    .border_b_1()
                    .border_color(border)
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_xs()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(text)
                            .child(header_title),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .min_h(px(0.0))
                    .child(match self.active_sidebar {
                        SidebarTab::Explorer => self.render_explorer_sidebar(cx).into_any_element(),
                        SidebarTab::Search => self.render_search_sidebar(cx).into_any_element(),
                        SidebarTab::Scm => self.render_scm_sidebar(cx).into_any_element(),
                        SidebarTab::Extensions => self.render_extensions_sidebar(cx).into_any_element(),
                    }),
            )
    }

    fn render_explorer_sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = &self.palette;
        let bg = to_hsla(p.paper);
        let border = to_hsla(p.line);
        let text = to_hsla(p.text);
        let muted = to_hsla(p.text_muted);
        let accent = to_hsla(p.accent);
        let accent_text = to_hsla(p.accent_text);
        let hover_bg = to_hsla(p.surface_hover);

        let Some(root) = self.workspace_root.clone() else {
            return div()
                .p_4()
                .flex()
                .flex_col()
                .gap_3()
                .child(div().text_xs().text_color(muted).child("尚未打开文件夹。"))
                .child(
                    div()
                        .id("explorer-empty-open-folder")
                        .px_3()
                        .py_2()
                        .rounded(px(6.0))
                        .bg(accent)
                        .text_color(accent_text)
                        .text_xs()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_center()
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.execute_command(CommandId::OpenFolder, window, cx);
                        }))
                        .child("打开文件夹"),
                );
        };

        let badges = self.git_badge_map();
        let root_name = root
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("项目")
            .to_string();
        let root_for_file = root.clone();
        let root_for_dir = root.clone();

        div()
            .size_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .px_3()
                    .py_1p5()
                    .border_b_1()
                    .border_color(border)
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_xs()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child(root_name),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .child(
                                div()
                                    .id("exp-new-file")
                                    .px_1p5()
                                    .py_0p5()
                                    .rounded(px(4.0))
                                    .text_xs()
                                    .cursor_pointer()
                                    .hover(|s| s.bg(hover_bg))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.new_item_creating = Some((root_for_file.clone(), false));
                                        this.new_item_input.update(cx, |st, cx| st.focus(window, cx));
                                        cx.notify();
                                    }))
                                    .child("+文件"),
                            )
                            .child(
                                div()
                                    .id("exp-new-dir")
                                    .px_1p5()
                                    .py_0p5()
                                    .rounded(px(4.0))
                                    .text_xs()
                                    .cursor_pointer()
                                    .hover(|s| s.bg(hover_bg))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.new_item_creating = Some((root_for_dir.clone(), true));
                                        this.new_item_input.update(cx, |st, cx| st.focus(window, cx));
                                        cx.notify();
                                    }))
                                    .child("+目录"),
                            )
                            .child(
                                div()
                                    .id("exp-refresh")
                                    .px_1p5()
                                    .py_0p5()
                                    .rounded(px(4.0))
                                    .text_xs()
                                    .cursor_pointer()
                                    .hover(|s| s.bg(hover_bg))
                                    .on_click(cx.listener(|this, _, _w, cx| {
                                        this.rebuild_file_tree();
                                        this.refresh_git_status();
                                        cx.notify();
                                    }))
                                    .child("↻"),
                            ),
                    ),
            )
            .when(self.new_item_creating.is_some(), |d| {
                d.child(
                    div()
                        .p_2()
                        .bg(bg)
                        .border_b_1()
                        .border_color(border)
                        .child(Input::new(&self.new_item_input)),
                )
            })
            .child(
                div()
                    .id("explorer-tree-scroll")
                    .flex_1()
                    .p_1p5()
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .gap_0p5()
                    .children(self.tree_rows.iter().enumerate().map(|(i, row)| {
                        let path = row.path.clone();
                        let is_dir = row.is_dir;
                        let rel_key = path
                            .strip_prefix(&root)
                            .unwrap_or(&path)
                            .to_string_lossy()
                            .replace('/', "\\")
                            .to_ascii_lowercase();
                        let badge = badges.get(&rel_key).copied();
                        let prefix = if is_dir {
                            if row.expanded { "▾ 📁" } else { "▸ 📁" }
                        } else {
                            "   📄"
                        };
                        div()
                            .id(("tree-row", i))
                            .pl(px(8.0 + row.depth as f32 * 14.0))
                            .pr_2()
                            .py_1()
                            .rounded(px(5.0))
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .justify_between()
                            .text_xs()
                            .hover(|s| s.bg(hover_bg))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                if is_dir {
                                    if this.expanded_dirs.contains(&path) {
                                        this.expanded_dirs.remove(&path);
                                    } else {
                                        this.expanded_dirs.insert(path.clone());
                                    }
                                    this.rebuild_file_tree();
                                    cx.notify();
                                } else {
                                    this.open_file_path(&path, window, cx);
                                }
                            }))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1p5()
                                    .child(div().text_color(muted).child(prefix))
                                    .child(div().text_color(text).child(row.name.clone())),
                            )
                            .when_some(badge, |d, b| {
                                d.child(
                                    div()
                                        .text_xs()
                                        .font_weight(gpui::FontWeight::BOLD)
                                        .text_color(to_hsla(p.modified))
                                        .child(b),
                                )
                            })
                    })),
            )
    }

    fn render_search_sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = &self.palette;
        let bg = to_hsla(p.paper);
        let border = to_hsla(p.line);
        let text = to_hsla(p.text);
        let muted = to_hsla(p.text_muted);
        let accent = to_hsla(p.accent);
        let accent_text = to_hsla(p.accent_text);
        let hover_bg = to_hsla(p.surface_hover);

        let opt_btn = |id: &'static str, label: &'static str, active: bool| {
            div()
                .id(id)
                .px_2()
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

        div()
            .size_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .p_2p5()
                    .border_b_1()
                    .border_color(border)
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(Input::new(&self.search_input))
                    .child(Input::new(&self.replace_input))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_1()
                            .child(
                                div()
                                    .flex()
                                    .gap_1()
                                    .child(opt_btn("sr-case", "Aa", self.search_opts.case_sensitive).on_click(
                                        cx.listener(|this, _, _w, cx| {
                                            this.search_opts.case_sensitive = !this.search_opts.case_sensitive;
                                            this.run_global_search(cx);
                                        }),
                                    ))
                                    .child(opt_btn("sr-word", "全词", self.search_opts.whole_word).on_click(
                                        cx.listener(|this, _, _w, cx| {
                                            this.search_opts.whole_word = !this.search_opts.whole_word;
                                            this.run_global_search(cx);
                                        }),
                                    ))
                                    .child(opt_btn("sr-regex", ".*", self.search_opts.use_regex).on_click(
                                        cx.listener(|this, _, _w, cx| {
                                            this.search_opts.use_regex = !this.search_opts.use_regex;
                                            this.run_global_search(cx);
                                        }),
                                    )),
                            )
                            .child(
                                div()
                                    .id("sr-replace-all")
                                    .px_2()
                                    .py_0p5()
                                    .rounded(px(4.0))
                                    .bg(accent)
                                    .text_color(accent_text)
                                    .text_xs()
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _w, cx| {
                                        this.run_global_replace(cx);
                                    }))
                                    .child("全部替换"),
                            ),
                    )
                    .when_some(self.search_status.clone(), |d, st| {
                        d.child(div().text_xs().text_color(muted).child(st))
                    }),
            )
            .child(
                div()
                    .id("search-results-scroll")
                    .flex_1()
                    .p_1p5()
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .children(self.search_hits.iter().enumerate().map(|(i, hit)| {
                        let path = hit.path.clone();
                        div()
                            .id(("search-hit", i))
                            .p_1p5()
                            .rounded(px(5.0))
                            .cursor_pointer()
                            .hover(|s| s.bg(hover_bg))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.open_file_path(&path, window, cx);
                            }))
                            .flex()
                            .flex_col()
                            .gap_0p5()
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(accent)
                                    .child(format!("{}:{}", hit.relative_path, hit.line_number)),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(text)
                                    .child(hit.line_text.trim().to_string()),
                            )
                    })),
            )
    }

    fn render_scm_sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = &self.palette;
        let bg = to_hsla(p.paper);
        let border = to_hsla(p.line);
        let text = to_hsla(p.text);
        let muted = to_hsla(p.text_muted);
        let accent = to_hsla(p.accent);
        let accent_text = to_hsla(p.accent_text);
        let hover_bg = to_hsla(p.surface_hover);

        let Some(repo_root) = self.git_status.repo_root.clone() else {
            return div()
                .p_4()
                .text_xs()
                .text_color(muted)
                .child("当前打开的文件夹不是 Git 仓库。");
        };

        div()
            .size_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .p_2p5()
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
                            .text_xs()
                            .child(div().text_color(accent).child(format!("⎇ {}", self.git_status.branch)))
                            .child(
                                div()
                                    .flex()
                                    .gap_1()
                                    .child(
                                        div()
                                            .id("scm-stage-all")
                                            .px_2()
                                            .py_0p5()
                                            .rounded(px(4.0))
                                            .border_1()
                                            .border_color(border)
                                            .bg(bg)
                                            .cursor_pointer()
                                            .hover(|s| s.bg(hover_bg))
                                            .on_click(cx.listener(|this, _, _w, cx| {
                                                this.run_git_stage_all(cx);
                                            }))
                                            .child("全部暂存"),
                                    )
                                    .child(
                                        div()
                                            .id("scm-refresh")
                                            .px_2()
                                            .py_0p5()
                                            .rounded(px(4.0))
                                            .border_1()
                                            .border_color(border)
                                            .bg(bg)
                                            .cursor_pointer()
                                            .hover(|s| s.bg(hover_bg))
                                            .on_click(cx.listener(|this, _, _w, cx| {
                                                this.refresh_git_status();
                                                cx.notify();
                                            }))
                                            .child("↻"),
                                    ),
                            ),
                    )
                    .child(Input::new(&self.commit_input))
                    .child(
                        div()
                            .id("scm-commit-btn")
                            .py_1p5()
                            .rounded(px(6.0))
                            .bg(accent)
                            .text_color(accent_text)
                            .text_xs()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_center()
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.run_git_commit(window, cx);
                            }))
                            .child("提交 (Ctrl+Enter)"),
                    ),
            )
            .child(
                div()
                    .id("scm-list-scroll")
                    .flex_1()
                    .p_2()
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .when(!self.git_status.staged.is_empty(), |d| {
                        let root_unstage = repo_root.clone();
                        d.child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_1()
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(muted)
                                        .child(format!("暂存的更改 ({})", self.git_status.staged.len())),
                                )
                                .children(self.git_status.staged.iter().enumerate().map(|(i, c)| {
                                    let rel = c.rel_path.clone();
                                    let rel_btn = rel.clone();
                                    let r = root_unstage.clone();
                                    div()
                                        .id(("scm-staged", i))
                                        .px_2()
                                        .py_1()
                                        .rounded(px(5.0))
                                        .cursor_pointer()
                                        .hover(|s| s.bg(hover_bg))
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .text_xs()
                                        .on_click(cx.listener(move |this, _, _w, cx| {
                                            this.open_diff_tab(&rel, true, cx);
                                        }))
                                        .child(div().text_color(text).child(c.rel_path.clone()))
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap_2()
                                                .child(
                                                    div()
                                                        .id(("scm-unstage-one", i))
                                                        .px_1()
                                                        .text_color(muted)
                                                        .hover(|s| s.text_color(text))
                                                        .on_click(cx.listener(move |this, _, _w, cx| {
                                                            let _ = gles_git::unstage_file(&r, &rel_btn);
                                                            this.refresh_git_status();
                                                            cx.notify();
                                                        }))
                                                        .child("−"),
                                                )
                                                .child(
                                                    div()
                                                        .font_weight(gpui::FontWeight::BOLD)
                                                        .text_color(to_hsla(p.added))
                                                        .child(c.kind.badge()),
                                                ),
                                        )
                                })),
                        )
                    })
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(muted)
                                    .child(format!("更改 ({})", self.git_status.unstaged.len())),
                            )
                            .when(self.git_status.unstaged.is_empty(), |d| {
                                d.child(div().text_xs().text_color(muted).child("工作区干净"))
                            })
                            .children(self.git_status.unstaged.iter().enumerate().map(|(i, c)| {
                                let rel = c.rel_path.clone();
                                let rel_stage = rel.clone();
                                let r = repo_root.clone();
                                div()
                                    .id(("scm-unstaged", i))
                                    .px_2()
                                    .py_1()
                                    .rounded(px(5.0))
                                    .cursor_pointer()
                                    .hover(|s| s.bg(hover_bg))
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .text_xs()
                                    .on_click(cx.listener(move |this, _, _w, cx| {
                                        this.open_diff_tab(&rel, false, cx);
                                    }))
                                    .child(div().text_color(text).child(c.rel_path.clone()))
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_2()
                                            .child(
                                                div()
                                                    .id(("scm-stage-one", i))
                                                    .px_1()
                                                    .text_color(muted)
                                                    .hover(|s| s.text_color(text))
                                                    .on_click(cx.listener(move |this, _, _w, cx| {
                                                        let _ = gles_git::stage_file(&r, &rel_stage);
                                                        this.refresh_git_status();
                                                        cx.notify();
                                                    }))
                                                    .child("+"),
                                            )
                                            .child(
                                                div()
                                                    .font_weight(gpui::FontWeight::BOLD)
                                                    .text_color(to_hsla(p.modified))
                                                    .child(c.kind.badge()),
                                            ),
                                    )
                            })),
                    )
                    .child(
                        div()
                            .pt_2()
                            .border_t_1()
                            .border_color(border)
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .id("scm-toggle-history")
                                    .cursor_pointer()
                                    .text_xs()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(muted)
                                    .on_click(cx.listener(|this, _, _w, cx| {
                                        this.show_commit_history = !this.show_commit_history;
                                        cx.notify();
                                    }))
                                    .child(if self.show_commit_history {
                                        "▾ 提交历史"
                                    } else {
                                        "▸ 提交历史"
                                    }),
                            )
                            .when(self.show_commit_history, |d| {
                                d.children(self.git_status.commits.iter().map(|c| {
                                    div()
                                        .px_2()
                                        .py_1()
                                        .rounded(px(4.0))
                                        .flex()
                                        .flex_col()
                                        .gap_0p5()
                                        .child(div().text_xs().text_color(text).child(c.summary.clone()))
                                        .child(
                                            div()
                                                .text_size(px(11.0))
                                                .text_color(muted)
                                                .child(format!(
                                                    "{} · {} · {}",
                                                    c.short_hash, c.author, c.relative_date
                                                )),
                                        )
                                }))
                            }),
                    ),
            )
    }

    fn render_extensions_sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = &self.palette;
        let bg = to_hsla(p.paper);
        let border = to_hsla(p.line);
        let text = to_hsla(p.text);
        let muted = to_hsla(p.text_muted);
        let accent = to_hsla(p.accent);
        let accent_text = to_hsla(p.accent_text);
        let hover_bg = to_hsla(p.surface_hover);

        let ext_themes = self.ext_manager.load_installed_themes();

        div()
            .size_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .p_2p5()
                    .border_b_1()
                    .border_color(border)
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(Input::new(&self.ext_search_input))
                    .child(
                        div()
                            .id("ext-install-local")
                            .py_1p5()
                            .px_2()
                            .rounded(px(6.0))
                            .bg(accent)
                            .text_color(accent_text)
                            .text_xs()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_center()
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.open_zed_ext_dir_picker(window, cx);
                            }))
                            .child("安装本地 Zed WASM 扩展..."),
                    )
                    .when_some(self.ext_status.clone(), |d, st| {
                        d.child(div().text_xs().text_color(muted).child(st))
                    }),
            )
            .child(
                div()
                    .id("ext-scroll")
                    .flex_1()
                    .p_2()
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1p5()
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(muted)
                                    .child(format!("已安装 ({})", self.installed_exts.len())),
                            )
                            .when(self.installed_exts.is_empty(), |d| {
                                d.child(
                                    div()
                                        .text_xs()
                                        .text_color(muted)
                                        .child("尚未安装 Zed WASM 扩展。内置已包含 20+ 主流语言 Tree-sitter 语法高亮与深浅主题。"),
                                )
                            })
                            .children(self.installed_exts.iter().enumerate().map(|(i, ext)| {
                                let ext_id = ext.manifest.id.clone();
                                div()
                                    .p_2()
                                    .rounded(px(6.0))
                                    .bg(bg)
                                    .border_1()
                                    .border_color(border)
                                    .flex()
                                    .flex_col()
                                    .gap_1()
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .justify_between()
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                                    .child(format!("{} v{}", ext.manifest.name, ext.manifest.version)),
                                            )
                                            .child(
                                                div()
                                                    .id(("ext-uninst", i))
                                                    .px_1p5()
                                                    .py_0p5()
                                                    .rounded(px(4.0))
                                                    .text_size(px(11.0))
                                                    .text_color(to_hsla(p.danger))
                                                    .cursor_pointer()
                                                    .hover(|s| s.bg(hover_bg))
                                                    .on_click(cx.listener(move |this, _, _w, cx| {
                                                        let _ = this.ext_manager.uninstall(&ext_id);
                                                        this.installed_exts = this.ext_manager.list_installed();
                                                        cx.notify();
                                                    }))
                                                    .child("卸载"),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.0))
                                            .text_color(muted)
                                            .child(ext.manifest.description.clone()),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.0))
                                            .text_color(accent)
                                            .child(format!(
                                                "{} · {} 主题 · {} 语法",
                                                if ext.has_wasm { "WASM" } else { "声明式" },
                                                ext.theme_files.len(),
                                                ext.grammar_names.len()
                                            )),
                                    )
                            })),
                    )
                    .when(!ext_themes.is_empty(), |d| {
                        d.child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_1()
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(muted)
                                        .child("扩展主题"),
                                )
                                .children(ext_themes.into_iter().enumerate().map(|(i, pal)| {
                                    let name = pal.name.clone();
                                    div()
                                        .id(("ext-theme-apply", i))
                                        .px_2()
                                        .py_1()
                                        .rounded(px(5.0))
                                        .bg(bg)
                                        .border_1()
                                        .border_color(border)
                                        .text_xs()
                                        .cursor_pointer()
                                        .hover(|s| s.border_color(accent))
                                        .on_click(cx.listener(move |this, _, _w, cx| {
                                            this.settings.custom_theme_name = Some(pal.name.clone());
                                            this.save_settings();
                                            this.apply_theme(pal.clone(), cx);
                                        }))
                                        .child(format!("应用主题：{name}"))
                                })),
                        )
                    })
                    .when(!self.registry_exts.is_empty(), |d| {
                        d.child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_1p5()
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(muted)
                                        .child(format!("Zed 扩展索引 ({})", self.registry_exts.len())),
                                )
                                .children(self.registry_exts.iter().take(25).map(|reg| {
                                    div()
                                        .p_2()
                                        .rounded(px(6.0))
                                        .bg(bg)
                                        .border_1()
                                        .border_color(border)
                                        .flex()
                                        .flex_col()
                                        .gap_0p5()
                                        .child(
                                            div()
                                                .text_xs()
                                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                                .text_color(text)
                                                .child(format!("{} v{}", reg.name, reg.version)),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(11.0))
                                                .text_color(muted)
                                                .child(reg.description.clone()),
                                        )
                                })),
                        )
                    }),
            )
    }

    fn render_editor_area(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = &self.palette;
        let bg = to_hsla(p.paper);
        let rail = to_hsla(p.rail);
        let border = to_hsla(p.line);
        let text = to_hsla(p.text);
        let muted = to_hsla(p.text_muted);
        let accent = to_hsla(p.accent);
        let hover_bg = to_hsla(p.surface_hover);

        if self.tabs.is_empty() {
            return self.render_welcome_screen(cx).into_any_element();
        }

        let active_idx = self.active_tab.unwrap_or(0).min(self.tabs.len() - 1);
        let is_diff = matches!(self.tabs[active_idx].kind, OpenTabKind::Diff { .. });

        div()
            .size_full()
            .bg(bg)
            .flex()
            .flex_col()
            // 标签栏
            .child(
                div()
                    .h(px(34.0))
                    .bg(rail)
                    .border_b_1()
                    .border_color(border)
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .h_full()
                            .overflow_x_hidden()
                            .children(self.tabs.iter().enumerate().map(|(i, tab)| {
                                let active = i == active_idx;
                                let dirty = tab.is_dirty();
                                div()
                                    .id(("ed-tab", tab.id))
                                    .h_full()
                                    .px_3()
                                    .border_r_1()
                                    .border_color(border)
                                    .when(active, |d| d.border_t_2().border_color(accent))
                                    .bg(if active { bg } else { rail })
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .cursor_pointer()
                                    .text_xs()
                                    .text_color(if active { text } else { muted })
                                    .on_click(cx.listener(move |this, _, _w, cx| {
                                        this.active_tab = Some(i);
                                        cx.notify();
                                    }))
                                    .child(
                                        div()
                                            .when(active, |d| d.font_weight(gpui::FontWeight::SEMIBOLD))
                                            .child(tab.title()),
                                    )
                                    .when(dirty, |d| {
                                        d.child(div().w(px(7.0)).h(px(7.0)).rounded_full().bg(accent))
                                    })
                                    .child(
                                        div()
                                            .id(("ed-tab-close", tab.id))
                                            .px_1()
                                            .rounded(px(3.0))
                                            .hover(|s| s.bg(hover_bg))
                                            .on_click(cx.listener(move |this, _, _w, cx| {
                                                this.close_tab(i, cx);
                                                cx.stop_propagation();
                                            }))
                                            .child("✕"),
                                    )
                            })),
                    )
                    .when(is_diff, |d| {
                        d.child(
                            div()
                                .id("diff-mode-toggle")
                                .mr_3()
                                .px_2()
                                .py_0p5()
                                .rounded(px(4.0))
                                .border_1()
                                .border_color(border)
                                .bg(bg)
                                .text_xs()
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.execute_command(CommandId::ToggleDiffMode, window, cx);
                                }))
                                .child(if self.settings.diff_side_by_side {
                                    "并排视图"
                                } else {
                                    "内联视图"
                                }),
                        )
                    }),
            )
            // 页内查找与替换栏 (Ctrl+F)
            .when(
                self.in_file_find_open && matches!(self.tabs[active_idx].kind, OpenTabKind::Code { .. }),
                |d| {
                    d.child(
                        div()
                            .px_3()
                            .py_1p5()
                            .bg(rail)
                            .border_b_1()
                            .border_color(border)
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(div().w(px(220.0)).child(Input::new(&self.in_file_find_input)))
                            .child(div().w(px(220.0)).child(Input::new(&self.in_file_replace_input)))
                            .child(
                                div()
                                    .id("in-file-replace-all")
                                    .px_2p5()
                                    .py_1()
                                    .rounded(px(5.0))
                                    .bg(accent)
                                    .text_color(to_hsla(p.accent_text))
                                    .text_xs()
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.execute_in_file_replace_all(window, cx);
                                    }))
                                    .child("全部替换"),
                            )
                            .when_some(self.in_file_find_status.clone(), |el, st| {
                                el.child(div().text_xs().text_color(muted).child(st))
                            })
                            .child(
                                div()
                                    .id("in-file-find-close")
                                    .ml_auto()
                                    .cursor_pointer()
                                    .text_xs()
                                    .text_color(muted)
                                    .on_click(cx.listener(|this, _, _w, cx| {
                                        this.in_file_find_open = false;
                                        cx.notify();
                                    }))
                                    .child("✕"),
                            ),
                    )
                },
            )
            // 主编辑/Diff/设置内容区
            .child(div().flex_1().min_h(px(0.0)).child(match &self.tabs[active_idx].kind {
                OpenTabKind::Code { editor, .. } => div()
                    .size_full()
                    .font_family(self.settings.editor_font_family.clone())
                    .text_size(px(self.settings.editor_font_size))
                    .child(Editor::new(editor).h(gpui::relative(1.0)).appearance(false).bordered(false))
                    .into_any_element(),
                OpenTabKind::Diff { diff, .. } => render_diff_view(
                    diff,
                    self.settings.diff_side_by_side,
                    &self.palette,
                    &self.settings.editor_font_family,
                    self.settings.editor_font_size,
                ),
                OpenTabKind::Settings => self.render_settings_view(cx).into_any_element(),
            }))
            .into_any_element()
    }

    fn render_welcome_screen(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = &self.palette;
        let bg = to_hsla(p.paper);
        let rail = to_hsla(p.rail);
        let border = to_hsla(p.line);
        let text = to_hsla(p.text);
        let muted = to_hsla(p.text_muted);
        let accent = to_hsla(p.accent);
        let tint = to_hsla_alpha(p.accent, 0.12);

        let is_no_folder = self.workspace_root.is_none();
        let actions: [(&'static str, &'static str, &'static str, CommandId); 4] = if is_no_folder {
            [
                ("📁", "打开文件夹", "Ctrl+K Ctrl+O", CommandId::OpenFolder),
                ("📄", "新建文件", "Ctrl+N", CommandId::NewUntitledFile),
                ("📂", "打开文件", "Ctrl+O", CommandId::OpenFile),
                (">_", "切换终端", "Ctrl+`", CommandId::ToggleTerminal),
            ]
        } else {
            [
                ("📄", "转到文件", "Ctrl+P", CommandId::QuickOpen),
                ("🔍", "全局搜索", "Ctrl+Shift+F", CommandId::FindInFiles),
                ("⎇", "查看更改", "Ctrl+Shift+G", CommandId::ShowScm),
                (">_", "切换终端", "Ctrl+`", CommandId::ToggleTerminal),
            ]
        };

        div()
            .size_full()
            .bg(bg)
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .w(px(330.0))
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .mb_3()
                            .flex()
                            .items_center()
                            .justify_center()
                            .gap_3()
                            .child(
                                div()
                                    .w(px(42.0))
                                    .h(px(42.0))
                                    .rounded(px(9.0))
                                    .bg(accent)
                                    .text_color(to_hsla(p.accent_text))
                                    .text_2xl()
                                    .font_weight(gpui::FontWeight::BOLD)
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child("G"),
                            )
                            .child(
                                div()
                                    .text_size(px(34.0))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(text)
                                    .child("GlesCode"),
                            ),
                    )
                    .when(is_no_folder, |d| {
                        d.child(
                            div()
                                .mb_4()
                                .text_center()
                                .text_xs()
                                .text_color(muted)
                                .child(i18n::WELCOME_SUBTITLE),
                        )
                    })
                    .children(actions.into_iter().enumerate().map(|(i, (ico, label, kbd, cmd))| {
                        div()
                            .id(("welcome-act", i))
                            .h(px(44.0))
                            .px_3()
                            .rounded(px(8.0))
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .justify_between()
                            .hover(|s| s.bg(tint))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.execute_command(cmd, window, cx);
                            }))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_3()
                                    .child(div().text_color(accent).child(ico))
                                    .child(div().text_sm().text_color(text).child(label)),
                            )
                            .child(
                                div()
                                    .px_2()
                                    .py_0p5()
                                    .rounded(px(5.0))
                                    .bg(rail)
                                    .border_1()
                                    .border_color(border)
                                    .text_xs()
                                    .text_color(muted)
                                    .child(kbd),
                            )
                    })),
            )
    }

    fn render_settings_view(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = &self.palette;
        let bg = to_hsla(p.paper);
        let rail = to_hsla(p.rail);
        let border = to_hsla(p.line);
        let text = to_hsla(p.text);
        let muted = to_hsla(p.text_muted);
        let accent = to_hsla(p.accent);
        let accent_text = to_hsla(p.accent_text);

        let mode_btn = |id: &'static str, label: &'static str, mode: ThemeMode, cx: &mut Context<Self>| {
            let active = self.settings.theme_mode == mode && self.settings.custom_theme_name.is_none();
            div()
                .id(id)
                .px_3()
                .py_1p5()
                .rounded(px(6.0))
                .border_1()
                .border_color(if active { accent } else { border })
                .bg(if active { accent } else { bg })
                .text_color(if active { accent_text } else { text })
                .text_xs()
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _w, cx| this.set_theme_mode(mode, cx)))
                .child(label)
        };

        div()
            .id("settings-scroll")
            .size_full()
            .bg(bg)
            .p_6()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap_5()
            .child(
                div()
                    .text_lg()
                    .font_weight(gpui::FontWeight::BOLD)
                    .child("GlesCode 设置与工作区信任"),
            )
            .child(
                div()
                    .p_4()
                    .rounded(px(8.0))
                    .bg(rail)
                    .border_1()
                    .border_color(border)
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(div().text_sm().font_weight(gpui::FontWeight::SEMIBOLD).child("外观主题"))
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .child(mode_btn("set-theme-sys", "跟随系统", ThemeMode::System, cx))
                            .child(mode_btn("set-theme-light", "现代浅色", ThemeMode::Light, cx))
                            .child(mode_btn("set-theme-dark", "现代深色", ThemeMode::Dark, cx)),
                    ),
            )
            .child(
                div()
                    .p_4()
                    .rounded(px(8.0))
                    .bg(rail)
                    .border_1()
                    .border_color(border)
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(div().text_sm().font_weight(gpui::FontWeight::SEMIBOLD).child("工作区信任管理"))
                    .child(div().text_xs().text_color(muted).child(if let Some(root) = &self.workspace_root {
                        format!(
                            "当前目录：{}（状态：{}）",
                            gles_core::normalize_display_path(root),
                            if self.workspace_trusted { "受信任" } else { "受限模式" }
                        )
                    } else {
                        "当前未打开工作区文件夹".to_string()
                    }))
                    .when(self.workspace_root.is_some(), |d| {
                        d.child(
                            div()
                                .flex()
                                .gap_2()
                                .child(
                                    div()
                                        .id("set-trust-yes")
                                        .px_3()
                                        .py_1p5()
                                        .rounded(px(6.0))
                                        .bg(accent)
                                        .text_color(accent_text)
                                        .text_xs()
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .cursor_pointer()
                                        .on_click(cx.listener(|this, _, _w, cx| {
                                            this.trust_current_workspace(cx);
                                        }))
                                        .child("信任当前文件夹"),
                                )
                                .child(
                                    div()
                                        .id("set-trust-no")
                                        .px_3()
                                        .py_1p5()
                                        .rounded(px(6.0))
                                        .border_1()
                                        .border_color(border)
                                        .bg(bg)
                                        .text_xs()
                                        .cursor_pointer()
                                        .on_click(cx.listener(|this, _, _w, cx| {
                                            if let Some(root) = this.workspace_root.clone() {
                                                let _ = this.trust_store.untrust(&root);
                                                this.workspace_trusted = false;
                                                this.restricted_banner_dismissed = false;
                                                cx.notify();
                                            }
                                        }))
                                        .child("撤销信任（切换为受限模式）"),
                                ),
                        )
                    }),
            )
            .child(
                div()
                    .p_4()
                    .rounded(px(8.0))
                    .bg(rail)
                    .border_1()
                    .border_color(border)
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(div().text_sm().font_weight(gpui::FontWeight::SEMIBOLD).child("编辑器与 Diff"))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_3()
                            .text_xs()
                            .child(format!("字体：{} / {}px", self.settings.editor_font_family, self.settings.editor_font_size))
                            .child(
                                div()
                                    .id("set-font-dec")
                                    .px_2()
                                    .py_0p5()
                                    .rounded(px(4.0))
                                    .border_1()
                                    .border_color(border)
                                    .bg(bg)
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _w, cx| {
                                        this.settings.editor_font_size = (this.settings.editor_font_size - 1.0).max(11.0);
                                        this.save_settings();
                                        cx.notify();
                                    }))
                                    .child("A-"),
                            )
                            .child(
                                div()
                                    .id("set-font-inc")
                                    .px_2()
                                    .py_0p5()
                                    .rounded(px(4.0))
                                    .border_1()
                                    .border_color(border)
                                    .bg(bg)
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _w, cx| {
                                        this.settings.editor_font_size = (this.settings.editor_font_size + 1.0).min(24.0);
                                        this.save_settings();
                                        cx.notify();
                                    }))
                                    .child("A+"),
                            ),
                    )
                    .child(
                        div()
                            .id("set-diff-toggle")
                            .cursor_pointer()
                            .text_xs()
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.execute_command(CommandId::ToggleDiffMode, window, cx);
                            }))
                            .child(format!(
                                "{}  默认使用并排 Diff 视图",
                                if self.settings.diff_side_by_side { "☑" } else { "☐" }
                            )),
                    ),
            )
    }

    fn render_bottom_panel(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = &self.palette;
        let rail = to_hsla(p.rail);
        let border = to_hsla(p.line);
        let text = to_hsla(p.text);
        let muted = to_hsla(p.text_muted);
        let accent = to_hsla(p.accent);
        let hover_bg = to_hsla(p.surface_hover);

        div()
            .w_full()
            .h(px(self.settings.panel_height.clamp(160.0, 480.0)))
            .border_t_1()
            .border_color(border)
            .flex()
            .flex_col()
            .child(
                div()
                    .h(px(30.0))
                    .px_3()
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
                            .gap_3()
                            .child(
                                div()
                                    .pb_0p5()
                                    .border_b_2()
                                    .border_color(accent)
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(text)
                                    .child(format!("终端 ({})", self.settings.terminal_shell)),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .id("term-restart-btn")
                                    .px_2()
                                    .py_0p5()
                                    .rounded(px(4.0))
                                    .cursor_pointer()
                                    .text_color(muted)
                                    .hover(|s| s.bg(hover_bg).text_color(text))
                                    .on_click(cx.listener(|this, _, _w, cx| {
                                        let cwd = this
                                            .workspace_root
                                            .clone()
                                            .or_else(|| std::env::current_dir().ok())
                                            .unwrap_or_else(|| PathBuf::from(r"C:\"));
                                        this.terminal.update(cx, |t, _| t.restart(&cwd));
                                        cx.notify();
                                    }))
                                    .child("重启终端"),
                            )
                            .child(
                                div()
                                    .id("term-close-btn")
                                    .px_1p5()
                                    .py_0p5()
                                    .rounded(px(4.0))
                                    .cursor_pointer()
                                    .text_color(muted)
                                    .hover(|s| s.bg(hover_bg).text_color(text))
                                    .on_click(cx.listener(|this, _, _w, cx| {
                                        this.panel_visible = false;
                                        cx.notify();
                                    }))
                                    .child("✕"),
                            ),
                    ),
            )
            .child(div().flex_1().min_h(px(0.0)).child(self.terminal.clone()))
    }

    fn render_status_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = &self.palette;
        let rail = to_hsla(p.rail);
        let border = to_hsla(p.line);
        let text = to_hsla(p.text);
        let muted = to_hsla(p.text_muted);
        let accent = to_hsla(p.accent);
        let accent_text = to_hsla(p.accent_text);

        let (lang_label, eol_label) = self
            .active_tab
            .and_then(|i| self.tabs.get(i))
            .map(|t| match &t.kind {
                OpenTabKind::Code { doc, .. } => (doc.language.display_name, doc.line_ending.label()),
                OpenTabKind::Diff { .. } => ("Diff 对比", "UTF-8"),
                OpenTabKind::Settings => ("设置", ""),
            })
            .unwrap_or(("就绪", ""));

        div()
            .w_full()
            .h(px(24.0))
            .px_3()
            .bg(rail)
            .border_t_1()
            .border_color(border)
            .flex()
            .items_center()
            .justify_between()
            .text_size(px(11.5))
            .text_color(text)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .when(self.git_status.repo_root.is_some(), |d| {
                        d.child(
                            div()
                                .id("sb-branch")
                                .cursor_pointer()
                                .text_color(accent)
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.execute_command(CommandId::ShowScm, window, cx);
                                }))
                                .child(format!("⎇ {}", self.git_status.branch)),
                        )
                    })
                    .when(self.workspace_root.is_some(), |d| {
                        d.child(
                            div()
                                .id("sb-trust")
                                .px_1p5()
                                .rounded(px(3.0))
                                .cursor_pointer()
                                .bg(if self.workspace_trusted {
                                    gpui::transparent_black()
                                } else {
                                    accent
                                })
                                .text_color(if self.workspace_trusted { muted } else { accent_text })
                                .on_click(cx.listener(|this, _, _w, cx| {
                                    this.open_settings_tab(cx);
                                }))
                                .child(if self.workspace_trusted {
                                    "🛡 受信任"
                                } else {
                                    "🛡 受限模式"
                                }),
                        )
                    }),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .text_color(muted)
                    .child("UTF-8")
                    .when(!eol_label.is_empty(), |d| d.child(eol_label))
                    .child(lang_label)
                    .child(format!("{} · Pure Rust", p.name)),
            )
    }

    fn render_command_overlay(&self, mode: PaletteOverlayMode, cx: &mut Context<Self>) -> impl IntoElement {
        let p = &self.palette;
        let bg = to_hsla(p.paper);
        let rail = to_hsla(p.rail);
        let border = to_hsla(p.line);
        let text = to_hsla(p.text);
        let muted = to_hsla(p.text_muted);
        let accent = to_hsla(p.accent);
        let hover_bg = to_hsla(p.surface_hover);

        let query = self.overlay_input.read(cx).value().trim().to_ascii_lowercase();

        div()
            .id("overlay-backdrop")
            .absolute()
            .inset_0()
            .bg(to_hsla_alpha(p.paper, 0.45))
            .flex()
            .justify_center()
            .pt(px(52.0))
            .on_click(cx.listener(|this, _, _w, cx| {
                this.overlay_mode = None;
                cx.notify();
            }))
            .child(
                div()
                    .id("overlay-card")
                    .w(px(560.0))
                    .max_h(px(420.0))
                    .rounded(px(9.0))
                    .bg(rail)
                    .border_1()
                    .border_color(accent)
                    .p_2p5()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .child(Input::new(&self.overlay_input))
                    .child(
                        div()
                            .id("overlay-list")
                            .max_h(px(340.0))
                            .overflow_y_scroll()
                            .flex()
                            .flex_col()
                            .gap_0p5()
                            .when(mode == PaletteOverlayMode::Commands, |d| {
                                d.children(
                                    COMMANDS
                                        .iter()
                                        .filter(|c| {
                                            query.is_empty()
                                                || c.label.to_ascii_lowercase().contains(&query)
                                                || c.category.to_ascii_lowercase().contains(&query)
                                        })
                                        .enumerate()
                                        .map(|(i, c)| {
                                            let cmd_id = c.id;
                                            div()
                                                .id(("cmd-row", i))
                                                .px_3()
                                                .py_1p5()
                                                .rounded(px(5.0))
                                                .cursor_pointer()
                                                .flex()
                                                .items_center()
                                                .justify_between()
                                                .text_xs()
                                                .hover(|s| s.bg(hover_bg))
                                                .on_click(cx.listener(move |this, _, window, cx| {
                                                    this.overlay_mode = None;
                                                    this.execute_command(cmd_id, window, cx);
                                                }))
                                                .child(
                                                    div()
                                                        .flex()
                                                        .items_center()
                                                        .gap_2()
                                                        .child(div().text_color(muted).child(c.category))
                                                        .child(div().text_color(text).child(c.label)),
                                                )
                                                .when(!c.shortcut.is_empty(), |el| {
                                                    el.child(
                                                        div()
                                                            .px_1p5()
                                                            .py_0p5()
                                                            .rounded(px(4.0))
                                                            .bg(bg)
                                                            .border_1()
                                                            .border_color(border)
                                                            .text_color(muted)
                                                            .child(SharedString::from(c.shortcut)),
                                                    )
                                                })
                                        }),
                                )
                            })
                            .when(mode == PaletteOverlayMode::QuickOpen, |d| {
                                d.children(self.overlay_files.iter().enumerate().map(|(i, hit)| {
                                    let path = hit.path.clone();
                                    div()
                                        .id(("qo-row", i))
                                        .px_3()
                                        .py_1p5()
                                        .rounded(px(5.0))
                                        .cursor_pointer()
                                        .text_xs()
                                        .text_color(text)
                                        .hover(|s| s.bg(hover_bg))
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.overlay_mode = None;
                                            this.open_file_path(&path, window, cx);
                                        }))
                                        .child(hit.relative_path.clone())
                                }))
                            }),
                    ),
            )
    }
}
