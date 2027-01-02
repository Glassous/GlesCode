use std::collections::{BTreeSet, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use gles_core::cli::LaunchArgs;
use gles_core::i18n::{self, COMMANDS, CommandId, CommandMeta};
use gles_core::settings::{AppSettings, HeaderLanguage, MotionPreference};
use gles_core::theme::{GlesPalette, ThemeMode};
use gles_core::trust::WorkspaceTrustStore;
use gles_editor::Document;
use gles_extensions::{ExtensionManager, InstalledExtension, RegistryExtension, search_zed_registry};
use gles_git::{CommitFileChange, FileDiff, RepoStatus};
use gles_search::{FileSearchHit, SearchHit, SearchOptions};
use gles_terminal::{ShellProfile, available_shells};
use gpui::prelude::*;
use gpui::{
    App, Bounds, Context, CursorStyle, DispatchPhase, Entity, FocusHandle, Focusable,
    HitboxBehavior, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    Pixels, ScrollDelta, ScrollEvent, SharedString, Window, WindowControlArea, canvas, div, point,
    px,
};
use gpui_component::input::{
    Editor, EditorState, GoToDefinition, Input, InputEditsEvent, InputEvent, InputState,
    LineDecorationCollection, RangeDecorationCollection, SelectAllOccurrences,
    SelectNextOccurrence, ShowCompletions, TabSize, TextDecorationCollection,
};
use gpui_component::{ElementExt as _, InteractiveElementExt};

use crate::brand::gles_brand_badge;
use crate::diff_view::render_diff_view;
use crate::folder_picker::{FolderPickerView, PickMode};
use crate::icons::{GlesIcon, gles_icon};
use crate::minimap::{MinimapCache, compute_minimap_layout, pointer_y_to_editor_scroll_y, render_minimap};
use crate::motion::{
    AnimatedScalar, OverlayMotion, PANEL_MS, SmoothScrollTrack, TAB_INDICATOR_MS, TOAST_FADE_MS,
    TOAST_HOLD_MS, apply_motion_policy, ease_out_gentle,
};
use crate::terminal_view::TerminalView;
use crate::theme::{apply_palette_to_component_theme, to_hsla, to_hsla_alpha};
use crate::win32_util::{
    is_system_dark_mode, is_system_reduced_motion, is_window_maximized, toggle_window_maximize,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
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

#[derive(Debug, Clone, Copy, PartialEq)]
enum DragKind {
    SidebarWidth,
    PanelHeight,
    ScmSplit { height: f32 },
    TerminalListWidth,
    TerminalSplit { group_idx: usize, left_idx: usize },
}

#[derive(Debug, Clone, Copy)]
struct ActiveDrag {
    kind: DragKind,
    start_x: f32,
    start_y: f32,
    initial_value: f32,
}

const SCM_DIVIDER: f32 = 6.;
const SCM_MIN_LIST: f32 = 36.;
const SCM_MIN_HISTORY: f32 = 58.;

fn scm_height_ratio(requested: f32, height: f32) -> f32 {
    let total = height.max(SCM_MIN_LIST + SCM_MIN_HISTORY + SCM_DIVIDER);
    requested.clamp(SCM_MIN_LIST, total - SCM_MIN_HISTORY - SCM_DIVIDER) / total
}

#[test]
fn scm_split_preserves_visible_sections() {
    assert_eq!(scm_height_ratio(200., 500.), 0.4);
    assert_eq!(scm_height_ratio(-100., 500.), 36. / 500.);
    assert_eq!(scm_height_ratio(999., 500.), 436. / 500.);
    assert_eq!(scm_height_ratio(0., 0.), 0.36);
}

struct TerminalGroup {
    id: usize,
    panes: Vec<Entity<TerminalView>>,
    ratios: Vec<f32>,
}

#[allow(clippy::large_enum_variant)]
enum OpenTabKind {
    Code {
        doc: Document,
        editor: Entity<EditorState>,
        search_text_dec: TextDecorationCollection,
        search_range_dec: RangeDecorationCollection,
        git_gutter: git_gutter::GitGutterStore,
        _git_line_dec: LineDecorationCollection,
        minimap_cache: MinimapCache,
    },
    Diff {
        rel_path: String,
        staged: bool,
        diff: FileDiff,
    },
    CommitDiff {
        hash: String,
        rel_path: String,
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
            OpenTabKind::CommitDiff { hash, rel_path, .. } => {
                let name = Path::new(rel_path)
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or(rel_path);
                let short = &hash[..hash.len().min(7)];
                format!("{name} ({short})")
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

mod breadcrumbs;
mod close_guard;
mod find_replace;
mod git_gutter;
mod lsp_bridge;
mod sessions;
mod syntax;
mod tabs;

#[derive(Debug, Clone)]
pub(crate) struct ToastState {
    pub message: String,
    pub is_error: bool,
    pub created_at: std::time::Instant,
}

struct Motion {
    path: PathBuf,
    start: std::time::Instant,
    from: f32,
    to: f32,
    reduced: bool,
}
impl Motion {
    fn progress(&self) -> f32 {
        if self.reduced {
            return self.to;
        }
        let t = (self.start.elapsed().as_secs_f32() / (PANEL_MS as f32 / 1000.0)).min(1.0);
        self.from + (self.to - self.from) * ease_out_gentle(t)
    }

    fn is_done(&self) -> bool {
        self.reduced || self.start.elapsed().as_millis() >= PANEL_MS as u128
    }
}

pub(crate) enum DiscardTarget {
    All,
    File(String, bool),
    Stash(usize),
}

pub struct GlesWorkbench {
    pub(crate) pending_discard: Option<DiscardTarget>,
    workspace_menu: bool,
    workspace_menu_motion: OverlayMotion,
    close_session: Option<close_guard::CloseSession>,
    motion: Option<Motion>,
    system_reduced_motion: bool,
    sidebar_anim: AnimatedScalar,
    panel_anim: AnimatedScalar,
    tab_indicator_x: AnimatedScalar,
    tab_indicator_w: AnimatedScalar,
    tab_bar_left: f32,
    tab_bounds: HashMap<usize, (f32, f32)>,
    tab_drag: Option<tabs::TabDragState>,
    tab_context_menu: Option<tabs::TabContextMenu>,
    closed_tabs: Vec<tabs::ClosedTabRecord>,
    breadcrumb_dropdown: Option<breadcrumbs::BreadcrumbDropdown>,
    in_file_find_opts: find_replace::InFileFindOptions,
    minimap_dragging: bool,
    minimap_bounds: Option<Bounds<Pixels>>,
    smooth_scroll: SmoothScrollTrack,
    focus_handle: FocusHandle,
    data_dir: PathBuf,
    settings: AppSettings,
    trust_store: WorkspaceTrustStore,
    ext_manager: ExtensionManager,
    system_dark: bool,
    pub(crate) palette: GlesPalette,

    pub(crate) workspace_root: Option<PathBuf>,
    workspace_trusted: bool,
    trust_modal_open: bool,
    restricted_banner_dismissed: bool,

    active_sidebar: SidebarTab,
    sidebar_visible: bool,
    panel_visible: bool,
    panel_maximized: bool,
    drag_state: Option<ActiveDrag>,

    expanded_dirs: BTreeSet<PathBuf>,
    tree_rows: Vec<TreeRow>,
    new_item_creating: Option<(PathBuf, bool)>,
    new_item_input: Entity<InputState>,

    search_input: Entity<InputState>,
    replace_input: Entity<InputState>,
    search_opts: SearchOptions,
    search_hits: Vec<SearchHit>,
    search_status: Option<String>,

    pub(crate) collapsed_git: BTreeSet<(&'static str, String)>,
    pub(crate) loading_history: bool,
    pub(crate) git_status: RepoStatus,
    pub(crate) commit_input: Entity<gpui_component::input::TextareaState>,
    pub(crate) show_commit_history: bool,
    pub(crate) scm_staged_expanded: bool,
    pub(crate) scm_changes_expanded: bool,
    pub(crate) scm_stashes_expanded: bool,
    pub(crate) commit_menu_open: bool,
    pub(crate) branch_picker_open: bool,
    pub(crate) branch_merge: bool,
    pub(crate) scm_tree: bool,
    pub(crate) new_branch_input: Entity<InputState>,
    pub(crate) expanded_commit_hash: Option<String>,
    pub(crate) expanded_commit_files: Vec<CommitFileChange>,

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

    shell_profiles: Vec<ShellProfile>,
    terminal_groups: Vec<TerminalGroup>,
    active_terminal_group: usize,
    active_terminal_pane: usize,
    next_terminal_id: usize,
    shell_menu_open: bool,

    overlay_mode: Option<PaletteOverlayMode>,
    overlay_last_mode: PaletteOverlayMode,
    overlay_motion: OverlayMotion,
    overlay_selected_idx: usize,
    overlay_prev_focus: Option<FocusHandle>,
    overlay_input: Entity<InputState>,
    overlay_files: Vec<FileSearchHit>,

    folder_picker: Option<Entity<FolderPickerView>>,
    status_toast: Option<ToastState>,
    lsp: lsp_bridge::LspManager,
    lsp_inputs: HashMap<String, lsp_bridge::LspGroupInputs>,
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

        // 隔离的窗口冒烟测试采用固定主题，避免访问用户的个性化注册表项。
        let system_dark = args.smoke_screenshot.is_none() && is_system_dark_mode();
        let system_reduced_motion = is_system_reduced_motion();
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
        apply_motion_policy(
            settings.motion_preference.is_reduced(system_reduced_motion),
            cx,
        );

        let search_input = cx.new(|cx| InputState::new(window, cx).placeholder("在项目中搜索..."));
        let replace_input = cx.new(|cx| InputState::new(window, cx).placeholder("替换为..."));
        let commit_input = cx.new(|cx| {
            gpui_component::input::TextareaState::new(window, cx)
                .auto_grow(1, 6)
                .placeholder("消息 (Ctrl+Enter 提交)")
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

        cx.subscribe_in(
            &commit_input,
            window,
            |this, _, ev: &InputEvent, window, cx| {
                if matches!(
                    ev,
                    InputEvent::PressEnter {
                        secondary: true,
                        ..
                    }
                ) {
                    this.run_git_commit(window, cx);
                }
            },
        )
        .detach();

        cx.subscribe_in(
            &ext_search_input,
            window,
            |this, _, ev: &InputEvent, _w, cx| {
                if matches!(ev, InputEvent::PressEnter { .. }) {
                    this.run_extension_search(cx);
                }
            },
        )
        .detach();

        cx.subscribe_in(
            &overlay_input,
            window,
            |this, _, ev: &InputEvent, window, cx| match ev {
                InputEvent::Change => {
                    this.overlay_selected_idx = 0;
                    this.refresh_overlay_results(cx);
                }
                InputEvent::PressEnter { .. } => {
                    this.accept_selected_overlay_result(window, cx);
                }
                _ => {}
            },
        )
        .detach();

        cx.subscribe_in(
            &new_item_input,
            window,
            |this, _, ev: &InputEvent, window, cx| {
                if matches!(ev, InputEvent::PressEnter { .. }) {
                    this.commit_new_item(window, cx);
                }
            },
        )
        .detach();

        cx.subscribe_in(
            &in_file_find_input,
            window,
            |this, _, ev: &InputEvent, window, cx| match ev {
                InputEvent::Change => {
                    this.apply_in_file_find_query(cx);
                }
                InputEvent::PressEnter { shift, .. } => {
                    if *shift {
                        this.find_prev_in_file(window, cx);
                    } else {
                        this.find_next_in_file(window, cx);
                    }
                }
                _ => {}
            },
        )
        .detach();

        cx.subscribe_in(
            &in_file_replace_input,
            window,
            |this, _, ev: &InputEvent, window, cx| {
                if matches!(ev, InputEvent::PressEnter { .. }) {
                    this.replace_one_in_file(window, cx);
                }
            },
        )
        .detach();

        let new_branch_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("搜索分支或输入新分支名称"));

        cx.subscribe_in(
            &new_branch_input,
            window,
            |this, _, ev: &InputEvent, window, cx| {
                if this.branch_picker_open {
                    if matches!(ev, InputEvent::PressEnter { .. }) {
                        let query = this.new_branch_input.read(cx).value().trim().to_owned();
                        if let Some(name) = this
                            .git_status
                            .branches
                            .iter()
                            .find(|b| b.name == query)
                            .map(|b| b.name.clone())
                        {
                            this.select_branch(&name, cx);
                        } else if !this.branch_merge {
                            this.run_git_create_branch(window, cx);
                        }
                    }
                    cx.notify();
                }
            },
        )
        .detach();

        let shell_profiles = available_shells();
        let terminal_groups = Vec::new();
        let installed_exts = ext_manager.list_installed();
        let lsp_inputs = Self::create_lsp_inputs(&settings, window, cx);
        let weak = cx.weak_entity();
        // 程序直接移除窗口时不会触发系统关闭回调。
        cx.on_release(|this, cx| {
            this.lsp.shutdown_all(&this.tabs, cx);
            if let Err(error) = this.persist(cx) {
                eprintln!("写入工作区会话失败：{error}");
            }
        }).detach();
        window.on_window_should_close(cx, move |_, cx| {
            weak.update(cx, |this, cx| {
                this.request_leave_workspace(close_guard::AfterCloseAction::CloseWindow, None, cx)
            })
            .unwrap_or(true)
        });
        let mut wb = Self {
            motion: None,
            workspace_menu: false,
            workspace_menu_motion: OverlayMotion::default(),
            close_session: None,
            system_reduced_motion,
            sidebar_anim: AnimatedScalar::settled(1.0),
            panel_anim: AnimatedScalar::settled(0.0),
            tab_indicator_x: AnimatedScalar::settled(0.0),
            tab_indicator_w: AnimatedScalar::settled(0.0),
            tab_bar_left: 0.0,
            tab_bounds: HashMap::new(),
            tab_drag: None,
            tab_context_menu: None,
            closed_tabs: Vec::new(),
            breadcrumb_dropdown: None,
            in_file_find_opts: find_replace::InFileFindOptions::default(),
            minimap_dragging: false,
            minimap_bounds: None,
            smooth_scroll: SmoothScrollTrack::default(),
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
            panel_maximized: false,
            drag_state: None,
            expanded_dirs: BTreeSet::new(),
            tree_rows: Vec::new(),
            new_item_creating: None,
            new_item_input,
            search_input,
            replace_input,
            search_opts: SearchOptions::default(),
            search_hits: Vec::new(),
            search_status: None,
            collapsed_git: BTreeSet::new(),
            loading_history: false,
            pending_discard: None,
            git_status: RepoStatus::default(),
            commit_input,
            show_commit_history: true,
            scm_staged_expanded: true,
            scm_changes_expanded: true,
            scm_stashes_expanded: false,
            commit_menu_open: false,
            branch_picker_open: false,
            branch_merge: false,
            scm_tree: false,
            new_branch_input,
            expanded_commit_hash: None,
            expanded_commit_files: Vec::new(),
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
            shell_profiles,
            terminal_groups,
            active_terminal_group: 0,
            active_terminal_pane: 0,
            next_terminal_id: 1,
            shell_menu_open: false,
            overlay_mode: None,
            overlay_last_mode: PaletteOverlayMode::Commands,
            overlay_motion: OverlayMotion::default(),
            overlay_selected_idx: 0,
            overlay_prev_focus: None,
            overlay_input,
            overlay_files: Vec::new(),
            folder_picker: None,
            status_toast: None,
            lsp: lsp_bridge::LspManager::new(),
            lsp_inputs,
        };

        if let Some(folder) = args
            .folder
            .or_else(|| sessions::startup_root(&wb.data_dir, &wb.settings.recent_folders))
        {
            if folder.is_dir() {
                wb.enter_folder(folder, window, cx);
            } else {
                wb.set_error_toast(format!("目录不可用：{}", folder.display()), cx);
            }
        } else {
            wb.restore_session(Path::new(""), window, cx);
            wb.sidebar_anim
                .snap(if wb.sidebar_visible { 1. } else { 0. });
        }
        if let Some(file) = args.open_file {
            wb.open_file_path(&file, window, cx);
        }
        wb
    }

    fn save_settings(&self) {
        let _ = self.settings.save_to(&self.data_dir.join("settings.json"));
    }

    pub(crate) fn set_toast(&mut self, msg: impl Into<String>, cx: &mut Context<Self>) {
        self.status_toast = Some(ToastState {
            message: msg.into(),
            is_error: false,
            created_at: std::time::Instant::now(),
        });
        cx.notify();
    }

    pub(crate) fn set_error_toast(&mut self, msg: impl Into<String>, cx: &mut Context<Self>) {
        self.status_toast = Some(ToastState {
            message: msg.into(),
            is_error: true,
            created_at: std::time::Instant::now(),
        });
        cx.notify();
    }

    pub(crate) fn is_reduced_motion(&self) -> bool {
        self.settings
            .motion_preference
            .is_reduced(self.system_reduced_motion)
    }

    fn set_motion_preference(&mut self, pref: MotionPreference, cx: &mut Context<Self>) {
        self.settings.motion_preference = pref;
        self.save_settings();
        apply_motion_policy(self.is_reduced_motion(), cx);
        if self.is_reduced_motion() {
            self.smooth_scroll.cancel();
            self.sidebar_anim
                .snap(if self.sidebar_visible { 1.0 } else { 0.0 });
            self.panel_anim
                .snap(if self.panel_visible { 1.0 } else { 0.0 });
        }
        cx.notify();
    }

    fn set_sidebar_visible(&mut self, visible: bool, cx: &mut Context<Self>) {
        self.sidebar_visible = visible;
        self.sidebar_anim
            .set_target(if visible { 1.0 } else { 0.0 }, PANEL_MS, self.is_reduced_motion());
        cx.notify();
    }

    fn set_panel_visible(&mut self, visible: bool, cx: &mut Context<Self>) {
        self.panel_visible = visible;
        self.panel_anim
            .set_target(if visible { 1.0 } else { 0.0 }, PANEL_MS, self.is_reduced_motion());
        cx.notify();
    }

    pub(super) fn open_workspace_menu(&mut self, cx: &mut Context<Self>) {
        self.workspace_menu = true;
        self.workspace_menu_motion.open(self.is_reduced_motion());
        cx.notify();
    }

    pub(super) fn close_workspace_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.workspace_menu = false;
        self.workspace_menu_motion.close(self.is_reduced_motion());
        self.focus_active_editor_or_root(window, cx);
        cx.notify();
    }

    fn focus_active_editor_or_root(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(idx) = self.active_tab
            && let Some(OpenTabKind::Code { editor, .. }) = self.tabs.get(idx).map(|t| &t.kind)
        {
            editor.update(cx, |ed, cx| ed.focus(window, cx));
            return;
        }
        self.focus_handle.focus(window, cx);
    }

    fn apply_theme(&mut self, palette: GlesPalette, cx: &mut Context<Self>) {
        self.palette = palette.clone();
        apply_palette_to_component_theme(&palette, cx);
        for i in 0..self.tabs.len() {
            if let OpenTabKind::Code { editor, .. } = &self.tabs[i].kind {
                editor.update(cx, |st, cx| {
                    st.refresh(cx);
                });
            }
            self.sync_search_decorations_for_tab(i, cx);
        }
        for grp in &self.terminal_groups {
            for pane in &grp.panes {
                pane.update(cx, |t, _| t.set_palette(palette.clone()));
            }
        }
        if let Some(fp) = &self.folder_picker {
            fp.update(cx, |f, _| f.set_palette(palette));
        }
        cx.notify();
    }

    fn apply_editor_settings_to(
        ed: &mut EditorState,
        settings: &AppSettings,
        window: &mut Window,
        cx: &mut Context<EditorState>,
    ) {
        ed.set_soft_wrap(settings.word_wrap, window, cx);
        ed.set_tab_size(
            TabSize {
                tab_size: settings.tab_size.clamp(1, 8),
                hard_tabs: !settings.insert_spaces,
            },
            cx,
        );
        ed.set_indent_guides(settings.indent_guides, window, cx);
        ed.set_smart_indent(settings.auto_indent, window, cx);
        ed.set_auto_close(settings.auto_close_brackets, window, cx);
        ed.set_match_brackets(settings.match_brackets, window, cx);
        ed.set_folding(settings.code_folding, window, cx);
        ed.set_active_line_only_when_focused(false, window, cx);
    }

    fn sync_all_editors_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let settings = self.settings.clone();
        for tab in &self.tabs {
            if let OpenTabKind::Code { editor, .. } = &tab.kind {
                editor.update(cx, |ed, cx| {
                    Self::apply_editor_settings_to(ed, &settings, window, cx);
                });
            }
        }
        self.save_settings();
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
        self.workspace_menu = false;
        if self.workspace_root.as_ref() == Some(&folder) {
            cx.notify();
            return;
        }
        if !folder.is_dir() {
            self.set_error_toast(format!("目录不可用：{}", folder.display()), cx);
            return;
        }
        if !self.request_leave_workspace(
            close_guard::AfterCloseAction::SwitchWorkspace(folder.clone()),
            Some(window),
            cx,
        ) {
            return;
        }
        self.enter_folder(folder, window, cx);
    }
    fn enter_folder(&mut self, folder: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        self.lsp.shutdown_all(&self.tabs, cx);
        self.tabs.clear();
        self.active_tab = None;
        self.motion = None;
        self.expanded_commit_hash = None;
        self.expanded_commit_files.clear();
        self.collapsed_git.clear();
        self.pending_discard = None;
        self.search_hits.clear();
        self.search_status = None;
        self.branch_picker_open = false;
        self.commit_menu_open = false;
        self.new_item_creating = None;
        self.in_file_find_open = false;
        self.commit_input
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.new_branch_input
            .update(cx, |input, cx| input.set_value("", window, cx));
        let trusted =
            !self.settings.workspace_trust_enabled || self.trust_store.is_trusted(&folder);
        self.workspace_root = Some(folder.clone());
        self.workspace_trusted = trusted;
        self.trust_modal_open = !trusted;
        self.restricted_banner_dismissed = false;
        self.expanded_dirs.clear();
        self.expanded_dirs.insert(folder.clone());
        self.settings.push_recent_folder(&folder);
        self.save_settings();
        window.set_window_title(&gles_core::window_title(Some(&folder)));

        self.refresh_git_status();

        self.set_toast(
            format!("已打开项目：{}", gles_core::normalize_display_path(&folder)),
            cx,
        );
        self.restore_session(&folder, window, cx);
        self.rebuild_file_tree();
        self.sidebar_anim
            .snap(if self.sidebar_visible { 1.0 } else { 0.0 });
        self.panel_anim
            .snap(if self.panel_visible { 1.0 } else { 0.0 });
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
            if (expanded || self.motion.as_ref().is_some_and(|m| m.path == path)) && depth < 12 {
                self.walk_tree_dir(&path, depth + 1);
            }
        }
    }

    pub(crate) fn load_history(&mut self, cx: &mut Context<Self>) {
        if self.loading_history {
            return;
        }
        let Some(root) = self.git_status.repo_root.clone() else {
            return;
        };
        let Some(first) = self.git_status.commits.first() else {
            return;
        };
        let tip = first.hash.clone();
        let skip = self.git_status.commits.len();
        self.loading_history = true;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let path = root.clone();
            let hash = tip.clone();
            let result = cx
                .background_executor()
                .spawn(async move { gles_git::history_page(&path, &hash, skip) })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.loading_history = false;
                let status = &mut this.git_status;
                if status.repo_root.as_ref() == Some(&root)
                    && status.commits.len() == skip
                    && status.commits.first().is_some_and(|c| c.hash == tip)
                {
                    match result {
                        Ok((rows, more)) => {
                            status.commits.extend(rows);
                            status.more_commits = more;
                        }
                        Err(e) => this.set_error_toast(format!("加载历史失败：{e}"), cx),
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn refresh_git_status(&mut self) {
        let old = std::mem::take(&mut self.git_status);
        self.git_status = self
            .workspace_root
            .as_deref()
            .map(gles_git::read_status)
            .unwrap_or_default();
        if old.repo_root == self.git_status.repo_root
            && old.commits.len() > self.git_status.commits.len()
            && self
                .git_status
                .commits
                .first()
                .is_some_and(|c| c.hash == old.commits[0].hash)
        {
            self.git_status
                .commits
                .extend(old.commits.into_iter().skip(self.git_status.commits.len()));
            self.git_status.more_commits = old.more_commits;
        }
        if let Some(hash) = self.expanded_commit_hash.clone()
            && let Some(root) = &self.git_status.repo_root
        {
            self.expanded_commit_files = gles_git::commit_files(root, &hash).unwrap_or_default();
        }
    }

    fn current_terminal_cwd(&self) -> PathBuf {
        self.workspace_root
            .clone()
            .or_else(|| std::env::current_dir().ok())
            .unwrap_or_else(|| PathBuf::from(r"C:\"))
    }

    fn active_terminal_entity(&self) -> Option<Entity<TerminalView>> {
        self.terminal_groups
            .get(self.active_terminal_group)
            .and_then(|g| g.panes.get(self.active_terminal_pane))
            .cloned()
    }

    fn create_terminal_group(
        &mut self,
        profile: Option<ShellProfile>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let prof = profile.unwrap_or_else(|| self.shell_profiles[0].clone());
        let id = self.next_terminal_id;
        self.next_terminal_id += 1;
        let cwd = self.current_terminal_cwd();
        let palette = self.palette.clone();
        let font_family = self.settings.editor_font_family.clone();
        let font_size = self.settings.terminal_font_size;
        let entity =
            cx.new(|cx| TerminalView::new(id, prof, cwd, palette, font_family, font_size, cx));
        let fh = entity.read(cx).focus_handle(cx);
        self.terminal_groups.push(TerminalGroup {
            id,
            panes: vec![entity],
            ratios: vec![1.0],
        });
        self.active_terminal_group = self.terminal_groups.len() - 1;
        self.active_terminal_pane = 0;
        self.set_panel_visible(true, cx);
        self.shell_menu_open = false;
        fh.focus(window, cx);
        cx.notify();
    }

    fn split_active_terminal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.terminal_groups.is_empty() {
            self.create_terminal_group(None, window, cx);
            return;
        }
        let g_idx = self
            .active_terminal_group
            .min(self.terminal_groups.len() - 1);
        let prof = self.shell_profiles[0].clone();
        let id = self.next_terminal_id;
        self.next_terminal_id += 1;
        let cwd = self
            .active_terminal_entity()
            .map(|term| term.read(cx).working_directory())
            .filter(|p| p.is_dir())
            .unwrap_or_else(|| self.current_terminal_cwd());
        let palette = self.palette.clone();
        let font_family = self.settings.editor_font_family.clone();
        let font_size = self.settings.terminal_font_size;
        let entity =
            cx.new(|cx| TerminalView::new(id, prof, cwd, palette, font_family, font_size, cx));
        let fh = entity.read(cx).focus_handle(cx);
        let grp = &mut self.terminal_groups[g_idx];
        grp.panes.push(entity);
        let count = grp.panes.len() as f32;
        grp.ratios = vec![1.0 / count; grp.panes.len()];
        self.active_terminal_pane = grp.panes.len() - 1;
        self.set_panel_visible(true, cx);
        fh.focus(window, cx);
        cx.notify();
    }

    fn close_terminal_group(&mut self, group_idx: usize, cx: &mut Context<Self>) {
        if group_idx >= self.terminal_groups.len() {
            return;
        }
        let removed = self.terminal_groups.remove(group_idx);
        for pane in removed.panes {
            pane.update(cx, |t, _| t.kill());
        }
        if self.terminal_groups.is_empty() {
            self.active_terminal_group = 0;
            self.active_terminal_pane = 0;
            self.set_panel_visible(false, cx);
        } else {
            if self.active_terminal_group >= self.terminal_groups.len() {
                self.active_terminal_group = self.terminal_groups.len() - 1;
            }
            self.active_terminal_pane = 0;
        }
        cx.notify();
    }

    fn close_terminal_pane(
        &mut self,
        group_idx: usize,
        pane_idx: usize,
        cx: &mut Context<Self>,
    ) {
        let Some(grp) = self.terminal_groups.get_mut(group_idx) else {
            return;
        };
        if grp.panes.len() <= 1 {
            self.close_terminal_group(group_idx, cx);
            return;
        }
        if pane_idx >= grp.panes.len() {
            return;
        }
        let pane = grp.panes.remove(pane_idx);
        pane.update(cx, |t, _| t.kill());
        let count = grp.panes.len() as f32;
        grp.ratios = vec![1.0 / count; grp.panes.len()];
        if self.active_terminal_pane >= grp.panes.len() {
            self.active_terminal_pane = grp.panes.len() - 1;
        }
        cx.notify();
    }

    fn build_code_tab_kind(
        &self,
        doc: Document,
        tab_id: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> OpenTabKind {
        let initial_text = doc.text();
        let lang = doc.language.id;
        let settings = self.settings.clone();
        let git_gutter = git_gutter::GitGutterStore::default();
        let gutter_provider = Rc::new(git_gutter::GitGutterProvider::new(git_gutter.clone()));

        let mut search_text_dec_slot = None;
        let mut search_range_dec_slot = None;
        let mut git_line_dec_slot = None;
        let wb_weak = cx.weak_entity();

        let editor = cx.new(|cx| {
            let mut st = EditorState::new(window, cx)
                .language(lang)
                .line_number(true)
                .searchable(false)
                .replaceable(true)
                .default_value(initial_text);
            Self::apply_editor_settings_to(&mut st, &settings, window, cx);
            syntax::install(&mut st, &doc, cx);
            self.attach_lsp_providers(&mut st, tab_id, wb_weak);
            search_text_dec_slot = Some(st.create_decorations_collection(Vec::new(), cx));
            search_range_dec_slot = Some(st.create_range_decorations_collection(Vec::new(), cx));
            git_line_dec_slot = Some(st.create_line_decorations_collection(gutter_provider, cx));
            st.refresh(cx);
            st
        });

        let search_text_dec = search_text_dec_slot.expect("search text decorations");
        let search_range_dec = search_range_dec_slot.expect("search range decorations");
        let _git_line_dec = git_line_dec_slot.expect("git gutter decorations");

        cx.subscribe_in(
            &editor,
            window,
            move |this, _ed, ev: &InputEditsEvent, _w, cx| {
                let mut edited_idx = None;
                if let Some((_, latest_rope)) = ev.edits().last()
                    && let Some(idx) = this.tabs.iter().position(|t| t.id == tab_id)
                {
                    edited_idx = Some(idx);
                    if let OpenTabKind::Code { doc, .. } = &mut this.tabs[idx].kind {
                        let total_len = latest_rope.len();
                        doc.record_editor_edit(latest_rope.chunks(), total_len);
                    }
                }
                if let Some(idx) = edited_idx {
                    if this.in_file_find_open && this.active_tab == Some(idx) {
                        this.sync_search_decorations_for_tab(idx, cx);
                    }
                    this.schedule_git_gutter_refresh(tab_id, cx);
                    this.schedule_lsp_did_change(tab_id, cx);
                }
                cx.notify();
            },
        )
        .detach();

        let mut minimap_cache = MinimapCache::default();
        minimap_cache.ensure_updated(doc.version(), editor.read(cx));

        OpenTabKind::Code {
            doc,
            editor,
            search_text_dec,
            search_range_dec,
            git_gutter,
            _git_line_dec,
            minimap_cache,
        }
    }

    pub(super) fn schedule_git_gutter_refresh(&self, tab_id: usize, cx: &mut Context<Self>) {
        let Some(repo_root) = self.git_status.repo_root.clone() else {
            return;
        };
        let Some((path, version, current_text, store, editor)) = self
            .tabs
            .iter()
            .find(|t| t.id == tab_id)
            .and_then(|t| match &t.kind {
                OpenTabKind::Code {
                    doc,
                    editor,
                    git_gutter,
                    ..
                } => Some((
                    doc.path.clone()?,
                    doc.version(),
                    editor.read(cx).value().to_string(),
                    git_gutter.clone(),
                    editor.clone(),
                )),
                _ => None,
            })
        else {
            return;
        };
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(240))
                .await;
            let still_current = this
                .read_with(cx, |wb, _| {
                    wb.tabs.iter().find(|t| t.id == tab_id).is_some_and(|t| {
                        matches!(&t.kind, OpenTabKind::Code { doc, .. } if doc.version() == version)
                    })
                })
                .unwrap_or(false);
            if !still_current {
                return;
            }
            let markers = cx
                .background_executor()
                .spawn(async move {
                    let base =
                        gles_git::read_base_file_content(&repo_root, &path).unwrap_or_default();
                    if base.is_empty() && current_text.is_empty() {
                        HashMap::new()
                    } else {
                        gles_git::compute_working_line_markers(&base, &current_text)
                    }
                })
                .await;
            store.set_markers(markers);
            editor.update(cx, |_, cx| cx.notify());
            let _ = this.update(cx, |_, cx| cx.notify());
        })
        .detach();
    }

    pub(super) fn sync_tab_doc(&mut self, idx: usize, cx: &App) {
        if let Some(OpenTabKind::Code { doc, editor, .. }) =
            self.tabs.get_mut(idx).map(|t| &mut t.kind)
        {
            let latest = editor.read(cx).value();
            doc.sync_from_editor_text(latest.as_ref());
        }
    }

    pub(super) fn is_tab_dirty_live(&self, idx: usize, cx: &App) -> bool {
        let Some(tab) = self.tabs.get(idx) else {
            return false;
        };
        match &tab.kind {
            OpenTabKind::Code { doc, editor, .. } => {
                let rope = editor.read(cx).text();
                !doc.matches_saved_chunks(rope.chunks(), rope.len())
            }
            _ => false,
        }
    }

    pub(super) fn save_tab_at_index(
        &mut self,
        idx: usize,
        cx: &mut Context<Self>,
    ) -> anyhow::Result<()> {
        let needs_path = matches!(
            self.tabs.get(idx).map(|t| &t.kind),
            Some(OpenTabKind::Code { doc, .. }) if doc.path.is_none()
        );
        if needs_path {
            let root = self
                .workspace_root
                .clone()
                .ok_or_else(|| anyhow::anyhow!("未命名文件尚未指定保存目录"))?;
            let fallback = sessions::untitled_path(&root, idx);
            self.save_tab_as_at_index(idx, &fallback, cx)?;
            self.rebuild_file_tree();
            return Ok(());
        }
        let tab_id = self.tabs.get(idx).map(|t| t.id);
        let latest = match self.tabs.get(idx).map(|t| &t.kind) {
            Some(OpenTabKind::Code { editor, .. }) => editor.read(cx).value().to_string(),
            _ => return Ok(()),
        };
        if let Some(OpenTabKind::Code { doc, .. }) = self.tabs.get_mut(idx).map(|t| &mut t.kind) {
            let saved_path = doc.save_with_text(&latest)?;
            self.set_toast(
                format!(
                    "已保存：{}",
                    saved_path
                        .file_name()
                        .and_then(|s| s.to_str())
                        .unwrap_or("")
                ),
                cx,
            );
            self.refresh_git_status();
        }
        if let Some(id) = tab_id {
            self.schedule_git_gutter_refresh(id, cx);
        }
        self.notify_lsp_did_save(idx, cx);
        Ok(())
    }

    pub(super) fn save_tab_as_at_index(
        &mut self,
        idx: usize,
        target: &Path,
        cx: &mut Context<Self>,
    ) -> anyhow::Result<()> {
        let tab_id = self.tabs.get(idx).map(|t| t.id);
        let latest = match self.tabs.get(idx).map(|t| &t.kind) {
            Some(OpenTabKind::Code { editor, .. }) => editor.read(cx).value().to_string(),
            _ => return Ok(()),
        };
        if let Some(OpenTabKind::Code { doc, .. }) = self.tabs.get_mut(idx).map(|t| &mut t.kind) {
            doc.save_as_with_text(target, &latest)?;
            self.refresh_git_status();
        }
        if let Some(id) = tab_id {
            self.schedule_git_gutter_refresh(id, cx);
            self.ensure_lsp_for_tab(id, cx);
        }
        self.notify_lsp_did_save(idx, cx);
        Ok(())
    }

    pub(super) fn remove_tab_now(&mut self, idx: usize, cx: &mut Context<Self>) {
        if idx >= self.tabs.len() {
            return;
        }
        let removed = self.tabs.remove(idx);
        self.notify_lsp_did_close(&removed);
        self.record_closed_tab(&removed, cx);
        self.tab_bounds.remove(&removed.id);
        self.breadcrumb_dropdown = None;
        if self.tabs.is_empty() {
            self.active_tab = None;
            self.in_file_find_open = false;
        } else if let Some(cur) = self.active_tab {
            if cur >= self.tabs.len() {
                self.active_tab = Some(self.tabs.len() - 1);
            } else if cur > idx {
                self.active_tab = Some(cur - 1);
            }
        }
        cx.notify();
    }

    fn activate_tab(&mut self, idx: usize, cx: &mut Context<Self>) {
        if idx >= self.tabs.len() {
            return;
        }
        if let Some(prev) = self.active_tab
            && prev != idx
        {
            self.sync_tab_doc(prev, cx);
        }
        self.active_tab = Some(idx);
        self.breadcrumb_dropdown = None;
        self.smooth_scroll.cancel();
        if let Some(tab) = self.tabs.get(idx)
            && let Some(&(left, width)) = self.tab_bounds.get(&tab.id)
        {
            let rel_x = (left - self.tab_bar_left).max(0.0);
            self.tab_indicator_x
                .set_target(rel_x, TAB_INDICATOR_MS, self.is_reduced_motion());
            self.tab_indicator_w
                .set_target(width, TAB_INDICATOR_MS, self.is_reduced_motion());
        }
        if self.in_file_find_open {
            self.apply_in_file_find_query(cx);
        }
        cx.notify();
    }

    pub fn open_file_path(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let norm_target = path.to_string_lossy().replace('/', "\\");
        if let Some(idx) = self.tabs.iter().position(|t| {
            matches!(&t.kind, OpenTabKind::Code { doc, .. } if doc.path.as_ref().is_some_and(|p| p.to_string_lossy().replace('/', "\\").eq_ignore_ascii_case(&norm_target)))
        }) {
            self.activate_tab(idx, cx);
            return;
        }
        match Document::open_with_header_cpp(path, lsp_bridge::header_is_cpp(&self.settings)) {
            Ok(doc) => self.open_document(doc, window, cx),
            Err(err) => {
                self.set_error_toast(format!("打开文件失败：{err}"), cx);
            }
        }
    }

    fn new_untitled_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let doc = Document::new_untitled(self.untitled_seq);
        self.untitled_seq += 1;
        self.open_document(doc, window, cx);
    }

    fn open_document(&mut self, doc: Document, window: &mut Window, cx: &mut Context<Self>) {
        let has_path = doc.path.is_some();
        let id = self.next_tab_id;
        self.next_tab_id += 1;
        let kind = self.build_code_tab_kind(doc, id, window, cx);
        self.tabs.push(OpenTab { id, kind });
        let new_idx = self.tabs.len() - 1;
        self.activate_tab(new_idx, cx);
        if has_path {
            self.schedule_git_gutter_refresh(id, cx);
            self.ensure_lsp_for_tab(id, cx);
        }
    }

    fn save_active_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(idx) = self.active_tab else {
            return;
        };
        let needs_dir_pick = self.workspace_root.is_none()
            && matches!(
                self.tabs.get(idx).map(|t| &t.kind),
                Some(OpenTabKind::Code { doc, .. }) if doc.path.is_none()
            );
        if needs_dir_pick {
            sessions::save_without_workspace(self, window, cx);
            return;
        }
        if let Err(err) = self.save_tab_at_index(idx, cx) {
            self.set_error_toast(format!("保存失败：{err}"), cx);
        }
    }

    pub(crate) fn toggle_diff_line(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(root) = self.git_status.repo_root.as_deref() else {
            return;
        };
        let Some(OpenTabKind::Diff { diff, staged, .. }) =
            self.active_tab.map(|i| &self.tabs[i].kind)
        else {
            return;
        };
        if !self.workspace_trusted {
            self.set_error_toast("受限模式下无法修改暂存区", cx);
            return;
        }
        let path = diff.rel_path.clone();
        let staged = *staged;
        let result = gles_git::toggle_line(root, diff, index, staged);
        self.refresh_git_status();
        self.open_diff_tab(&path, staged, cx);
        if let Err(error) = result {
            self.set_error_toast(format!("更新暂存区失败：{error}"), cx);
        }
    }

    pub(crate) fn open_diff_tab(&mut self, rel_path: &str, staged: bool, cx: &mut Context<Self>) {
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
                self.set_error_toast(format!("生成 Diff 失败：{err}"), cx);
            }
        }
    }

    pub(crate) fn open_commit_diff_tab(
        &mut self,
        hash: &str,
        rel_path: &str,
        cx: &mut Context<Self>,
    ) {
        let Some(root) = self.git_status.repo_root.clone() else {
            return;
        };
        match gles_git::commit_file_diff(&root, hash, rel_path) {
            Ok(diff) => {
                if let Some(existing) = self.tabs.iter().position(|t| {
                    matches!(&t.kind, OpenTabKind::CommitDiff { hash: h, rel_path: r, .. } if h == hash && r == rel_path)
                }) {
                    self.active_tab = Some(existing);
                } else {
                    let id = self.next_tab_id;
                    self.next_tab_id += 1;
                    self.tabs.push(OpenTab {
                        id,
                        kind: OpenTabKind::CommitDiff {
                            hash: hash.to_string(),
                            rel_path: rel_path.to_string(),
                            diff,
                        },
                    });
                    self.active_tab = Some(self.tabs.len() - 1);
                }
                cx.notify();
            }
            Err(err) => {
                self.set_error_toast(format!("打开提交 Diff 失败：{err}"), cx);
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

    fn close_tab(&mut self, idx: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.request_close_tab(idx, window, cx);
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

    pub(crate) fn run_git_init(&mut self, cx: &mut Context<Self>) {
        let Some(root) = self.workspace_root.clone() else {
            return;
        };
        match gles_git::init_repo(&root) {
            Ok(_) => {
                self.refresh_git_status();
                self.set_toast("已初始化 Git 仓库", cx);
            }
            Err(err) => self.set_error_toast(format!("初始化仓库失败：{err}"), cx),
        }
    }

    pub(crate) fn run_git_stage_all(&mut self, cx: &mut Context<Self>) {
        let Some(root) = self.git_status.repo_root.clone() else {
            return;
        };
        match gles_git::stage_all(&root) {
            Ok(()) => {
                self.refresh_git_status();
                self.set_toast("已暂存所有更改", cx);
            }
            Err(err) => self.set_error_toast(format!("暂存失败：{err}"), cx),
        }
    }

    pub(crate) fn run_git_unstage_all(&mut self, cx: &mut Context<Self>) {
        let Some(root) = self.git_status.repo_root.clone() else {
            return;
        };
        let _ = gles_git::unstage_all(&root);
        self.refresh_git_status();
        cx.notify();
    }

    pub(crate) fn run_git_discard_all(&mut self, cx: &mut Context<Self>) {
        if !self.git_status.unstaged.is_empty() {
            self.pending_discard = Some(DiscardTarget::All);
            cx.notify();
        }
    }

    pub(crate) fn confirm_discard(&mut self, cx: &mut Context<Self>) {
        let Some(target) = self.pending_discard.take() else {
            return;
        };
        let Some(root) = self.git_status.repo_root.as_deref() else {
            return;
        };
        let result = match target {
            DiscardTarget::All => gles_git::discard_all(root),
            DiscardTarget::File(path, untracked) => gles_git::discard_file(root, &path, untracked),
            DiscardTarget::Stash(index) => gles_git::stash_drop(root, index),
        };
        self.refresh_git_status();
        match result {
            Ok(()) => self.set_toast("已放弃所选更改", cx),
            Err(err) => self.set_error_toast(format!("放弃更改失败：{err}"), cx),
        }
        cx.notify();
    }

    pub(crate) fn run_git_commit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.run_git_commit_inner(false, false, false, window, cx);
    }

    pub(crate) fn run_git_commit_and_push(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.run_git_commit_inner(false, true, false, window, cx);
    }

    pub(crate) fn run_git_commit_and_sync(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.run_git_commit_inner(false, false, true, window, cx);
    }

    pub(crate) fn run_git_commit_amend(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.run_git_commit_inner(true, false, false, window, cx);
    }

    fn run_git_commit_inner(
        &mut self,
        amend: bool,
        push_after: bool,
        sync_after: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(root) = self.git_status.repo_root.clone() else {
            self.set_error_toast("当前目录不是 Git 仓库", cx);
            return;
        };
        let msg = self.commit_input.read(cx).value().to_string();
        if !amend && msg.trim().is_empty() {
            self.set_error_toast("请先填写提交消息", cx);
            return;
        }
        if !amend
            && self.git_status.staged.is_empty()
            && !self.git_status.unstaged.is_empty()
            && let Err(err) = gles_git::stage_all(&root)
        {
            self.set_error_toast(format!("暂存失败：{err}"), cx);
            return;
        }
        match gles_git::commit_with_options(&root, &msg, amend) {
            Ok(_) => {
                self.commit_input
                    .update(cx, |st, cx| st.set_value("", window, cx));
                self.refresh_git_status();
                if sync_after {
                    self.run_git_sync(cx);
                } else if push_after {
                    self.run_git_push(cx);
                } else {
                    self.set_toast(
                        if amend {
                            "追加提交 (Amend) 成功"
                        } else {
                            "Git 提交成功"
                        },
                        cx,
                    );
                }
            }
            Err(err) => {
                self.set_error_toast(format!("Git 提交失败：{err}"), cx);
            }
        }
    }

    pub(crate) fn run_git_pull(&mut self, cx: &mut Context<Self>) {
        let Some(root) = self.git_status.repo_root.clone() else {
            return;
        };
        self.set_toast("正在拉取远程更改...", cx);
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { gles_git::pull(&root) })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.refresh_git_status();
                match res {
                    Ok(_) => this.set_toast("拉取成功", cx),
                    Err(err) => this.set_error_toast(format!("拉取失败：{err}"), cx),
                }
            });
        })
        .detach();
    }

    pub(crate) fn run_git_push(&mut self, cx: &mut Context<Self>) {
        let Some(root) = self.git_status.repo_root.clone() else {
            return;
        };
        self.set_toast("正在推送到远程仓库...", cx);
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { gles_git::push(&root) })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.refresh_git_status();
                match res {
                    Ok(_) => this.set_toast("推送成功", cx),
                    Err(err) => this.set_error_toast(format!("推送失败：{err}"), cx),
                }
            });
        })
        .detach();
    }

    pub(crate) fn run_git_sync(&mut self, cx: &mut Context<Self>) {
        let Some(root) = self.git_status.repo_root.clone() else {
            return;
        };
        self.set_toast("正在同步远程更改...", cx);
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { gles_git::sync(&root) })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.refresh_git_status();
                match res {
                    Ok(_) => this.set_toast("同步成功", cx),
                    Err(err) => this.set_error_toast(format!("同步失败：{err}"), cx),
                }
            });
        })
        .detach();
    }

    pub(crate) fn show_branches(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.branch_picker_open = true;
        self.branch_merge = false;
        self.new_branch_input.update(cx, |st, cx| {
            st.set_value("", window, cx);
            st.focus(window, cx);
        });
        cx.notify();
    }

    pub(crate) fn select_branch(&mut self, name: &str, cx: &mut Context<Self>) {
        if self.git_status.branch == name {
            self.branch_picker_open = false;
            cx.notify();
            return;
        }
        if !self.workspace_trusted {
            self.set_error_toast("受限模式下无法切换或合并分支", cx);
            return;
        }
        self.branch_picker_open = false;
        if !self.branch_merge {
            self.run_git_checkout_branch(name, cx);
        } else if let Some(root) = self.git_status.repo_root.clone() {
            let result = gles_git::merge_branch(&root, name);
            self.refresh_git_status();
            match result {
                Ok(()) => self.set_toast(format!("已合并 {name}"), cx),
                Err(err) => self.set_error_toast(format!("合并未完成：{err}"), cx),
            }
        }
        cx.notify();
    }

    pub(crate) fn run_git_create_branch(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(root) = self.git_status.repo_root.clone() else {
            return;
        };
        if !self.workspace_trusted {
            self.set_error_toast("受限模式下无法创建分支", cx);
            return;
        }
        let name = self.new_branch_input.read(cx).value().trim().to_string();
        if name.is_empty() {
            return;
        }
        match gles_git::create_branch(&root, &name) {
            Ok(()) => {
                self.new_branch_input
                    .update(cx, |st, cx| st.set_value("", window, cx));
                self.branch_picker_open = false;
                self.refresh_git_status();
                self.set_toast(format!("已创建并切换到分支：{name}"), cx);
            }
            Err(err) => {
                self.set_error_toast(format!("创建分支失败：{err}"), cx);
            }
        }
    }

    pub(crate) fn run_git_checkout_branch(&mut self, name: &str, cx: &mut Context<Self>) {
        let Some(root) = self.git_status.repo_root.clone() else {
            return;
        };
        match gles_git::checkout_branch(&root, name) {
            Ok(()) => {
                self.refresh_git_status();
                self.set_toast(format!("已切换到分支：{name}"), cx);
            }
            Err(err) => {
                self.set_error_toast(format!("切换分支失败：{err}"), cx);
            }
        }
    }

    pub(crate) fn run_git_stash_save(&mut self, cx: &mut Context<Self>) {
        let Some(root) = self.git_status.repo_root.clone() else {
            return;
        };
        match gles_git::stash_save(&root, "") {
            Ok(()) => {
                self.scm_stashes_expanded = true;
                self.refresh_git_status();
                self.set_toast("已储藏当前更改", cx);
            }
            Err(err) => self.set_error_toast(format!("储藏失败：{err}"), cx),
        }
    }

    pub(crate) fn run_git_stash_pop(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(root) = self.git_status.repo_root.clone() else {
            return;
        };
        match gles_git::stash_pop(&root, index) {
            Ok(()) => {
                self.refresh_git_status();
                self.set_toast("已弹出储藏更改", cx);
            }
            Err(err) => self.set_error_toast(format!("弹出储藏失败：{err}"), cx),
        }
    }

    pub(crate) fn toggle_commit_expand(&mut self, hash: &str, cx: &mut Context<Self>) {
        if self.expanded_commit_hash.as_deref() == Some(hash) {
            self.expanded_commit_hash = None;
            self.expanded_commit_files.clear();
        } else {
            self.expanded_commit_hash = Some(hash.to_string());
            self.expanded_commit_files = self
                .git_status
                .repo_root
                .as_deref()
                .and_then(|r| gles_git::commit_files(r, hash).ok())
                .unwrap_or_default();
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
                                wb.set_toast(format!("已安装 Zed 扩展：{}", ext.manifest.name), cx);
                            }
                            Err(err) => {
                                wb.set_error_toast(format!("扩展安装失败：{err}"), cx);
                            }
                        }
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
        self.overlay_prev_focus = self
            .active_tab
            .and_then(|i| self.tabs.get(i))
            .and_then(|t| match &t.kind {
                OpenTabKind::Code { editor, .. } => Some(editor.read(cx).focus_handle(cx)),
                _ => None,
            })
            .or_else(|| Some(self.focus_handle.clone()));
        self.overlay_mode = Some(mode);
        self.overlay_last_mode = mode;
        self.overlay_selected_idx = 0;
        self.overlay_motion.open(self.is_reduced_motion());
        self.overlay_input.update(cx, |st, cx| {
            st.set_value("", window, cx);
            st.focus(window, cx);
        });
        self.refresh_overlay_results(cx);
        cx.notify();
    }

    fn close_overlay(&mut self, restore_focus: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.overlay_mode = None;
        self.overlay_motion.close(self.is_reduced_motion());
        if restore_focus {
            if let Some(fh) = self.overlay_prev_focus.take() {
                fh.focus(window, cx);
            } else {
                self.focus_active_editor_or_root(window, cx);
            }
        }
        cx.notify();
    }

    fn filtered_commands(&self, cx: &App) -> Vec<&'static CommandMeta> {
        let q = self.overlay_input.read(cx).value().trim().to_ascii_lowercase();
        COMMANDS
            .iter()
            .filter(|c| {
                q.is_empty()
                    || c.label.to_ascii_lowercase().contains(&q)
                    || c.category.to_ascii_lowercase().contains(&q)
                    || c.shortcut.to_ascii_lowercase().contains(&q)
            })
            .collect()
    }

    fn overlay_item_count(&self, cx: &App) -> usize {
        match self.overlay_mode {
            Some(PaletteOverlayMode::Commands) => self.filtered_commands(cx).len(),
            Some(PaletteOverlayMode::QuickOpen) => self.overlay_files.len(),
            None => 0,
        }
    }

    fn move_overlay_selection(&mut self, delta: isize, cx: &mut Context<Self>) {
        let len = self.overlay_item_count(cx);
        if len == 0 {
            self.overlay_selected_idx = 0;
            return;
        }
        let cur = self.overlay_selected_idx.min(len - 1) as isize;
        self.overlay_selected_idx = (cur + delta).rem_euclid(len as isize) as usize;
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
        let len = self.overlay_item_count(cx);
        if len == 0 {
            self.overlay_selected_idx = 0;
        } else if self.overlay_selected_idx >= len {
            self.overlay_selected_idx = len - 1;
        }
        cx.notify();
    }

    fn accept_selected_overlay_result(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.overlay_mode {
            Some(PaletteOverlayMode::Commands) => {
                let cmds = self.filtered_commands(cx);
                let idx = self.overlay_selected_idx.min(cmds.len().saturating_sub(1));
                if let Some(cmd) = cmds.get(idx) {
                    let id = cmd.id;
                    self.close_overlay(false, window, cx);
                    self.execute_command(id, window, cx);
                }
            }
            Some(PaletteOverlayMode::QuickOpen) => {
                let idx = self
                    .overlay_selected_idx
                    .min(self.overlay_files.len().saturating_sub(1));
                if let Some(chosen) = self.overlay_files.get(idx).cloned() {
                    self.close_overlay(false, window, cx);
                    self.open_file_path(&chosen.path, window, cx);
                    self.focus_active_editor_or_root(window, cx);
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
                self.set_error_toast(format!("创建失败：{err}"), cx);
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
                    self.close_tab(idx, window, cx);
                }
            }
            CommandId::CloseOtherTabs => {
                if let Some(idx) = self.active_tab {
                    self.request_close_other_tabs(idx, window, cx);
                }
            }
            CommandId::CloseAllTabs => {
                self.request_close_all_tabs(window, cx);
            }
            CommandId::ReopenClosedTab => {
                self.reopen_last_closed_tab(window, cx);
            }
            CommandId::QuickOpen => self.open_overlay(PaletteOverlayMode::QuickOpen, window, cx),
            CommandId::FindInFiles => {
                self.active_sidebar = SidebarTab::Search;
                self.set_sidebar_visible(true, cx);
                self.search_input.update(cx, |st, cx| st.focus(window, cx));
                cx.notify();
            }
            CommandId::FindInFile => {
                self.open_in_file_find(false, window, cx);
            }
            CommandId::FindAndReplaceInFile => {
                self.open_in_file_find(true, window, cx);
            }
            CommandId::SelectNextOccurrence => {
                self.dispatch_active_editor_action(Box::new(SelectNextOccurrence), window, cx);
            }
            CommandId::SelectAllOccurrences => {
                self.dispatch_active_editor_action(Box::new(SelectAllOccurrences), window, cx);
            }
            CommandId::FoldAll => {
                if let Some(idx) = self.active_tab
                    && let Some(OpenTabKind::Code { editor, .. }) =
                        self.tabs.get(idx).map(|t| &t.kind)
                {
                    editor.update(cx, |ed, cx| ed.fold_all(cx));
                    self.smooth_scroll.cancel();
                }
            }
            CommandId::UnfoldAll => {
                if let Some(idx) = self.active_tab
                    && let Some(OpenTabKind::Code { editor, .. }) =
                        self.tabs.get(idx).map(|t| &t.kind)
                {
                    editor.update(cx, |ed, cx| ed.unfold_all(cx));
                    self.smooth_scroll.cancel();
                }
            }
            CommandId::GoToDefinition => {
                self.dispatch_active_editor_action(Box::new(GoToDefinition), window, cx);
            }
            CommandId::TriggerCompletion => {
                self.dispatch_active_editor_action(Box::new(ShowCompletions), window, cx);
            }
            CommandId::ToggleWordWrap => {
                self.settings.word_wrap = !self.settings.word_wrap;
                self.sync_all_editors_settings(window, cx);
            }
            CommandId::ToggleMinimap => {
                self.settings.minimap_enabled = !self.settings.minimap_enabled;
                self.save_settings();
                cx.notify();
            }
            CommandId::ToggleReducedMotion => {
                let next = if self.is_reduced_motion() {
                    MotionPreference::Full
                } else {
                    MotionPreference::Reduced
                };
                self.set_motion_preference(next, cx);
            }
            CommandId::ShowExplorer => {
                self.active_sidebar = SidebarTab::Explorer;
                self.set_sidebar_visible(true, cx);
            }
            CommandId::ShowSearch => {
                self.active_sidebar = SidebarTab::Search;
                self.set_sidebar_visible(true, cx);
            }
            CommandId::ShowScm => {
                self.active_sidebar = SidebarTab::Scm;
                self.set_sidebar_visible(true, cx);
                self.refresh_git_status();
                cx.notify();
            }
            CommandId::ShowExtensions => {
                self.active_sidebar = SidebarTab::Extensions;
                self.set_sidebar_visible(true, cx);
                self.installed_exts = self.ext_manager.list_installed();
                cx.notify();
            }
            CommandId::ToggleSidebar => {
                self.set_sidebar_visible(!self.sidebar_visible, cx);
            }
            CommandId::TogglePanel | CommandId::ToggleTerminal => {
                if !self.panel_visible && self.terminal_groups.is_empty() {
                    self.create_terminal_group(None, window, cx);
                } else {
                    let next = !self.panel_visible;
                    self.set_panel_visible(next, cx);
                    if next
                        && let Some(term) = self.active_terminal_entity()
                    {
                        let fh = term.read(cx).focus_handle(cx);
                        fh.focus(window, cx);
                    }
                }
            }
            CommandId::NewTerminal => self.create_terminal_group(None, window, cx),
            CommandId::SplitTerminal => self.split_active_terminal(window, cx),
            CommandId::KillTerminal => {
                let g = self.active_terminal_group;
                let p = self.active_terminal_pane;
                self.close_terminal_pane(g, p, cx);
            }
            CommandId::ToggleTheme => self.toggle_theme(cx),
            CommandId::OpenSettings | CommandId::ManageWorkspaceTrust => {
                self.open_settings_tab(cx);
            }
            CommandId::GitInit => self.run_git_init(cx),
            CommandId::GitStageAll => self.run_git_stage_all(cx),
            CommandId::GitUnstageAll => self.run_git_unstage_all(cx),
            CommandId::GitDiscardAll => self.run_git_discard_all(cx),
            CommandId::GitCommit => self.run_git_commit(window, cx),
            CommandId::GitRefresh => {
                self.refresh_git_status();
                cx.notify();
            }
            CommandId::GitPull => self.run_git_pull(cx),
            CommandId::GitPush => self.run_git_push(cx),
            CommandId::GitSync => self.run_git_sync(cx),
            CommandId::GitStash => self.run_git_stash_save(cx),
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

    fn dispatch_active_editor_action(
        &self,
        action: Box<dyn gpui::Action>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(idx) = self.active_tab
            && let Some(OpenTabKind::Code { editor, .. }) = self.tabs.get(idx).map(|t| &t.kind)
        {
            editor.update(cx, |ed, cx| ed.focus(window, cx));
            window.dispatch_action(action, cx);
        }
    }

    fn on_global_key_down(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.folder_picker.is_some() {
            return;
        }
        let mods = ev.keystroke.modifiers;
        let key = ev.keystroke.key.as_str();
        if self.pending_discard.is_some() {
            if key == "escape" {
                self.pending_discard = None;
                cx.notify();
            }
            cx.stop_propagation();
            return;
        }
        if self.branch_picker_open {
            if key == "escape" {
                self.branch_picker_open = false;
                cx.stop_propagation();
                cx.notify();
            }
            return;
        }

        if self.has_close_prompt() {
            if key == "escape" {
                self.cancel_close_session(window, cx);
                cx.stop_propagation();
            } else if key == "enter" && !mods.control && !mods.alt && !mods.shift {
                self.confirm_save_prompted_tab(window, cx);
                cx.stop_propagation();
            }
            return;
        }

        if self.overlay_mode.is_some() {
            match key {
                "escape" => {
                    self.close_overlay(true, window, cx);
                    cx.stop_propagation();
                }
                "down" => {
                    self.move_overlay_selection(1, cx);
                    cx.stop_propagation();
                }
                "up" => {
                    self.move_overlay_selection(-1, cx);
                    cx.stop_propagation();
                }
                "pagedown" => {
                    self.move_overlay_selection(6, cx);
                    cx.stop_propagation();
                }
                "pageup" => {
                    self.move_overlay_selection(-6, cx);
                    cx.stop_propagation();
                }
                "enter" => {
                    self.accept_selected_overlay_result(window, cx);
                    cx.stop_propagation();
                }
                _ => {}
            }
            return;
        }

        if key == "escape" {
            if self.tab_context_menu.take().is_some() {
                cx.notify();
                return;
            }
            if self.breadcrumb_dropdown.take().is_some() {
                cx.notify();
                return;
            }
            if self.workspace_menu {
                self.close_workspace_menu(window, cx);
                return;
            }
            if self.in_file_find_open {
                self.close_in_file_find(window, cx);
                return;
            }
        }

        if key.eq_ignore_ascii_case("f3") && self.in_file_find_open {
            if mods.shift {
                self.find_prev_in_file(window, cx);
            } else {
                self.find_next_in_file(window, cx);
            }
            cx.stop_propagation();
            return;
        }

        if mods.alt && !mods.control && !mods.shift && key.eq_ignore_ascii_case("z") {
            self.execute_command(CommandId::ToggleWordWrap, window, cx);
            cx.stop_propagation();
            return;
        }

        if mods.control && mods.shift {
            match key.to_ascii_lowercase().as_str() {
                "p" => self.execute_command(CommandId::ShowCommandPalette, window, cx),
                "e" => self.execute_command(CommandId::ShowExplorer, window, cx),
                "f" => self.execute_command(CommandId::FindInFiles, window, cx),
                "g" => self.execute_command(CommandId::ShowScm, window, cx),
                "x" => self.execute_command(CommandId::ShowExtensions, window, cx),
                "s" => self.execute_command(CommandId::SaveAll, window, cx),
                "t" => self.execute_command(CommandId::ReopenClosedTab, window, cx),
                "`" => self.execute_command(CommandId::NewTerminal, window, cx),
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
                "h" => self.execute_command(CommandId::FindAndReplaceInFile, window, cx),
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
            self.sync_open_tabs_to_lsp(cx);
            self.set_toast("已信任当前工作区", cx);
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

    fn on_drag_move(&mut self, ev: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(mut td) = self.tab_drag {
            let x = f32::from(ev.position.x);
            td.current_x = x;
            if !td.active && (x - td.start_x).abs() > 6.0 {
                td.active = true;
            }
            if td.active {
                let mut target = td.source_idx;
                for (i, tab) in self.tabs.iter().enumerate() {
                    if let Some(&(left, width)) = self.tab_bounds.get(&tab.id)
                        && x >= left
                        && x <= left + width
                    {
                        target = i;
                        break;
                    }
                }
                td.target_idx = target;
            }
            self.tab_drag = Some(td);
            cx.notify();
            return;
        }
        let Some(drag) = self.drag_state else {
            return;
        };
        let x = f32::from(ev.position.x);
        let y = f32::from(ev.position.y);
        let dx = x - drag.start_x;
        let dy = y - drag.start_y;
        match drag.kind {
            DragKind::SidebarWidth => {
                self.settings.sidebar_width = (drag.initial_value + dx).clamp(180.0, 560.0);
            }
            DragKind::ScmSplit { height } => {
                self.settings.scm_changes_ratio = Some(scm_height_ratio(drag.initial_value + dy, height));
            }
            DragKind::PanelHeight => {
                let max_h = (f32::from(window.viewport_size().height) - 180.0).max(200.0);
                self.settings.panel_height = (drag.initial_value - dy).clamp(120.0, max_h);
                self.panel_maximized = false;
            }
            DragKind::TerminalListWidth => {
                self.settings.terminal_list_width = (drag.initial_value - dx).clamp(120.0, 320.0);
            }
            DragKind::TerminalSplit { group_idx, left_idx } => {
                if let Some(grp) = self.terminal_groups.get_mut(group_idx)
                    && left_idx + 1 < grp.ratios.len()
                {
                    let total_w = (f32::from(window.viewport_size().width)
                        - if self.sidebar_visible {
                            self.settings.sidebar_width
                        } else {
                            0.0
                        }
                        - 48.0
                        - self.settings.terminal_list_width)
                        .max(300.0);
                    let delta_ratio = dx / total_w;
                    let pair_sum = grp.ratios[left_idx] + grp.ratios[left_idx + 1];
                    let new_left = (drag.initial_value + delta_ratio)
                        .clamp(0.15, (pair_sum - 0.15).max(0.15));
                    grp.ratios[left_idx] = new_left;
                    grp.ratios[left_idx + 1] = pair_sum - new_left;
                }
            }
        }
        cx.notify();
    }

    fn on_drag_end(&mut self, _ev: &MouseUpEvent, _window: &mut Window, cx: &mut Context<Self>) {
        if let Some(td) = self.tab_drag.take() {
            if td.active && td.source_idx != td.target_idx {
                self.commit_tab_reorder(td.source_idx, td.target_idx, cx);
            } else {
                cx.notify();
            }
        }
        if self.minimap_dragging {
            self.minimap_dragging = false;
            cx.notify();
        }
        if self.drag_state.take().is_some() {
            self.save_settings();
            cx.notify();
        }
    }

    fn apply_minimap_scroll_y(&mut self, pointer_window_y: f32, cx: &mut Context<Self>) {
        self.smooth_scroll.cancel();
        let Some(bounds) = self.minimap_bounds else {
            return;
        };
        let Some(idx) = self.active_tab else {
            return;
        };
        let Some(OpenTabKind::Code { editor, .. }) = self.tabs.get(idx).map(|t| &t.kind) else {
            return;
        };
        let local_y = pointer_window_y - f32::from(bounds.origin.y);
        let mm_h = f32::from(bounds.size.height);
        let editor = editor.clone();
        editor.update(cx, |ed, cx| {
            let total_rows = ed.display_map().display_row_count().max(1);
            let line_h = ed.line_height().map(f32::from).unwrap_or(22.0);
            let vp_h = f32::from(ed.input_bounds().size.height).max(200.0);
            let cur_offset = ed.scroll_offset();
            let layout = compute_minimap_layout(
                total_rows,
                line_h,
                vp_h,
                f32::from(cur_offset.y),
                mm_h,
            );
            let target_y = pointer_y_to_editor_scroll_y(local_y, &layout, mm_h);
            // 仅移动视口偏移，严禁修改光标或选区
            ed.set_scroll_offset(point(cur_offset.x, px(target_y)), cx);
        });
        cx.notify();
    }

    fn handle_editor_smooth_wheel(
        &mut self,
        delta_lines_y: f32,
        cx: &mut Context<Self>,
    ) {
        let Some(idx) = self.active_tab else {
            return;
        };
        let Some(OpenTabKind::Code { editor, .. }) = self.tabs.get(idx).map(|t| &t.kind) else {
            return;
        };
        let smooth_on = self.settings.smooth_scrolling && !self.is_reduced_motion();
        let editor = editor.clone();
        let now = std::time::Instant::now();
        editor.update(cx, |ed, cx| {
            let total_rows = ed.display_map().display_row_count().max(1);
            let line_h = ed.line_height().map(f32::from).unwrap_or(22.0);
            let vp_h = f32::from(ed.input_bounds().size.height).max(200.0);
            let max_scroll = ((total_rows as f32) * line_h - vp_h).max(0.0);
            let cur = ed.scroll_offset();
            let delta_px = delta_lines_y * line_h * 3.0;
            let next_y = self.smooth_scroll.add_delta(
                f32::from(cur.y),
                delta_px,
                -max_scroll,
                0.0,
                smooth_on,
                now,
            );
            ed.set_scroll_offset(point(cur.x, px(next_y)), cx);
        });
        cx.notify();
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

        let mut needs_frame = false;
        if let Some(m) = &self.motion {
            if m.is_done() {
                let closing = m.to == 0.0;
                self.motion = None;
                if closing {
                    self.rebuild_file_tree();
                }
            } else {
                needs_frame = true;
            }
        }
        needs_frame |= self.sidebar_anim.tick();
        needs_frame |= self.panel_anim.tick();
        needs_frame |= self.overlay_motion.tick();
        needs_frame |= self.workspace_menu_motion.tick();
        needs_frame |= self.tab_indicator_x.tick();
        needs_frame |= self.tab_indicator_w.tick();

        if self.smooth_scroll.is_active() {
            let now = std::time::Instant::now();
            if let Some(next_y) = self.smooth_scroll.step(now) {
                if let Some(idx) = self.active_tab
                    && let Some(OpenTabKind::Code { editor, .. }) =
                        self.tabs.get(idx).map(|t| &t.kind)
                {
                    let editor = editor.clone();
                    editor.update(cx, |ed, cx| {
                        let cur_x = ed.scroll_offset().x;
                        ed.set_scroll_offset(point(cur_x, px(next_y)), cx);
                    });
                }
                if self.smooth_scroll.is_active() {
                    needs_frame = true;
                }
            }
        }

        let toast_opacity = if let Some(toast) = &self.status_toast {
            let elapsed_ms = toast.created_at.elapsed().as_millis() as f32;
            let fade_ms = TOAST_FADE_MS as f32;
            if self.is_reduced_motion() {
                if !toast.is_error && elapsed_ms >= TOAST_HOLD_MS as f32 {
                    self.status_toast = None;
                    0.0
                } else {
                    1.0
                }
            } else if toast.is_error {
                if elapsed_ms < fade_ms {
                    needs_frame = true;
                    (elapsed_ms / fade_ms).clamp(0.0, 1.0)
                } else {
                    1.0
                }
            } else {
                let total = (TOAST_HOLD_MS + TOAST_FADE_MS) as f32;
                if elapsed_ms >= total {
                    self.status_toast = None;
                    0.0
                } else if elapsed_ms < fade_ms {
                    needs_frame = true;
                    (elapsed_ms / fade_ms).clamp(0.0, 1.0)
                } else if elapsed_ms > TOAST_HOLD_MS as f32 {
                    needs_frame = true;
                    (1.0 - (elapsed_ms - TOAST_HOLD_MS as f32) / fade_ms).clamp(0.0, 1.0)
                } else {
                    needs_frame = true;
                    1.0
                }
            }
        } else {
            0.0
        };

        if needs_frame {
            window.request_animation_frame();
        }
        let sidebar_frac = self.sidebar_anim.sample();
        let panel_frac = self.panel_anim.sample();
        let show_sidebar_box = self.sidebar_visible || sidebar_frac > 0.01;
        let show_panel_box = self.panel_visible || panel_frac > 0.01;
        let show_restricted_banner = self.workspace_root.is_some()
            && !self.workspace_trusted
            && !self.restricted_banner_dismissed;

        div()
            .id("gles-workbench-root")
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_global_key_down))
            .on_mouse_move(cx.listener(Self::on_drag_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_drag_end))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_drag_end))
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
                                .child(div().text_color(accent).child(gles_icon(GlesIcon::ShieldAlert, 14.0)))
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
                                        .child(gles_icon(GlesIcon::Close, 13.0)),
                                ),
                        ),
                )
            })
            // 3. 主体区域（左侧 4 图标活动栏 + 可拖动改宽侧栏 + 中央编辑/Diff + 可拖动改高底部终端面板）
            .child(
                div()
                    .flex_1()
                    .min_h(px(0.0))
                    .flex()
                    .flex_row()
                    .child(self.render_activity_bar(cx))
                    .when(show_sidebar_box, |d| {
                        let start_w = self.settings.sidebar_width;
                        let is_dragging = matches!(
                            self.drag_state,
                            Some(ActiveDrag {
                                kind: DragKind::SidebarWidth,
                                ..
                            })
                        );
                        d.child(self.render_sidebar(sidebar_frac, cx))
                            .when(self.sidebar_visible, |d| {
                                d.child(
                                    div()
                                        .id("resize-sidebar-handle")
                                        .w(px(5.0))
                                        .ml(px(-2.0))
                                        .mr(px(-2.0))
                                        .h_full()
                                        .flex_shrink_0()
                                        .cursor(CursorStyle::ResizeLeftRight)
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(move |this, ev: &MouseDownEvent, _w, cx| {
                                                this.drag_state = Some(ActiveDrag {
                                                    kind: DragKind::SidebarWidth,
                                                    start_x: f32::from(ev.position.x),
                                                    start_y: f32::from(ev.position.y),
                                                    initial_value: start_w,
                                                });
                                                cx.stop_propagation();
                                                cx.notify();
                                            }),
                                        )
                                        .hover(|s| s.bg(to_hsla_alpha(p.accent, 0.35)))
                                        .child(
                                            div()
                                                .w(px(if is_dragging { 2.0 } else { 1.0 }))
                                                .h_full()
                                                .bg(if is_dragging { accent } else { border }),
                                        ),
                                )
                            })
                    })
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .h_full()
                            .flex()
                            .flex_col()
                            .child(div().flex_1().min_h(px(0.0)).child(self.render_editor_area(cx)))
                            .when(show_panel_box, |d| {
                                let start_h = self.settings.panel_height;
                                let is_dragging = matches!(
                                    self.drag_state,
                                    Some(ActiveDrag {
                                        kind: DragKind::PanelHeight,
                                        ..
                                    })
                                );
                                d.when(self.panel_visible, |d| {
                                    d.child(
                                        div()
                                            .id("resize-panel-handle")
                                            .w_full()
                                            .h(px(5.0))
                                            .mt(px(-2.0))
                                            .mb(px(-2.0))
                                            .flex_shrink_0()
                                            .cursor(CursorStyle::ResizeUpDown)
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .on_mouse_down(
                                                MouseButton::Left,
                                                cx.listener(move |this, ev: &MouseDownEvent, _w, cx| {
                                                    this.drag_state = Some(ActiveDrag {
                                                        kind: DragKind::PanelHeight,
                                                        start_x: f32::from(ev.position.x),
                                                        start_y: f32::from(ev.position.y),
                                                        initial_value: start_h,
                                                    });
                                                    cx.stop_propagation();
                                                    cx.notify();
                                                }),
                                            )
                                            .hover(|s| s.bg(to_hsla_alpha(p.accent, 0.35)))
                                            .child(
                                                div()
                                                    .h(px(if is_dragging { 2.0 } else { 1.0 }))
                                                    .w_full()
                                                    .bg(if is_dragging { accent } else { border }),
                                            ),
                                    )
                                })
                                .child(self.render_bottom_panel(panel_frac, window, cx))
                            }),
                    ),
            )
            // 4. 底部 24px 状态栏
            .child(self.render_status_bar(window, cx))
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
            .when(self.branch_picker_open, |d| {
                d.child(self.render_branch_picker(cx))
            })
            .when(self.workspace_menu_motion.is_visible(), |d| {
                d.child(self.workspace_popup(cx))
            })
            .when_some(self.tab_context_menu.clone(), |d, menu| {
                d.child(self.render_tab_context_menu(menu, cx))
            })
            .when_some(self.pending_discard.as_ref(), |d, target| {
                d.child(self.render_discard_prompt(target, cx))
            })
            .when(self.has_close_prompt(), |d| {
                d.child(self.render_close_prompt(cx))
            })
            // 6. 命令面板 / 快速打开文件浮层（200ms 淡入/淡出 + 4px 轻位移，关闭中立即不拦截点击）
            .when(self.overlay_motion.is_visible(), |d| {
                let mode = self.overlay_mode.unwrap_or(self.overlay_last_mode);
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
            // 轻提示条（普通通知自动淡出，错误通知允许手动关闭且不自动消失）
            .when_some(self.status_toast.clone(), |d, toast| {
                d.child(
                    div()
                        .absolute()
                        .bottom(px(34.0))
                        .right(px(16.0))
                        .opacity(toast_opacity)
                        .px_3()
                        .py_1p5()
                        .rounded(px(6.0))
                        .bg(rail)
                        .border_1()
                        .border_color(if toast.is_error { danger } else { accent })
                        .shadow_md()
                        .text_xs()
                        .flex()
                        .items_center()
                        .gap_3()
                        .child(toast.message)
                        .child(
                            div()
                                .id("toast-close")
                                .cursor_pointer()
                                .text_color(muted)
                                .on_click(cx.listener(|this, _, _w, cx| {
                                    this.status_toast = None;
                                    cx.notify();
                                }))
                                .child(gles_icon(GlesIcon::Close, 12.0)),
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

        let viewport_w = f32::from(window.viewport_size().width);
        let narrow = viewport_w < 1080.0;
        let center_label = self
            .workspace_root
            .as_deref()
            .and_then(|r| r.file_name())
            .and_then(|s| s.to_str())
            .map(|name| {
                if narrow {
                    name.to_string()
                } else {
                    format!("{name}  (Ctrl+P 转到文件)")
                }
            })
            .unwrap_or_else(|| {
                if narrow {
                    "搜索命令…".to_string()
                } else {
                    "GlesCode  (Ctrl+Shift+P 命令面板)".to_string()
                }
            });

        let tool_btn = |id: &'static str, icon: GlesIcon, cmd: CommandId, cx: &mut Context<Self>| {
            div()
                .id(id)
                .w(px(28.0))
                .h(px(26.0))
                .rounded(px(5.0))
                .flex()
                .items_center()
                .justify_center()
                .text_color(text)
                .cursor_pointer()
                .hover(|s| s.bg(hover_bg))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.execute_command(cmd, window, cx);
                }))
                .child(gles_icon(icon, 14.5))
        };

        let is_max = is_window_maximized(window);

        div()
            .id("gles-titlebar")
            .w_full()
            .h(px(36.0))
            .bg(rail)
            .border_b_1()
            .border_color(border)
            .pl_3()
            .pr_1()
            .flex()
            .items_center()
            .gap_2()
            // 左侧品牌标记（可拖动窗口 / 双击最大化还原）
            .child(
                div()
                    .id("tb-brand-drag")
                    .h_full()
                    .pr_2()
                    .flex()
                    .items_center()
                    .gap_2()
                    .window_control_area(WindowControlArea::Drag)
                    .on_double_click(|_, window, _| toggle_window_maximize(window))
                    .child(gles_brand_badge(20.0, p))
                    .when(!narrow, |d| {
                        d.child(
                            div()
                                .text_sm()
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .child("GlesCode"),
                        )
                    }),
            )
            .child(
                div()
                    .id("workspace-switch")
                    .flex()
                    .items_center()
                    .gap_1()
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .bg(hover_bg)
                    .text_xs()
                    .cursor_pointer()
                    .hover(|d| d.text_color(accent))
                    .child(
                        self.workspace_root
                            .as_ref()
                            .and_then(|p| p.file_name())
                            .map(|s| s.to_string_lossy().to_string())
                            .unwrap_or_else(|| "工作区".into()),
                    )
                    .child(gles_icon(GlesIcon::ChevronDown, 12.))
                    .on_click(cx.listener(|this, _, window, cx| {
                        if this.workspace_menu {
                            this.close_workspace_menu(window, cx);
                        } else {
                            this.open_workspace_menu(cx);
                        }
                    })),
            )
            // 左侧弹性拖动热区（支持最大化时拖动取消最大化 Aero Snap）
            .child(
                div()
                    .id("tb-drag-left")
                    .flex_1()
                    .h_full()
                    .min_w(px(16.0))
                    .window_control_area(WindowControlArea::Drag)
                    .on_double_click(|_, window, _| toggle_window_maximize(window)),
            )
            // 居中命令中心条（可点击，不被拖动拦截，窄窗口自动收缩）
            .child(
                div()
                    .id("gles-command-center")
                    .w(px(if narrow { 220.0 } else { 360.0 }))
                    .h(px(24.0))
                    .px_3()
                    .rounded(px(7.0))
                    .bg(bg)
                    .border_1()
                    .border_color(border)
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap_1p5()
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
                    .child(gles_icon(GlesIcon::Search, 13.0))
                    .child(center_label),
            )
            // 右侧弹性拖动热区
            .child(
                div()
                    .id("tb-drag-right")
                    .flex_1()
                    .h_full()
                    .min_w(px(16.0))
                    .window_control_area(WindowControlArea::Drag)
                    .on_double_click(|_, window, _| toggle_window_maximize(window)),
            )
            // 右侧快捷工具 + 原生风格窗口控制按钮
            .child(
                div()
                    .h_full()
                    .flex()
                    .items_center()
                    .gap_0p5()
                    .child(tool_btn("tb-open-folder", GlesIcon::FolderOpen, CommandId::OpenFolder, cx))
                    .child(tool_btn("tb-sidebar", GlesIcon::PanelLeft, CommandId::ToggleSidebar, cx))
                    .child(tool_btn("tb-panel", GlesIcon::PanelBottom, CommandId::TogglePanel, cx))
                    .child(tool_btn("tb-term", GlesIcon::Terminal, CommandId::ToggleTerminal, cx))
                    .child(tool_btn(
                        "tb-theme",
                        if p.is_dark { GlesIcon::Sun } else { GlesIcon::Moon },
                        CommandId::ToggleTheme,
                        cx,
                    ))
                    .child(tool_btn("tb-cmd", GlesIcon::Command, CommandId::ShowCommandPalette, cx))
                    .child(div().w(px(1.0)).h(px(16.0)).mx_1p5().bg(border))
                    .child(
                        div()
                            .id("win-min")
                            .w(px(36.0))
                            .h(px(28.0))
                            .rounded(px(4.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_color(text)
                            .cursor_pointer()
                            .hover(|s| s.bg(hover_bg))
                            .on_click(|_, window, _| window.minimize_window())
                            .child(gles_icon(GlesIcon::Minus, 13.5)),
                    )
                    .child(
                        div()
                            .id("win-max")
                            .w(px(36.0))
                            .h(px(28.0))
                            .rounded(px(4.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_color(text)
                            .cursor_pointer()
                            .hover(|s| s.bg(hover_bg))
                            .on_click(cx.listener(|_, _, window, cx| {
                                toggle_window_maximize(window);
                                cx.notify();
                            }))
                            .child(gles_icon(
                                if is_max {
                                    GlesIcon::Restore
                                } else {
                                    GlesIcon::Maximize
                                },
                                12.5,
                            )),
                    )
                    .child(
                        div()
                            .id("win-close")
                            .w(px(36.0))
                            .h(px(28.0))
                            .rounded(px(4.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_color(text)
                            .cursor_pointer()
                            .hover(|s| s.bg(danger).text_color(gpui::white()))
                            .on_click(cx.listener(|this, _, window, cx| {
                                if this.request_leave_workspace(
                                    close_guard::AfterCloseAction::CloseWindow,
                                    Some(window),
                                    cx,
                                ) {
                                    window.remove_window();
                                }
                            }))
                            .child(gles_icon(GlesIcon::Close, 13.5)),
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

        let git_count = self.git_status.staged.len()
            + self.git_status.unstaged.len()
            + self.git_status.conflicted.len();

        let items = [
            (SidebarTab::Explorer, "ab-explorer", GlesIcon::Files, "资源管理器 (Ctrl+Shift+E)"),
            (SidebarTab::Search, "ab-search", GlesIcon::Search, "全局搜索 (Ctrl+Shift+F)"),
            (SidebarTab::Scm, "ab-scm", GlesIcon::GitBranch, "源代码管理 (Ctrl+Shift+G)"),
            (SidebarTab::Extensions, "ab-ext", GlesIcon::Blocks, "扩展 (Ctrl+Shift+X)"),
        ];

        div()
            .w(px(48.0))
            .h_full()
            .flex_shrink_0()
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
                            this.set_sidebar_visible(false, cx);
                        } else {
                            this.active_sidebar = tab;
                            this.set_sidebar_visible(true, cx);
                            if tab == SidebarTab::Scm {
                                this.refresh_git_status();
                            } else if tab == SidebarTab::Extensions {
                                this.installed_exts = this.ext_manager.list_installed();
                            }
                            cx.notify();
                        }
                    }))
                    .child(gles_icon(icon, 19.0))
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

    pub(crate) fn render_scm_split(
        &self,
        changes: gpui::Div,
        history: gpui::Div,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        // 使用本次布局的实际高度，避免把标题栏、提交框和缩放比例算进拖动距离。
        let height = Rc::new(std::cell::Cell::new(0.0_f32));
        let list_height = Rc::new(std::cell::Cell::new(0.0_f32));
        let measured = height.clone();
        let measured_list = list_height.clone();
        let ratio = self.settings.scm_changes_ratio;
        let expanded = self.show_commit_history;
        let dragging = matches!(self.drag_state.map(|d| d.kind), Some(DragKind::ScmSplit { .. }));
        let accent = to_hsla(self.palette.accent);
        let border = to_hsla(self.palette.line);
        let hover = to_hsla_alpha(self.palette.accent, 0.45);

        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .overflow_hidden()
            .on_prepaint(move |bounds, _, _| measured.set(bounds.size.height.into()))
            .child(
                div()
                    .id("scm-list-scroll")
                    .when(!expanded, |d| d.flex_1().min_h_0())
                    .when(expanded, |d| {
                        let d = d.min_h(px(SCM_MIN_LIST));
                        match ratio {
                            Some(r) => d.h(gpui::relative(r.clamp(0., 1.))),
                            None => d.max_h(gpui::relative(0.60)),
                        }
                    })
                    .overflow_y_scroll()
                    .on_prepaint(move |bounds, _, _| measured_list.set(bounds.size.height.into()))
                    .child(changes),
            )
            .when(expanded, |d| d.child(
                div()
                    .id("scm-resize")
                    .w_full()
                    .h(px(SCM_DIVIDER))
                    .flex_none()
                    .flex()
                    .items_center()
                    .cursor(CursorStyle::ResizeUpDown)
                    .hover(move |s| s.bg(hover))
                    .child(div().w_full().h(px(if dragging { 2. } else { 1. }))
                        .bg(if dragging { accent } else { border }))
                    .on_mouse_down(MouseButton::Left, cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                        if ev.click_count >= 2 {
                            this.drag_state = None;
                            this.settings.scm_changes_ratio = None;
                            this.save_settings();
                        } else if height.get() > 0. {
                            this.drag_state = Some(ActiveDrag {
                                kind: DragKind::ScmSplit { height: height.get() },
                                start_x: ev.position.x.into(),
                                start_y: ev.position.y.into(),
                                initial_value: list_height.get(),
                            });
                        }
                        cx.stop_propagation();
                        cx.notify();
                    }))
            ))
            .child(history.when(expanded, |d| d.flex_1().min_h(px(SCM_MIN_HISTORY))).when(!expanded, |d| d.flex_none()))
    }

    fn render_sidebar(&self, open_fraction: f32, cx: &mut Context<Self>) -> impl IntoElement {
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
        let target_w = self.settings.sidebar_width.clamp(180.0, 560.0);
        let current_w = (target_w * open_fraction.clamp(0.0, 1.0)).max(0.0);

        div()
            .w(px(current_w))
            .h_full()
            .flex_shrink_0()
            .overflow_hidden()
            .opacity(open_fraction.clamp(0.0, 1.0))
            .bg(rail)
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
                        SidebarTab::Extensions => {
                            self.render_extensions_sidebar(cx).into_any_element()
                        }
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
                                    .w(px(22.0))
                                    .h(px(22.0))
                                    .rounded(px(4.0))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_color(muted)
                                    .cursor_pointer()
                                    .hover(|s| s.bg(hover_bg).text_color(text))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.new_item_creating = Some((root_for_file.clone(), false));
                                        this.new_item_input.update(cx, |st, cx| st.focus(window, cx));
                                        cx.notify();
                                    }))
                                    .child(gles_icon(GlesIcon::FilePlus, 13.5)),
                            )
                            .child(
                                div()
                                    .id("exp-new-dir")
                                    .w(px(22.0))
                                    .h(px(22.0))
                                    .rounded(px(4.0))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_color(muted)
                                    .cursor_pointer()
                                    .hover(|s| s.bg(hover_bg).text_color(text))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.new_item_creating = Some((root_for_dir.clone(), true));
                                        this.new_item_input.update(cx, |st, cx| st.focus(window, cx));
                                        cx.notify();
                                    }))
                                    .child(gles_icon(GlesIcon::FolderPlus, 13.5)),
                            )
                            .child(
                                div()
                                    .id("exp-refresh")
                                    .w(px(22.0))
                                    .h(px(22.0))
                                    .rounded(px(4.0))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_color(muted)
                                    .cursor_pointer()
                                    .hover(|s| s.bg(hover_bg).text_color(text))
                                    .on_click(cx.listener(|this, _, _w, cx| {
                                        this.rebuild_file_tree();
                                        this.refresh_git_status();
                                        cx.notify();
                                    }))
                                    .child(gles_icon(GlesIcon::Refresh, 13.0)),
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
                        let expanded = row.expanded;
                        let transition = self
                            .motion
                            .as_ref()
                            .filter(|m| path != m.path && path.starts_with(&m.path));
                        let fraction = transition.map_or(1., Motion::progress);
                        let closing = transition.is_some_and(|m| m.to == 0.);
                        div()
                            .id(("tree-row", i))
                            .flex_none()
                            .overflow_hidden()
                            .h(px(27. * fraction))
                            .opacity(fraction)
                            .pl(px(8.0 + row.depth as f32 * 14.0))
                            .pr_2()
                            .rounded(px(5.0))
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .justify_between()
                            .text_xs()
                            .hover(|s| s.bg(hover_bg))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                if closing {
                                    return;
                                }
                                if is_dir {
                                    let was_open = this.expanded_dirs.remove(&path);
                                    if !was_open {
                                        this.expanded_dirs.insert(path.clone());
                                    }
                                    let from = this
                                        .motion
                                        .as_ref()
                                        .filter(|m| m.path == path)
                                        .map_or(if was_open { 1. } else { 0. }, Motion::progress);
                                    let reduced = this.is_reduced_motion();
                                    this.motion = (!reduced).then(|| Motion {
                                        path: path.clone(),
                                        start: std::time::Instant::now(),
                                        from,
                                        to: if was_open { 0.0 } else { 1.0 },
                                        reduced,
                                    });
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
                                    .when(is_dir, |d| {
                                        d.child(div().text_color(muted).child(gles_icon(
                                            if expanded {
                                                GlesIcon::ChevronDown
                                            } else {
                                                GlesIcon::ChevronRight
                                            },
                                            12.0,
                                        )))
                                        .child(div().text_color(accent).child(gles_icon(
                                            if expanded {
                                                GlesIcon::FolderOpen
                                            } else {
                                                GlesIcon::Folder
                                            },
                                            13.5,
                                        )))
                                    })
                                    .when(!is_dir, |d| {
                                        d.child(div().w(px(12.0))).child(
                                            div()
                                                .text_color(muted)
                                                .child(gles_icon(GlesIcon::File, 13.0)),
                                        )
                                    })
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
                        let hit_clone = hit.clone();
                        div()
                            .id(("search-hit", i))
                            .p_1p5()
                            .rounded(px(5.0))
                            .cursor_pointer()
                            .hover(|s| s.bg(hover_bg))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.open_global_search_hit(&hit_clone, window, cx);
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

    fn render_editor_area(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette.clone();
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
        let is_diff = matches!(
            self.tabs[active_idx].kind,
            OpenTabKind::Diff { .. } | OpenTabKind::CommitDiff { .. }
        );
        let tab_titles = tabs::disambiguated_tab_titles(&self.tabs);
        let drag_target = self.tab_drag.filter(|d| d.active).map(|d| d.target_idx);
        let drag_source = self.tab_drag.filter(|d| d.active).map(|d| d.source_idx);

        // 确保当前活动代码标签的小地图采样缓存与文档/显示行版本同步（未变更时 O(1) 跳过）
        let minimap_snapshot = if self.settings.minimap_enabled {
            if let OpenTabKind::Code {
                doc,
                editor,
                git_gutter,
                minimap_cache,
                ..
            } = &mut self.tabs[active_idx].kind
            {
                let ed_ref = editor.read(cx);
                minimap_cache.ensure_updated(doc.version(), ed_ref);
                Some((
                    editor.clone(),
                    minimap_cache.clone(),
                    git_gutter.snapshot(),
                ))
            } else {
                None
            }
        } else {
            None
        };
        let search_rows = minimap_snapshot
            .as_ref()
            .map(|(ed, _, _)| self.search_match_display_rows(ed.read(cx)))
            .unwrap_or_default();

        let active_tab_id = self.tabs[active_idx].id;
        let has_indicator = self.tab_bounds.contains_key(&active_tab_id);
        let ind_x = self.tab_indicator_x.sample();
        let ind_w = self.tab_indicator_w.sample();
        let wb_for_bar = cx.weak_entity();
        let breadcrumbs_el = self.render_breadcrumbs(active_idx, cx);

        div()
            .size_full()
            .bg(bg)
            .flex()
            .flex_col()
            // 标签栏（支持拖动重排、右键菜单、同名消歧与滑动雾蓝指示条）
            .child(
                div()
                    .h(px(34.0))
                    .bg(rail)
                    .border_b_1()
                    .border_color(border)
                    .relative()
                    .flex()
                    .items_center()
                    .justify_between()
                    .on_prepaint(move |bounds, _, cx| {
                        let _ = wb_for_bar.update(cx, |wb, _| {
                            wb.tab_bar_left = f32::from(bounds.origin.x);
                        });
                    })
                    .child(
                        div()
                            .id("ed-tab-strip")
                            .flex()
                            .items_center()
                            .h_full()
                            .overflow_x_hidden()
                            .relative()
                            .children(self.tabs.iter().enumerate().map(|(i, tab)| {
                                let active = i == active_idx;
                                let dirty = tab.is_dirty();
                                let tab_id = tab.id;
                                let title = tab_titles[i].clone();
                                let is_drop_target = drag_target == Some(i) && drag_source != Some(i);
                                let wb_weak = cx.weak_entity();
                                div()
                                    .id(("ed-tab", tab_id))
                                    .h_full()
                                    .px_3()
                                    .border_r_1()
                                    .border_color(border)
                                    .when(is_drop_target, |d| d.border_l_2().border_color(accent))
                                    .when(active && !has_indicator, |d| {
                                        d.border_t_2().border_color(accent)
                                    })
                                    .bg(if active { bg } else { rail })
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .cursor_pointer()
                                    .text_xs()
                                    .text_color(if active { text } else { muted })
                                    .on_prepaint(move |bounds, _, cx| {
                                        let left = f32::from(bounds.origin.x);
                                        let width = f32::from(bounds.size.width);
                                        let _ = wb_weak.update(cx, |wb, _| {
                                            let prev = wb.tab_bounds.insert(tab_id, (left, width));
                                            if wb.active_tab.and_then(|ai| wb.tabs.get(ai)).is_some_and(|t| t.id == tab_id)
                                                && prev.is_none()
                                            {
                                                wb.tab_indicator_x.snap((left - wb.tab_bar_left).max(0.0));
                                                wb.tab_indicator_w.snap(width);
                                            }
                                        });
                                    })
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(move |this, ev: &MouseDownEvent, _w, cx| {
                                            this.tab_context_menu = None;
                                            this.tab_drag = Some(tabs::TabDragState {
                                                source_idx: i,
                                                start_x: f32::from(ev.position.x),
                                                current_x: f32::from(ev.position.x),
                                                active: false,
                                                target_idx: i,
                                            });
                                            this.activate_tab(i, cx);
                                        }),
                                    )
                                    .on_mouse_down(
                                        MouseButton::Right,
                                        cx.listener(move |this, ev: &MouseDownEvent, _w, cx| {
                                            this.tab_context_menu = Some(tabs::TabContextMenu {
                                                tab_idx: i,
                                                x: f32::from(ev.position.x),
                                                y: f32::from(ev.position.y),
                                            });
                                            cx.stop_propagation();
                                            cx.notify();
                                        }),
                                    )
                                    .child(
                                        div()
                                            .when(active, |d| {
                                                d.font_weight(gpui::FontWeight::SEMIBOLD)
                                            })
                                            .child(title),
                                    )
                                    .when(dirty, |d| {
                                        d.child(
                                            div().w(px(7.0)).h(px(7.0)).rounded_full().bg(accent),
                                        )
                                    })
                                    .child(
                                        div()
                                            .id(("ed-tab-close", tab_id))
                                            .px_1()
                                            .rounded(px(3.0))
                                            .hover(move |s| s.bg(hover_bg))
                                            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                                cx.stop_propagation();
                                            })
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.close_tab(i, window, cx);
                                                cx.stop_propagation();
                                            }))
                                            .child(gles_icon(GlesIcon::Close, 11.5)),
                                    )
                            }))
                            .when(has_indicator && ind_w > 1.0, |d| {
                                d.child(
                                    div()
                                        .absolute()
                                        .top_0()
                                        .left(px(ind_x))
                                        .w(px(ind_w))
                                        .h(px(2.0))
                                        .bg(accent),
                                )
                            }),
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
            // 面包屑路径条
            .when_some(breadcrumbs_el, |d, bc| d.child(bc))
            // 统一页内查找与替换栏 (Ctrl+F / Ctrl+H)
            .when(
                self.in_file_find_open && matches!(self.tabs[active_idx].kind, OpenTabKind::Code { .. }),
                |d| d.child(self.render_in_file_find_bar(cx)),
            )
            // 主编辑/Diff/设置内容区（代码模式含平滑滚轮捕获与右侧 GPU 小地图）
            .child(div().flex_1().min_h(px(0.0)).child(match &self.tabs[active_idx].kind {
                OpenTabKind::Code { editor, .. } => {
                    let editor = editor.clone();
                    let wb_scroll = cx.weak_entity();
                    let smooth_enabled = self.settings.smooth_scrolling && !self.is_reduced_motion();
                    let wheel_capture = canvas(
                        move |bounds, window, _| {
                            window.insert_hitbox(bounds, HitboxBehavior::Normal)
                        },
                        move |_bounds, hitbox, window, _| {
                            if !smooth_enabled {
                                return;
                            }
                            let wb = wb_scroll.clone();
                            window.on_mouse_event(move |ev: &ScrollEvent, phase, window, cx| {
                                if phase != DispatchPhase::Capture
                                    || !hitbox.should_handle_scroll(window)
                                {
                                    return;
                                }
                                if let ScrollDelta::Lines(delta) = ev.delta
                                    && delta.y.abs() > 0.001
                                {
                                    let dy = delta.y;
                                    let _ = wb.update(cx, |this, cx| {
                                        this.handle_editor_smooth_wheel(dy, cx);
                                    });
                                    cx.stop_propagation();
                                }
                            });
                        },
                    )
                    .absolute()
                    .inset_0();

                    let wb_mm = cx.weak_entity();
                    div()
                        .size_full()
                        .flex()
                        .flex_row()
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.0))
                                .h_full()
                                .relative()
                                .font_family(self.settings.editor_font_family.clone())
                                .text_size(px(self.settings.editor_font_size))
                                .child(
                                    Editor::new(&editor)
                                        .h(gpui::relative(1.0))
                                        .appearance(false)
                                        .bordered(false),
                                )
                                .child(wheel_capture),
                        )
                        .when_some(minimap_snapshot, |d, (mm_ed, mm_cache, mm_git)| {
                            d.child(
                                div()
                                    .h_full()
                                    .flex_shrink_0()
                                    .on_prepaint(move |bounds, _, cx| {
                                        let _ = wb_mm.update(cx, |wb, _| {
                                            wb.minimap_bounds = Some(bounds);
                                        });
                                    })
                                    .child(render_minimap(
                                        mm_ed,
                                        mm_cache,
                                        mm_git,
                                        search_rows,
                                        &p,
                                        cx,
                                        |this, y, _w, cx| {
                                            this.minimap_dragging = true;
                                            this.apply_minimap_scroll_y(y, cx);
                                        },
                                        |this, y, _w, cx| {
                                            if this.minimap_dragging {
                                                this.apply_minimap_scroll_y(y, cx);
                                            }
                                        },
                                        |this, _w, cx| {
                                            this.minimap_dragging = false;
                                            cx.notify();
                                        },
                                    )),
                            )
                        })
                        .into_any_element()
                }
                OpenTabKind::Diff { diff, .. } | OpenTabKind::CommitDiff { diff, .. } => {
                    render_diff_view(
                        diff,
                        self.settings.diff_side_by_side,
                        &self.palette,
                        &self.settings.editor_font_family,
                        self.settings.editor_font_size,
                        match self.tabs[active_idx].kind {
                            OpenTabKind::Diff { staged, .. } => Some(staged),
                            _ => None,
                        },
                        cx,
                    )
                }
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
        let actions: [(GlesIcon, &'static str, &'static str, CommandId); 4] = if is_no_folder {
            [
                (GlesIcon::FolderOpen, "打开文件夹", "Ctrl+K Ctrl+O", CommandId::OpenFolder),
                (GlesIcon::FilePlus, "新建文件", "Ctrl+N", CommandId::NewUntitledFile),
                (GlesIcon::File, "打开文件", "Ctrl+O", CommandId::OpenFile),
                (GlesIcon::Terminal, "切换终端", "Ctrl+`", CommandId::ToggleTerminal),
            ]
        } else {
            [
                (GlesIcon::File, "转到文件", "Ctrl+P", CommandId::QuickOpen),
                (GlesIcon::Search, "全局搜索", "Ctrl+Shift+F", CommandId::FindInFiles),
                (GlesIcon::GitBranch, "查看更改", "Ctrl+Shift+G", CommandId::ShowScm),
                (GlesIcon::Terminal, "切换终端", "Ctrl+`", CommandId::ToggleTerminal),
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
                    .w(px(if is_no_folder { 330. } else { 440. }))
                    .max_w_full()
                    .px_3()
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
                            .when(is_no_folder, |d| d.child(gles_brand_badge(44.0, p)))
                            .when(!is_no_folder, |d| {
                                d.child(
                                    div()
                                        .text_color(accent)
                                        .child(gles_icon(GlesIcon::FolderOpen, 30.)),
                                )
                            })
                            .child(
                                div()
                                    .text_size(px(34.0))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(text)
                                    .truncate()
                                    .child(
                                        self.workspace_root
                                            .as_deref()
                                            .and_then(Path::file_name)
                                            .map(|n| n.to_string_lossy().into_owned())
                                            .unwrap_or_else(|| "GlesCode".into()),
                                    ),
                            ),
                    )
                    .when_some(self.workspace_root.as_ref(), |d, root| {
                        let status = &self.git_status;
                        d.child(
                            div()
                                .text_center()
                                .truncate()
                                .text_color(muted)
                                .text_sm()
                                .child(gles_core::normalize_display_path(root)),
                        )
                        .when(status.repo_root.is_some(), |d| {
                            d.child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .gap_2()
                                    .text_xs()
                                    .text_color(accent)
                                    .child(gles_icon(GlesIcon::GitBranch, 14.))
                                    .child(status.branch.clone())
                                    .child(format!(
                                        "{} 个更改 · {} 个已暂存 · {} 个冲突",
                                        status.unstaged.len(),
                                        status.staged.len(),
                                        status.conflicted.len()
                                    )),
                            )
                        })
                        .child(div().mt_3().text_color(muted).text_xs().child("项目操作"))
                    })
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
                    .children(
                        actions
                            .into_iter()
                            .enumerate()
                            .map(|(i, (ico, label, kbd, cmd))| {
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
                                            .child(
                                                div()
                                                    .text_color(accent)
                                                    .child(gles_icon(ico, 17.0)),
                                            )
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
                            }),
                    )
                    .when_some(self.workspace_root.as_ref(), |d, root| {
                        let files = self
                            .closed_tabs
                            .iter()
                            .rev()
                            .filter(|record| record.path.starts_with(root) && record.path.is_file())
                            .take(4);
                        d.when(files.clone().next().is_some(), |d| {
                            d.child(div().mt_2().text_xs().text_color(muted).child("最近关闭"))
                                .children(files.enumerate().map(|(i, record)| {
                                    let path = record.path.clone();
                                    div()
                                        .id(("project-file", i))
                                        .px_3()
                                        .py_1()
                                        .rounded_sm()
                                        .truncate()
                                        .text_sm()
                                        .text_color(accent)
                                        .cursor_pointer()
                                        .hover(|s| s.bg(tint))
                                        .child(
                                            path.strip_prefix(root)
                                                .unwrap_or(&path)
                                                .display()
                                                .to_string(),
                                        )
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.open_file_path(&path, window, cx)
                                        }))
                                }))
                        })
                    })
                    .when(
                        is_no_folder && !self.settings.recent_folders.is_empty(),
                        |d| d.child(self.recent_projects(true, cx)),
                    ),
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

        let motion_btn = |id: &'static str, label: &'static str, pref: MotionPreference, cx: &mut Context<Self>| {
            let active = self.settings.motion_preference == pref;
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
                .on_click(cx.listener(move |this, _, _w, cx| this.set_motion_preference(pref, cx)))
                .child(label)
        };

        let check_row = |id: &'static str, checked: bool, label: &'static str| {
            div()
                .id(id)
                .cursor_pointer()
                .text_xs()
                .flex()
                .items_center()
                .gap_2()
                .child(div().text_color(accent).child(gles_icon(
                    if checked {
                        GlesIcon::CheckSquare
                    } else {
                        GlesIcon::SquareUnchecked
                    },
                    14.0,
                )))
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
                    .child(div().text_sm().font_weight(gpui::FontWeight::SEMIBOLD).child("外观主题与动效"))
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .child(mode_btn("set-theme-sys", "跟随系统", ThemeMode::System, cx))
                            .child(mode_btn("set-theme-light", "现代浅色", ThemeMode::Light, cx))
                            .child(mode_btn("set-theme-dark", "墨灰雾蓝", ThemeMode::Dark, cx)),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(div().text_xs().text_color(muted).child("动态效果："))
                            .child(motion_btn("set-motion-sys", "跟随系统", MotionPreference::System, cx))
                            .child(motion_btn("set-motion-full", "舒缓细腻", MotionPreference::Full, cx))
                            .child(motion_btn("set-motion-reduced", "减少动态效果", MotionPreference::Reduced, cx)),
                    )
                    .child(
                        check_row("set-smooth-scroll", self.settings.smooth_scrolling, "启用鼠标滚轮平滑滚动（减少动态效果开启时自动关闭惯性）")
                            .on_click(cx.listener(|this, _, _w, cx| {
                                this.settings.smooth_scrolling = !this.settings.smooth_scrolling;
                                if !this.settings.smooth_scrolling {
                                    this.smooth_scroll.cancel();
                                }
                                this.save_settings();
                                cx.notify();
                            })),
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
                                                this.lsp.shutdown_all(&this.tabs, cx);
                                                this.set_toast("已撤销工作区信任并停止语言服务器", cx);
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
                    .gap_2p5()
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
                            .flex()
                            .items_center()
                            .gap_2()
                            .text_xs()
                            .child(div().text_color(muted).child("缩进宽度："))
                            .children([2usize, 4, 8].into_iter().map(|sz| {
                                let active = self.settings.tab_size == sz;
                                div()
                                    .id(("set-tab-sz", sz))
                                    .px_2p5()
                                    .py_0p5()
                                    .rounded(px(4.0))
                                    .border_1()
                                    .border_color(if active { accent } else { border })
                                    .bg(if active { accent } else { bg })
                                    .text_color(if active { accent_text } else { text })
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.settings.tab_size = sz;
                                        this.sync_all_editors_settings(window, cx);
                                    }))
                                    .child(format!("{sz} 格"))
                            })),
                    )
                    .child(
                        check_row("set-spaces", self.settings.insert_spaces, "使用空格代替 Tab 缩进")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.settings.insert_spaces = !this.settings.insert_spaces;
                                this.sync_all_editors_settings(window, cx);
                            })),
                    )
                    .child(
                        check_row("set-wrap", self.settings.word_wrap, "启用自动换行 (Alt+Z)")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.settings.word_wrap = !this.settings.word_wrap;
                                this.sync_all_editors_settings(window, cx);
                            })),
                    )
                    .child(
                        check_row("set-auto-indent", self.settings.auto_indent, "启用智能自动缩进")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.settings.auto_indent = !this.settings.auto_indent;
                                this.sync_all_editors_settings(window, cx);
                            })),
                    )
                    .child(
                        check_row("set-brackets", self.settings.auto_close_brackets && self.settings.match_brackets, "启用自动括号配对与匹配高亮")
                            .on_click(cx.listener(|this, _, window, cx| {
                                let next = !(this.settings.auto_close_brackets && this.settings.match_brackets);
                                this.settings.auto_close_brackets = next;
                                this.settings.match_brackets = next;
                                this.sync_all_editors_settings(window, cx);
                            })),
                    )
                    .child(
                        check_row("set-guides", self.settings.indent_guides, "显示缩进参考线")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.settings.indent_guides = !this.settings.indent_guides;
                                this.sync_all_editors_settings(window, cx);
                            })),
                    )
                    .child(
                        check_row("set-folding", self.settings.code_folding, "启用语法树代码折叠")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.settings.code_folding = !this.settings.code_folding;
                                this.sync_all_editors_settings(window, cx);
                            })),
                    )
                    .child(
                        check_row("set-minimap", self.settings.minimap_enabled, "显示右侧代码小地图")
                            .on_click(cx.listener(|this, _, _w, cx| {
                                this.settings.minimap_enabled = !this.settings.minimap_enabled;
                                this.save_settings();
                                cx.notify();
                            })),
                    )
                    .child(
                        check_row("set-diff-toggle", self.settings.diff_side_by_side, "默认使用并排 Diff 视图")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.execute_command(CommandId::ToggleDiffMode, window, cx);
                            })),
                    )
                    .child(
                        div()
                            .pt_1()
                            .flex()
                            .items_center()
                            .gap_2()
                            .text_xs()
                            .child(div().text_color(muted).child(".h 头文件默认归属："))
                            .children([(HeaderLanguage::C, "C", "set-hdr-c"), (HeaderLanguage::Cpp, "C++", "set-hdr-cpp")].into_iter().map(|(hl, lbl, btn_id)| {
                                let active = self.settings.header_language == hl;
                                div()
                                    .id(btn_id)
                                    .px_2p5()
                                    .py_0p5()
                                    .rounded(px(4.0))
                                    .border_1()
                                    .border_color(if active { accent } else { border })
                                    .bg(if active { accent } else { bg })
                                    .text_color(if active { accent_text } else { text })
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, _w, cx| {
                                        this.settings.header_language = hl;
                                        this.save_settings();
                                        cx.notify();
                                    }))
                                    .child(lbl)
                            })),
                    ),
            )
            .child(self.render_lsp_settings_card(cx))
    }

    fn render_bottom_panel(
        &self,
        open_fraction: f32,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let p = &self.palette;
        let bg = to_hsla(p.paper);
        let rail = to_hsla(p.rail);
        let border = to_hsla(p.line);
        let text = to_hsla(p.text);
        let muted = to_hsla(p.text_muted);
        let accent = to_hsla(p.accent);
        let hover_bg = to_hsla(p.surface_hover);
        let sel_bg = to_hsla(p.selected);
        let danger = to_hsla(p.danger);

        let target_h = if self.panel_maximized {
            (f32::from(window.viewport_size().height) - 130.0).max(260.0)
        } else {
            self.settings.panel_height.clamp(120.0, 620.0)
        };
        let panel_h = (target_h * open_fraction.clamp(0.0, 1.0)).max(0.0);
        let list_w = self.settings.terminal_list_width.clamp(120.0, 320.0);
        let active_g = self
            .active_terminal_group
            .min(self.terminal_groups.len().saturating_sub(1));
        let term_count = self.terminal_groups.len();
        let is_list_dragging = matches!(
            self.drag_state,
            Some(ActiveDrag {
                kind: DragKind::TerminalListWidth,
                ..
            })
        );

        let icon_btn = |id: &'static str, icon: GlesIcon| {
            div()
                .id(id)
                .w(px(24.0))
                .h(px(22.0))
                .rounded(px(4.0))
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .text_color(muted)
                .hover(|s| s.bg(hover_bg).text_color(text))
                .child(gles_icon(icon, 13.0))
        };

        div()
            .w_full()
            .h(px(panel_h))
            .flex_shrink_0()
            .overflow_hidden()
            .opacity(open_fraction.clamp(0.0, 1.0))
            .bg(bg)
            .flex()
            .flex_col()
            .relative()
            // 面板标题栏（对齐 VS Code）
            .child(
                div()
                    .h(px(32.0))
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
                            .gap_2()
                            .child(
                                div()
                                    .pb_0p5()
                                    .border_b_2()
                                    .border_color(accent)
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(text)
                                    .flex()
                                    .items_center()
                                    .gap_1p5()
                                    .child(gles_icon(GlesIcon::Terminal, 13.0))
                                    .child(format!("终端 ({term_count})")),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_0p5()
                            .child(
                                icon_btn("term-new-btn", GlesIcon::Plus).on_click(cx.listener(
                                    |this, _, window, cx| {
                                        this.create_terminal_group(None, window, cx);
                                    },
                                )),
                            )
                            .child(
                                icon_btn("term-shell-menu-btn", GlesIcon::ChevronDown).on_click(
                                    cx.listener(|this, _, _w, cx| {
                                        this.shell_menu_open = !this.shell_menu_open;
                                        cx.notify();
                                    }),
                                ),
                            )
                            .child(
                                icon_btn("term-split-btn", GlesIcon::SplitHorizontal).on_click(
                                    cx.listener(|this, _, window, cx| {
                                        this.split_active_terminal(window, cx);
                                    }),
                                ),
                            )
                            .child(
                                icon_btn("term-clear-btn", GlesIcon::Eraser).on_click(cx.listener(
                                    |this, _, _w, cx| {
                                        if let Some(term) = this.active_terminal_entity() {
                                            term.read(cx).clear();
                                        }
                                        cx.notify();
                                    },
                                )),
                            )
                            .child(
                                icon_btn("term-restart-btn", GlesIcon::Refresh).on_click(
                                    cx.listener(|this, _, _w, cx| {
                                        let cwd = this.current_terminal_cwd();
                                        if let Some(term) = this.active_terminal_entity() {
                                            term.update(cx, |t, _| t.restart(&cwd));
                                        }
                                        cx.notify();
                                    }),
                                ),
                            )
                            .child(
                                div()
                                    .id("term-kill-active-btn")
                                    .w(px(24.0))
                                    .h(px(22.0))
                                    .rounded(px(4.0))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .text_color(muted)
                                    .hover(|s| s.bg(hover_bg).text_color(danger))
                                    .on_click(cx.listener(|this, _, _w, cx| {
                                        let g = this.active_terminal_group;
                                        let p = this.active_terminal_pane;
                                        this.close_terminal_pane(g, p, cx);
                                    }))
                                    .child(gles_icon(GlesIcon::Trash, 13.0)),
                            )
                            .child(div().w(px(1.0)).h(px(14.0)).mx_1().bg(border))
                            .child(
                                icon_btn(
                                    "term-max-btn",
                                    if self.panel_maximized {
                                        GlesIcon::MinimizePanel
                                    } else {
                                        GlesIcon::MaximizePanel
                                    },
                                )
                                .on_click(cx.listener(|this, _, _w, cx| {
                                    this.panel_maximized = !this.panel_maximized;
                                    cx.notify();
                                })),
                            )
                            .child(
                                icon_btn("term-close-btn", GlesIcon::Close).on_click(cx.listener(
                                    |this, _, _w, cx| {
                                        this.set_panel_visible(false, cx);
                                        this.shell_menu_open = false;
                                        cx.notify();
                                    },
                                )),
                            ),
                    ),
            )
            // Shell 选择下拉菜单
            .when(self.shell_menu_open, |d| {
                d.child(
                    div()
                        .absolute()
                        .top(px(34.0))
                        .right(px(140.0))
                        .w(px(190.0))
                        .p_1()
                        .rounded(px(6.0))
                        .bg(rail)
                        .border_1()
                        .border_color(accent)
                        .flex()
                        .flex_col()
                        .gap_0p5()
                        .text_xs()
                        .children(self.shell_profiles.iter().enumerate().map(|(i, prof)| {
                            let prof_clone = prof.clone();
                            div()
                                .id(("shell-opt", i))
                                .px_2()
                                .py_1p5()
                                .rounded(px(4.0))
                                .flex()
                                .items_center()
                                .gap_2()
                                .cursor_pointer()
                                .text_color(text)
                                .hover(|s| s.bg(hover_bg))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.create_terminal_group(
                                        Some(prof_clone.clone()),
                                        window,
                                        cx,
                                    );
                                }))
                                .child(div().text_color(accent).child(gles_icon(GlesIcon::Terminal, 12.5)))
                                .child(prof.label.clone())
                        })),
                )
            })
            // 终端内容区 + 右侧可拖动改宽的实例列表
            .child(
                div()
                    .flex_1()
                    .min_h(px(0.0))
                    .flex()
                    .flex_row()
                    // 左侧主终端拆分窗格组
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .h_full()
                            .flex()
                            .flex_row()
                            .when_some(self.terminal_groups.get(active_g), |container, grp| {
                                let pane_count = grp.panes.len();
                                let mut els: Vec<gpui::AnyElement> = Vec::new();
                                for (pi, pane) in grp.panes.iter().enumerate() {
                                    let ratio = grp.ratios.get(pi).copied().unwrap_or(1.0);
                                    let is_active_pane = pi == self.active_terminal_pane;
                                    els.push(
                                        div()
                                            .id(("term-pane-wrap", grp.id * 100 + pi))
                                            .h_full()
                                            .flex_grow(ratio)
                                            .flex_shrink(1.0)
                                            .flex_basis(px(0.0))
                                            .min_w(px(80.0))
                                            .border_t_1()
                                            .border_color(if pane_count > 1 && is_active_pane {
                                                accent
                                            } else {
                                                gpui::transparent_black()
                                            })
                                            .on_click(cx.listener(move |this, _, _w, cx| {
                                                this.active_terminal_pane = pi;
                                                cx.notify();
                                            }))
                                            .child(pane.clone())
                                            .into_any_element(),
                                    );
                                    if pi + 1 < pane_count {
                                        let init_ratio = grp.ratios.get(pi).copied().unwrap_or(0.5);
                                        let is_split_drag = matches!(
                                            self.drag_state,
                                            Some(ActiveDrag {
                                                kind: DragKind::TerminalSplit { group_idx, left_idx },
                                                ..
                                            }) if group_idx == active_g && left_idx == pi
                                        );
                                        els.push(
                                            div()
                                                .id(("term-split-handle", grp.id * 100 + pi))
                                                .w(px(5.0))
                                                .h_full()
                                                .flex_shrink_0()
                                                .cursor(CursorStyle::ResizeLeftRight)
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .on_mouse_down(
                                                    MouseButton::Left,
                                                    cx.listener(move |this, ev: &MouseDownEvent, _w, cx| {
                                                        this.drag_state = Some(ActiveDrag {
                                                            kind: DragKind::TerminalSplit {
                                                                group_idx: active_g,
                                                                left_idx: pi,
                                                            },
                                                            start_x: f32::from(ev.position.x),
                                                            start_y: f32::from(ev.position.y),
                                                            initial_value: init_ratio,
                                                        });
                                                        cx.stop_propagation();
                                                        cx.notify();
                                                    }),
                                                )
                                                .hover(|s| s.bg(to_hsla_alpha(p.accent, 0.35)))
                                                .child(
                                                    div()
                                                        .w(px(if is_split_drag { 2.0 } else { 1.0 }))
                                                        .h_full()
                                                        .bg(if is_split_drag { accent } else { border }),
                                                )
                                                .into_any_element(),
                                        );
                                    }
                                }
                                container.children(els)
                            }),
                    )
                    // 终端列表拖拽分隔条
                    .child(
                        div()
                            .id("resize-term-list-handle")
                            .w(px(5.0))
                            .h_full()
                            .flex_shrink_0()
                            .cursor(CursorStyle::ResizeLeftRight)
                            .flex()
                            .items_center()
                            .justify_center()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, ev: &MouseDownEvent, _w, cx| {
                                    this.drag_state = Some(ActiveDrag {
                                        kind: DragKind::TerminalListWidth,
                                        start_x: f32::from(ev.position.x),
                                        start_y: f32::from(ev.position.y),
                                        initial_value: list_w,
                                    });
                                    cx.stop_propagation();
                                    cx.notify();
                                }),
                            )
                            .hover(|s| s.bg(to_hsla_alpha(p.accent, 0.35)))
                            .child(
                                div()
                                    .w(px(if is_list_dragging { 2.0 } else { 1.0 }))
                                    .h_full()
                                    .bg(if is_list_dragging { accent } else { border }),
                            ),
                    )
                    // 右侧 VS Code 风格终端实例列表
                    .child(
                        div()
                            .id("term-list-scroll")
                            .w(px(list_w))
                            .h_full()
                            .flex_shrink_0()
                            .bg(rail)
                            .p_1()
                            .overflow_y_scroll()
                            .flex()
                            .flex_col()
                            .gap_0p5()
                            .children(self.terminal_groups.iter().enumerate().map(|(gi, grp)| {
                                let is_active = gi == active_g;
                                let first_title = grp
                                    .panes
                                    .first()
                                    .map(|e| e.read(cx).title.clone())
                                    .unwrap_or_else(|| "Terminal".to_string());
                                let exited = grp.panes.iter().all(|e| e.read(cx).is_exited());
                                let label = if grp.panes.len() > 1 {
                                    format!("{first_title} ({})", grp.panes.len())
                                } else {
                                    format!("{}. {first_title}", gi + 1)
                                };
                                div()
                                    .id(("term-list-item", grp.id))
                                    .px_2()
                                    .py_1()
                                    .rounded(px(4.0))
                                    .cursor_pointer()
                                    .bg(if is_active { sel_bg } else { gpui::transparent_black() })
                                    .hover(|s| s.bg(if is_active { sel_bg } else { hover_bg }))
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap_1()
                                    .text_xs()
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.active_terminal_group = gi;
                                        this.active_terminal_pane = 0;
                                        if let Some(term) = this.active_terminal_entity() {
                                            let fh = term.read(cx).focus_handle(cx);
                                            fh.focus(window, cx);
                                        }
                                        cx.notify();
                                    }))
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_1p5()
                                            .min_w(px(0.0))
                                            .child(div().text_color(if exited {
                                                muted
                                            } else if is_active {
                                                accent
                                            } else {
                                                text
                                            }).child(gles_icon(GlesIcon::Terminal, 12.0)))
                                            .child(
                                                div()
                                                    .overflow_hidden()
                                                    .text_color(if is_active { text } else { muted })
                                                    .child(label),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .id(("term-list-close", grp.id))
                                            .w(px(18.0))
                                            .h(px(18.0))
                                            .rounded(px(3.0))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .text_color(muted)
                                            .hover(|s| s.bg(bg).text_color(danger))
                                            .on_click(cx.listener(move |this, _, _w, cx| {
                                                this.close_terminal_group(gi, cx);
                                                cx.stop_propagation();
                                            }))
                                            .child(gles_icon(GlesIcon::Trash, 11.0)),
                                    )
                            })),
                    ),
            )
    }

    fn render_status_bar(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = &self.palette;
        let rail = to_hsla(p.rail);
        let border = to_hsla(p.line);
        let text = to_hsla(p.text);
        let muted = to_hsla(p.text_muted);
        let accent = to_hsla(p.accent);
        let accent_text = to_hsla(p.accent_text);
        let narrow = f32::from(window.viewport_size().width) < 1040.0;

        let (lang_label, eol_label, cursor_label, diag_counts, lsp_badge, is_active_header) = self
            .active_tab
            .and_then(|i| self.tabs.get(i))
            .map(|t| match &t.kind {
                OpenTabKind::Code { doc, editor, .. } => {
                    let st = editor.read(cx);
                    let pos = st.cursor_position();
                    let sel_count = st.selections().len();
                    let cur = if sel_count > 1 {
                        format!("{} 个光标 (行 {}, 列 {})", sel_count, pos.line + 1, pos.character + 1)
                    } else {
                        let sel = st.selected_range();
                        if sel.start != sel.end {
                            let chars = st.selected_text().chars().count();
                            format!("行 {}, 列 {} (已选 {})", pos.line + 1, pos.character + 1, chars)
                        } else {
                            format!("行 {}, 列 {}", pos.line + 1, pos.character + 1)
                        }
                    };
                    let diags = lsp_bridge::count_editor_diagnostics(editor, cx);
                    let lsp_status = doc.language.lsp_server_group.map(|g| {
                        self.lsp
                            .status_for_group(g, &self.settings, self.workspace_trusted)
                    });
                    let is_hdr = doc
                        .path
                        .as_deref()
                        .is_some_and(gles_editor::is_header_file);
                    (
                        doc.language.display_name,
                        doc.line_ending.label(),
                        cur,
                        diags,
                        lsp_status,
                        is_hdr,
                    )
                }
                OpenTabKind::Diff { .. } | OpenTabKind::CommitDiff { .. } => {
                    ("Diff 对比", "UTF-8", String::new(), (0, 0), None, false)
                }
                OpenTabKind::Settings => ("设置", "", String::new(), (0, 0), None, false),
            })
            .unwrap_or(("就绪", "", String::new(), (0, 0), None, false));

        let has_cursor = !cursor_label.is_empty();
        let (diag_err, diag_warn) = diag_counts;
        let err_col = to_hsla(p.deleted);
        let warn_col = to_hsla(p.warning);
        let ok_col = to_hsla(p.added);
        let indent_label = if self.settings.insert_spaces {
            format!("空格: {}", self.settings.tab_size)
        } else {
            format!("Tab: {}", self.settings.tab_size)
        };

        let ahead = self.git_status.ahead;
        let behind = self.git_status.behind;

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
                                .flex()
                                .items_center()
                                .gap_1()
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.refresh_git_status();
                                    this.show_branches(window, cx);
                                }))
                                .child(gles_icon(GlesIcon::GitBranch, 14.0))
                                .child(format!(
                                    "{}{}{}{}",
                                    self.git_status.branch,
                                    if self.git_status.unstaged.is_empty() {
                                        ""
                                    } else {
                                        "*"
                                    },
                                    if self.git_status.staged.is_empty() {
                                        ""
                                    } else {
                                        "+"
                                    },
                                    if self.git_status.conflicted.is_empty() {
                                        ""
                                    } else {
                                        "!"
                                    }
                                )),
                        )
                        .when(self.git_status.has_remote, |d| {
                            d.child(
                                div()
                                    .id("sb-sync")
                                    .cursor_pointer()
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .px_1()
                                    .hover(|s| s.bg(to_hsla(p.surface_hover)))
                                    .child(gles_icon(
                                        if self.git_status.upstream.is_some() {
                                            GlesIcon::Sync
                                        } else {
                                            GlesIcon::CloudUpload
                                        },
                                        14.,
                                    ))
                                    .when(ahead + behind > 0, |d| {
                                        d.child(format!("{behind}↓ {ahead}↑"))
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if this.workspace_trusted {
                                            if this.git_status.upstream.is_some() {
                                                this.run_git_sync(cx);
                                            } else {
                                                this.run_git_push(cx);
                                            }
                                        } else {
                                            this.set_error_toast("受限模式下无法同步", cx);
                                        }
                                    })),
                            )
                        })
                    })
                    .when(self.workspace_root.is_some(), |d| {
                        d.child(
                            div()
                                .id("sb-trust")
                                .px_1p5()
                                .rounded(px(3.0))
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .gap_1()
                                .bg(if self.workspace_trusted {
                                    gpui::transparent_black()
                                } else {
                                    accent
                                })
                                .text_color(if self.workspace_trusted { muted } else { accent_text })
                                .on_click(cx.listener(|this, _, _w, cx| {
                                    this.open_settings_tab(cx);
                                }))
                                .child(gles_icon(
                                    if self.workspace_trusted {
                                        GlesIcon::ShieldCheck
                                    } else {
                                        GlesIcon::ShieldAlert
                                    },
                                    12.0,
                                ))
                                .child(if self.workspace_trusted {
                                    "受信任"
                                } else {
                                    "受限模式"
                                }),
                        )
                    })
                    .when(diag_err > 0 || diag_warn > 0, |d| {
                        d.child(
                            div()
                                .flex()
                                .items_center()
                                .gap_1p5()
                                .when(diag_err > 0, |el| {
                                    el.child(div().text_color(err_col).child(format!("✗ {diag_err}")))
                                })
                                .when(diag_warn > 0, |el| {
                                    el.child(div().text_color(warn_col).child(format!("⚠ {diag_warn}")))
                                }),
                        )
                    })
                    .when_some(lsp_badge, |d, status| {
                        let col = match &status {
                            lsp_bridge::LspServerStatus::Ready => ok_col,
                            lsp_bridge::LspServerStatus::Failed(_) => err_col,
                            lsp_bridge::LspServerStatus::Starting
                            | lsp_bridge::LspServerStatus::Indexing(_) => accent,
                            _ => muted,
                        };
                        d.child(
                            div()
                                .id("sb-lsp")
                                .cursor_pointer()
                                .text_color(col)
                                .hover(move |s| s.text_color(text))
                                .on_click(cx.listener(|this, _, _w, cx| {
                                    this.open_settings_tab(cx);
                                }))
                                .child(status.short_label()),
                        )
                    }),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .text_color(muted)
                    .when(has_cursor, |d| {
                        d.child(div().text_color(text).child(cursor_label))
                    })
                    .when(has_cursor, |d| {
                        d.child(
                            div()
                                .id("sb-indent")
                                .cursor_pointer()
                                .hover(move |s| s.text_color(text))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.settings.insert_spaces = !this.settings.insert_spaces;
                                    this.sync_all_editors_settings(window, cx);
                                }))
                                .child(indent_label),
                        )
                    })
                    .when(has_cursor && !narrow, |d| {
                        d.child(
                            div()
                                .id("sb-wrap")
                                .cursor_pointer()
                                .hover(move |s| s.text_color(text))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.execute_command(CommandId::ToggleWordWrap, window, cx);
                                }))
                                .child(if self.settings.word_wrap { "换行: 开" } else { "换行: 关" }),
                        )
                    })
                    .when(!narrow, |d| d.child("UTF-8"))
                    .when(!eol_label.is_empty(), |d| d.child(eol_label))
                    .child(if is_active_header {
                        div()
                            .id("sb-lang-hdr")
                            .cursor_pointer()
                            .text_color(accent)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.toggle_active_header_language(window, cx);
                            }))
                            .child(format!("{lang_label} (切换 C/C++)"))
                            .into_any_element()
                    } else {
                        div().child(lang_label).into_any_element()
                    })
                    .when(!narrow, |d| d.child(p.name.clone())),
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
        let sel_bg = to_hsla(p.selected);
        let hover_bg = to_hsla(p.surface_hover);

        let (opacity, offset_y) = self.overlay_motion.sample(self.is_reduced_motion());
        let interactive = self.overlay_motion.is_interactive();
        let filtered_cmds = if mode == PaletteOverlayMode::Commands {
            self.filtered_commands(cx)
        } else {
            Vec::new()
        };
        let sel_idx = self.overlay_selected_idx;

        div()
            .id("overlay-backdrop")
            .absolute()
            .inset_0()
            .bg(to_hsla_alpha(p.paper, 0.45 * opacity))
            .flex()
            .justify_center()
            .pt(px(52.0 + offset_y))
            .when(interactive, |d| {
                d.occlude().on_click(cx.listener(|this, _, window, cx| {
                    this.close_overlay(true, window, cx);
                }))
            })
            .child(
                div()
                    .id("overlay-card")
                    .w(px(560.0))
                    .max_h(px(420.0))
                    .opacity(opacity)
                    .rounded(px(9.0))
                    .bg(rail)
                    .border_1()
                    .border_color(accent)
                    .shadow_lg()
                    .p_2p5()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .when(interactive, |d| {
                        d.on_click(|_, _, cx| cx.stop_propagation())
                    })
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
                                let clamped = sel_idx.min(filtered_cmds.len().saturating_sub(1));
                                d.children(filtered_cmds.into_iter().enumerate().map(|(i, c)| {
                                    let cmd_id = c.id;
                                    let is_sel = i == clamped;
                                    div()
                                        .id(("cmd-row", i))
                                        .px_3()
                                        .py_1p5()
                                        .rounded(px(5.0))
                                        .border_1()
                                        .border_color(if is_sel { accent } else { gpui::transparent_black() })
                                        .bg(if is_sel { sel_bg } else { gpui::transparent_black() })
                                        .cursor_pointer()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .text_xs()
                                        .hover(move |s| s.bg(if is_sel { sel_bg } else { hover_bg }))
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.close_overlay(false, window, cx);
                                            this.execute_command(cmd_id, window, cx);
                                        }))
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap_2()
                                                .child(div().text_color(if is_sel { accent } else { muted }).child(c.category))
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
                                }))
                            })
                            .when(mode == PaletteOverlayMode::QuickOpen, |d| {
                                let clamped = sel_idx.min(self.overlay_files.len().saturating_sub(1));
                                d.children(self.overlay_files.iter().enumerate().map(|(i, hit)| {
                                    let path = hit.path.clone();
                                    let is_sel = i == clamped;
                                    div()
                                        .id(("qo-row", i))
                                        .px_3()
                                        .py_1p5()
                                        .rounded(px(5.0))
                                        .border_1()
                                        .border_color(if is_sel { accent } else { gpui::transparent_black() })
                                        .bg(if is_sel { sel_bg } else { gpui::transparent_black() })
                                        .cursor_pointer()
                                        .text_xs()
                                        .text_color(text)
                                        .hover(move |s| s.bg(if is_sel { sel_bg } else { hover_bg }))
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.close_overlay(false, window, cx);
                                            this.open_file_path(&path, window, cx);
                                            this.focus_active_editor_or_root(window, cx);
                                        }))
                                        .child(hit.relative_path.clone())
                                }))
                            }),
                    ),
            )
    }
}
