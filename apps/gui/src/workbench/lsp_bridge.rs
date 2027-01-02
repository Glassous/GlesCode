use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::mpsc;
use std::time::Duration;

use anyhow::Result;
use gles_core::settings::{
    AppSettings, HeaderLanguage, LSP_SERVER_GROUPS, LspServerSettings, recommended_lsp_server,
};
use gles_editor::{
    LanguageInfo, LocalItemKind, LspEvent, LspSession, byte_offset_to_utf16_position, c_language,
    collect_local_completions, cpp_language, file_uri_to_path, is_header_file, path_to_file_uri,
    word_prefix_before,
};
use gpui::prelude::*;
use gpui::{App, Context, Entity, Task, WeakEntity, Window, div, px};
use gpui_component::highlighter::DiagnosticSeverity;
use gpui_component::input::{
    CompletionProvider, DefinitionProvider, EditorState, HoverProvider, Input, InputState,
    Position, Rope,
};
use lsp_types::{
    CompletionContext, CompletionItem, CompletionItemKind, CompletionResponse,
    CompletionTriggerKind, Diagnostic, Hover, LocationLink, ShowDocumentParams,
};
use parking_lot::Mutex;

use super::{GlesWorkbench, OpenTab, OpenTabKind};
use crate::theme::to_hsla;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum LspServerStatus {
    Unconfigured,
    Restricted,
    Starting,
    Indexing(String),
    Ready,
    Failed(String),
}

impl LspServerStatus {
    pub(super) fn short_label(&self) -> String {
        match self {
            Self::Unconfigured => "LSP: 未配置".to_string(),
            Self::Restricted => "LSP: 受限".to_string(),
            Self::Starting => "LSP: 启动中…".to_string(),
            Self::Indexing(msg) if !msg.is_empty() => format!("LSP: {msg}"),
            Self::Indexing(_) => "LSP: 索引中…".to_string(),
            Self::Ready => "LSP: 就绪".to_string(),
            Self::Failed(_) => "LSP: 启动失败".to_string(),
        }
    }

    pub(super) fn badge_text(&self) -> String {
        match self {
            Self::Unconfigured => "未配置（使用本地词语补全）".to_string(),
            Self::Restricted => "受限模式（已禁用启动）".to_string(),
            Self::Starting => "正在启动…".to_string(),
            Self::Indexing(m) if !m.is_empty() => format!("索引中：{m}"),
            Self::Indexing(_) => "正在索引…".to_string(),
            Self::Ready => "已就绪".to_string(),
            Self::Failed(err) => format!("启动失败：{err}"),
        }
    }
}

struct OpenDocSync {
    lsp_id: String,
    version: i32,
}

type InFlightSlot = Arc<Mutex<Option<i64>>>;
type ReadyLspSession = (LspSession, InFlightSlot, InFlightSlot);

struct ServerEntry {
    status: LspServerStatus,
    session: Option<LspSession>,
    command_sig: (String, Vec<String>),
    opened_docs: HashMap<String, OpenDocSync>,
    in_flight_completion: InFlightSlot,
    in_flight_definition: InFlightSlot,
    generation: u64,
}

impl ServerEntry {
    fn new(command_sig: (String, Vec<String>), generation: u64) -> Self {
        Self {
            status: LspServerStatus::Starting,
            session: None,
            command_sig,
            opened_docs: HashMap::new(),
            in_flight_completion: Arc::new(Mutex::new(None)),
            in_flight_definition: Arc::new(Mutex::new(None)),
            generation,
        }
    }
}

pub(super) struct LspGroupInputs {
    pub command: Entity<InputState>,
    pub args: Entity<InputState>,
}

pub(super) struct LspManager {
    servers: HashMap<String, ServerEntry>,
    diagnostics_by_uri: HashMap<String, (Option<i32>, Vec<Diagnostic>)>,
    event_tx: mpsc::Sender<(String, LspEvent)>,
    event_rx: mpsc::Receiver<(String, LspEvent)>,
    pump_running: bool,
    next_generation: u64,
}

impl LspManager {
    pub(super) fn new() -> Self {
        let (event_tx, event_rx) = mpsc::channel();
        Self {
            servers: HashMap::new(),
            diagnostics_by_uri: HashMap::new(),
            event_tx,
            event_rx,
            pump_running: false,
            next_generation: 1,
        }
    }

    pub(super) fn has_live_servers(&self) -> bool {
        self.servers.values().any(|s| {
            matches!(
                s.status,
                LspServerStatus::Starting | LspServerStatus::Indexing(_) | LspServerStatus::Ready
            )
        })
    }

    pub(super) fn status_for_group(
        &self,
        group: &str,
        settings: &AppSettings,
        trusted: bool,
    ) -> LspServerStatus {
        let cfg = settings.lsp_servers.get(group);
        let configured = cfg.is_some_and(|c| c.enabled && !c.command.trim().is_empty());
        if !configured {
            return LspServerStatus::Unconfigured;
        }
        if !trusted {
            return LspServerStatus::Restricted;
        }
        self.servers
            .get(group)
            .map(|e| e.status.clone())
            .unwrap_or(LspServerStatus::Unconfigured)
    }

    pub(super) fn ready_session(&self, group: &str) -> Option<ReadyLspSession> {
        let entry = self.servers.get(group)?;
        if !matches!(
            entry.status,
            LspServerStatus::Ready | LspServerStatus::Indexing(_)
        ) {
            return None;
        }
        let session = entry.session.as_ref()?.clone();
        if session.is_exited() {
            return None;
        }
        Some((
            session,
            Arc::clone(&entry.in_flight_completion),
            Arc::clone(&entry.in_flight_definition),
        ))
    }

    pub(super) fn shutdown_all(&mut self, tabs: &[OpenTab], cx: &mut App) {
        for (_, mut entry) in self.servers.drain() {
            if let Some(session) = entry.session.take() {
                session.shutdown();
            }
        }
        self.diagnostics_by_uri.clear();
        for tab in tabs {
            if let OpenTabKind::Code { editor, .. } = &tab.kind {
                editor.update(cx, |ed, cx| {
                    if let Some(diags) = ed.diagnostics_mut() {
                        diags.clear();
                    }
                    cx.notify();
                });
            }
        }
    }

    pub(super) fn shutdown_group(&mut self, group: &str, tabs: &[OpenTab], cx: &mut App) {
        if let Some(mut entry) = self.servers.remove(group)
            && let Some(session) = entry.session.take()
        {
            session.shutdown();
        }
        for tab in tabs {
            if let OpenTabKind::Code { doc, editor, .. } = &tab.kind
                && doc.language.lsp_server_group == Some(group)
            {
                if let Some(path) = &doc.path
                    && let Ok(uri) = path_to_file_uri(path)
                {
                    self.diagnostics_by_uri.remove(uri.as_str());
                }
                editor.update(cx, |ed, cx| {
                    if let Some(diags) = ed.diagnostics_mut() {
                        diags.clear();
                    }
                    cx.notify();
                });
            }
        }
    }
}

pub(super) fn count_editor_diagnostics(editor: &Entity<EditorState>, cx: &App) -> (usize, usize) {
    let st = editor.read(cx);
    let Some(diags) = st.diagnostics() else {
        return (0, 0);
    };
    let mut errors = 0usize;
    let mut warnings = 0usize;
    for entry in diags.iter() {
        match entry.diagnostic.severity {
            DiagnosticSeverity::Error => errors += 1,
            DiagnosticSeverity::Warning => warnings += 1,
            _ => {}
        }
    }
    (errors, warnings)
}

fn local_completions_to_response(
    text: &str,
    cursor_byte: usize,
    lsp_id: &str,
    extra_texts: &[String],
) -> CompletionResponse {
    let refs: Vec<&str> = extra_texts.iter().map(String::as_str).collect();
    let items = collect_local_completions(text, cursor_byte, lsp_id, &refs, 40)
        .into_iter()
        .map(|item| CompletionItem {
            label: item.label,
            kind: Some(match item.kind {
                LocalItemKind::Keyword => CompletionItemKind::KEYWORD,
                LocalItemKind::Word => CompletionItemKind::TEXT,
            }),
            detail: Some(item.detail.to_string()),
            ..Default::default()
        })
        .collect();
    CompletionResponse::Array(items)
}

fn paths_equal_normalized(a: &Path, b: &Path) -> bool {
    let na = a.to_string_lossy().replace('/', "\\");
    let nb = b.to_string_lossy().replace('/', "\\");
    na.eq_ignore_ascii_case(&nb)
}

fn parse_args_string(raw: &str) -> Vec<String> {
    raw.split_whitespace().map(|s| s.to_string()).collect()
}

struct GlesCompletionProvider {
    workbench: WeakEntity<GlesWorkbench>,
    tab_id: usize,
}

impl CompletionProvider for GlesCompletionProvider {
    fn is_completion_trigger(&self, _offset: usize, new_text: &str, _cx: &mut App) -> bool {
        let mut chars = new_text.chars();
        let Some(ch) = chars.next() else {
            return false;
        };
        if chars.next().is_some() {
            return false;
        }
        ch.is_alphanumeric() || matches!(ch, '_' | '$' | '.' | ':' | '>')
    }

    fn completions(
        &self,
        text: &Rope,
        offset: usize,
        trigger: CompletionContext,
        _window: &mut Window,
        cx: &mut App,
    ) -> Task<Result<CompletionResponse>> {
        let full_text = text.to_string();
        let is_explicit = trigger.trigger_kind == CompletionTriggerKind::INVOKED;
        let is_member_trigger = trigger
            .trigger_character
            .as_deref()
            .is_some_and(|c| matches!(c, "." | ":" | ">"));
        let (prefix, _) = word_prefix_before(&full_text, offset);

        // 自动输入模式下，仅在 2 个字符以上或成员触发符（. : >）时弹出，避免单字符闪烁
        if !is_explicit && !is_member_trigger && prefix.chars().count() < 2 {
            return Task::ready(Ok(CompletionResponse::Array(Vec::new())));
        }

        let Some(wb_entity) = self.workbench.upgrade() else {
            return Task::ready(Ok(CompletionResponse::Array(Vec::new())));
        };

        let snapshot = wb_entity.read_with(cx, |wb, cx| {
            let tab = wb.tabs.iter().find(|t| t.id == self.tab_id)?;
            let OpenTabKind::Code { doc, .. } = &tab.kind else {
                return None;
            };
            let version = doc.version();
            let path = doc.path.clone();
            let lsp_id = doc.language.lsp_id;
            let group = doc.language.lsp_server_group;
            let ready = if wb.workspace_trusted {
                group.and_then(|g| wb.lsp.ready_session(g))
            } else {
                None
            };

            let mut extra_texts = Vec::new();
            for other in &wb.tabs {
                if other.id == self.tab_id {
                    continue;
                }
                if let OpenTabKind::Code {
                    doc: other_doc,
                    editor: other_ed,
                    ..
                } = &other.kind
                    && other_doc.language.id == doc.language.id
                {
                    extra_texts.push(other_ed.read(cx).value().to_string());
                    if extra_texts.len() >= 4 {
                        break;
                    }
                }
            }
            Some((version, path, lsp_id, ready, extra_texts))
        });

        let Some((req_version, path, lsp_id, ready, extra_texts)) = snapshot else {
            return Task::ready(Ok(CompletionResponse::Array(Vec::new())));
        };

        let Some((session, in_flight_comp, _)) = ready else {
            // 未配置 / 受限 / 启动中 / 失败时立即使用零依赖本地词语补全
            if is_member_trigger && !is_explicit {
                return Task::ready(Ok(CompletionResponse::Array(Vec::new())));
            }
            return Task::ready(Ok(local_completions_to_response(
                &full_text,
                offset,
                lsp_id,
                &extra_texts,
            )));
        };

        let Some(file_path) = path else {
            return Task::ready(Ok(local_completions_to_response(
                &full_text,
                offset,
                lsp_id,
                &extra_texts,
            )));
        };
        let Ok(uri) = path_to_file_uri(&file_path) else {
            return Task::ready(Ok(local_completions_to_response(
                &full_text,
                offset,
                lsp_id,
                &extra_texts,
            )));
        };

        let utf16_pos = byte_offset_to_utf16_position(&full_text, offset);
        let weak_wb = self.workbench.clone();
        let tab_id = self.tab_id;

        cx.spawn(async move |cx| {
            let lsp_res = cx
                .background_executor()
                .spawn(async move {
                    session.completion(
                        &uri,
                        utf16_pos,
                        Some(trigger),
                        Duration::from_secs(3),
                        Some(&in_flight_comp),
                    )
                })
                .await;

            // 版本过期检查：如果请求期间文档已发生编辑或标签已关闭，丢弃过期结果
            let still_fresh = weak_wb
                .read_with(cx, |wb, _| {
                    wb.tabs.iter().find(|t| t.id == tab_id).is_some_and(|t| {
                        matches!(&t.kind, OpenTabKind::Code { doc, .. } if doc.version() == req_version)
                    })
                })
                .unwrap_or(false);
            if !still_fresh {
                return Ok(CompletionResponse::Array(Vec::new()));
            }

            if let Ok(Some(resp)) = lsp_res {
                let non_empty = match &resp {
                    CompletionResponse::Array(items) => !items.is_empty(),
                    CompletionResponse::List(list) => !list.items.is_empty(),
                };
                if non_empty {
                    return Ok(resp);
                }
            }

            // LSP 返回空、超时或出错时无感兜底本地补全
            if is_member_trigger && !is_explicit {
                return Ok(CompletionResponse::Array(Vec::new()));
            }
            Ok(local_completions_to_response(
                &full_text,
                offset,
                lsp_id,
                &extra_texts,
            ))
        })
    }
}

struct GlesDefinitionProvider {
    workbench: WeakEntity<GlesWorkbench>,
    tab_id: usize,
}

impl DefinitionProvider for GlesDefinitionProvider {
    fn definitions(
        &self,
        text: &Rope,
        offset: usize,
        _window: &mut Window,
        cx: &mut App,
    ) -> Task<Result<Vec<LocationLink>>> {
        let Some(wb_entity) = self.workbench.upgrade() else {
            return Task::ready(Ok(Vec::new()));
        };
        let snapshot = wb_entity.read_with(cx, |wb, _| {
            if !wb.workspace_trusted {
                return None;
            }
            let tab = wb.tabs.iter().find(|t| t.id == self.tab_id)?;
            let OpenTabKind::Code { doc, .. } = &tab.kind else {
                return None;
            };
            let path = doc.path.clone()?;
            let group = doc.language.lsp_server_group?;
            let (session, _, in_flight_def) = wb.lsp.ready_session(group)?;
            Some((doc.version(), path, session, in_flight_def))
        });

        let Some((req_version, path, session, in_flight_def)) = snapshot else {
            return Task::ready(Ok(Vec::new()));
        };
        let Ok(uri) = path_to_file_uri(&path) else {
            return Task::ready(Ok(Vec::new()));
        };
        let full_text = text.to_string();
        let utf16_pos = byte_offset_to_utf16_position(&full_text, offset);
        let weak_wb = self.workbench.clone();
        let tab_id = self.tab_id;

        cx.spawn(async move |cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    session.definition(
                        &uri,
                        utf16_pos,
                        Duration::from_secs(4),
                        Some(&in_flight_def),
                    )
                })
                .await;

            let still_fresh = weak_wb
                .read_with(cx, |wb, _| {
                    wb.tabs.iter().find(|t| t.id == tab_id).is_some_and(|t| {
                        matches!(&t.kind, OpenTabKind::Code { doc, .. } if doc.version() == req_version)
                    })
                })
                .unwrap_or(false);
            if !still_fresh {
                return Ok(Vec::new());
            }
            Ok(res.unwrap_or_default())
        })
    }
}

struct GlesHoverProvider {
    workbench: WeakEntity<GlesWorkbench>,
    tab_id: usize,
}

impl HoverProvider for GlesHoverProvider {
    fn hover(
        &self,
        text: &Rope,
        offset: usize,
        _window: &mut Window,
        cx: &mut App,
    ) -> Task<Result<Option<Hover>>> {
        let Some(wb_entity) = self.workbench.upgrade() else {
            return Task::ready(Ok(None));
        };
        let snapshot = wb_entity.read_with(cx, |wb, _| {
            if !wb.workspace_trusted {
                return None;
            }
            let tab = wb.tabs.iter().find(|t| t.id == self.tab_id)?;
            let OpenTabKind::Code { doc, .. } = &tab.kind else {
                return None;
            };
            let path = doc.path.clone()?;
            let group = doc.language.lsp_server_group?;
            let (session, _, _) = wb.lsp.ready_session(group)?;
            Some((doc.version(), path, session))
        });

        let Some((req_version, path, session)) = snapshot else {
            return Task::ready(Ok(None));
        };
        let Ok(uri) = path_to_file_uri(&path) else {
            return Task::ready(Ok(None));
        };
        let full_text = text.to_string();
        let utf16_pos = byte_offset_to_utf16_position(&full_text, offset);
        let weak_wb = self.workbench.clone();
        let tab_id = self.tab_id;

        cx.spawn(async move |cx| {
            let res = cx
                .background_executor()
                .spawn(async move { session.hover(&uri, utf16_pos, Duration::from_secs(2)) })
                .await;

            let still_fresh = weak_wb
                .read_with(cx, |wb, _| {
                    wb.tabs.iter().find(|t| t.id == tab_id).is_some_and(|t| {
                        matches!(&t.kind, OpenTabKind::Code { doc, .. } if doc.version() == req_version)
                    })
                })
                .unwrap_or(false);
            if !still_fresh {
                return Ok(None);
            }
            Ok(res.ok().flatten())
        })
    }
}

impl GlesWorkbench {
    pub(super) fn create_lsp_inputs(
        settings: &AppSettings,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> HashMap<String, LspGroupInputs> {
        let mut map = HashMap::new();
        for &(group, _) in LSP_SERVER_GROUPS {
            let cfg = settings.lsp_servers.get(group);
            let cmd_val = cfg.map(|c| c.command.clone()).unwrap_or_default();
            let args_val = cfg.map(|c| c.args.join(" ")).unwrap_or_default();
            let (rec_cmd, rec_args) = recommended_lsp_server(group);
            let cmd_ph = if !rec_cmd.is_empty() {
                format!("例如：{rec_cmd}")
            } else {
                "语言服务器命令".to_string()
            };
            let args_ph = if !rec_args.is_empty() {
                format!("例如：{}", rec_args.join(" "))
            } else {
                "可选参数（空格分隔）".to_string()
            };
            let command = cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder(cmd_ph)
                    .default_value(cmd_val)
            });
            let args = cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder(args_ph)
                    .default_value(args_val)
            });
            map.insert(group.to_string(), LspGroupInputs { command, args });
        }
        map
    }

    pub(super) fn attach_lsp_providers(
        &self,
        st: &mut EditorState,
        tab_id: usize,
        wb_weak: WeakEntity<Self>,
    ) {
        let lsp = st.lsp_mut();
        lsp.completion_provider = Some(Rc::new(GlesCompletionProvider {
            workbench: wb_weak.clone(),
            tab_id,
        }));
        lsp.definition_provider = Some(Rc::new(GlesDefinitionProvider {
            workbench: wb_weak.clone(),
            tab_id,
        }));
        lsp.hover_provider = Some(Rc::new(GlesHoverProvider {
            workbench: wb_weak.clone(),
            tab_id,
        }));
        lsp.show_document = Some(Rc::new(
            move |params: &ShowDocumentParams, window: &mut Window, cx: &mut App| {
                if params.external == Some(true) {
                    return false;
                }
                let Some(target_path) = file_uri_to_path(params.uri.as_str()) else {
                    return false;
                };
                if !target_path.is_file() {
                    return false;
                }
                let selection = params.selection;
                let wb_ref = wb_weak.clone();
                // 使用 defer 避免在当前 editor.update 回调内产生重入借用
                window.defer(cx, move |window, cx| {
                    let _ = wb_ref.update(cx, |wb, cx| {
                        wb.jump_to_file_location(&target_path, selection, window, cx);
                    });
                });
                true
            },
        ));
    }

    /// 跨文件/同文件跳转到指定路径与 LSP 位置，若目标处于折叠区域则自动展开并聚焦。
    pub(super) fn jump_to_file_location(
        &mut self,
        target_path: &Path,
        selection: Option<lsp_types::Range>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_file_path(target_path, window, cx);
        let Some(idx) = self.active_tab else {
            return;
        };
        if let Some(OpenTabKind::Code { editor, .. }) = self.tabs.get(idx).map(|t| &t.kind) {
            editor.update(cx, |ed, cx| {
                if let Some(range) = selection {
                    let start = Position::new(range.start.line, range.start.character);
                    ed.unfold_at(start, cx);
                    ed.set_cursor_position(start, window, cx);
                }
                ed.focus(window, cx);
            });
        }
        cx.notify();
    }

    /// 切换当前 `.h` 头文件在 C 与 C++ 之间的归属（立即重绘语法高亮并向 LSP 发送 didClose/didOpen）。
    pub(super) fn toggle_active_header_language(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(idx) = self.active_tab else {
            return;
        };
        let Some((path, old_lang, new_lang, version, text, editor)) =
            self.tabs.get_mut(idx).and_then(|tab| {
                let OpenTabKind::Code { doc, editor, .. } = &mut tab.kind else {
                    return None;
                };
                let path = doc.path.clone()?;
                if !is_header_file(&path) {
                    return None;
                }
                let old_lang = doc.language.clone();
                let new_lang = if old_lang.id == "cpp" {
                    c_language()
                } else {
                    cpp_language()
                };
                doc.set_language(new_lang.clone());
                Some((
                    path,
                    old_lang,
                    new_lang,
                    doc.version(),
                    editor.read(cx).value().to_string(),
                    editor.clone(),
                ))
            })
        else {
            return;
        };

        editor.update(cx, |ed, cx| {
            ed.set_highlighter(new_lang.id, cx);
            ed.refresh(cx);
            ed.focus(window, cx);
        });

        // 同步到 LSP：先 didClose 旧语言，再 didOpen 新语言
        if let Some(group) = old_lang.lsp_server_group
            && let Ok(uri) = path_to_file_uri(&path)
            && let Some(entry) = self.lsp.servers.get_mut(group)
            && let Some(session) = entry.session.as_ref()
            && entry.opened_docs.remove(uri.as_str()).is_some()
        {
            let _ = session.did_close(&uri);
        }
        self.ensure_lsp_for_doc(&path, &new_lang, version, &text, cx);
        self.set_toast(
            format!("当前头文件语言已切换为：{}", new_lang.display_name),
            cx,
        );
    }

    pub(super) fn sync_open_tabs_to_lsp(&mut self, cx: &mut Context<Self>) {
        let items: Vec<(PathBuf, LanguageInfo, u64, String)> = self
            .tabs
            .iter()
            .filter_map(|tab| match &tab.kind {
                OpenTabKind::Code { doc, editor, .. } => {
                    let path = doc.path.clone()?;
                    Some((
                        path,
                        doc.language.clone(),
                        doc.version(),
                        editor.read(cx).value().to_string(),
                    ))
                }
                _ => None,
            })
            .collect();
        for (path, lang, ver, text) in items {
            self.ensure_lsp_for_doc(&path, &lang, ver, &text, cx);
        }
    }

    pub(super) fn ensure_lsp_for_tab(&mut self, tab_id: usize, cx: &mut Context<Self>) {
        let Some((path, lang, ver, text)) =
            self.tabs.iter().find(|t| t.id == tab_id).and_then(|t| match &t.kind {
                OpenTabKind::Code { doc, editor, .. } => Some((
                    doc.path.clone()?,
                    doc.language.clone(),
                    doc.version(),
                    editor.read(cx).value().to_string(),
                )),
                _ => None,
            })
        else {
            return;
        };
        self.ensure_lsp_for_doc(&path, &lang, ver, &text, cx);
    }

    fn ensure_lsp_for_doc(
        &mut self,
        path: &Path,
        lang: &LanguageInfo,
        version: u64,
        text: &str,
        cx: &mut Context<Self>,
    ) {
        let Some(group) = lang.lsp_server_group else {
            return;
        };
        let Some(root) = self.workspace_root.clone() else {
            return;
        };
        if !self.workspace_trusted {
            return;
        }
        let Some(cfg) = self.settings.lsp_servers.get(group).cloned() else {
            return;
        };
        if !cfg.enabled || cfg.command.trim().is_empty() {
            return;
        }

        let sig = (cfg.command.trim().to_string(), cfg.args.clone());
        let needs_spawn = match self.lsp.servers.get(group) {
            None => true,
            Some(entry) => {
                entry.command_sig != sig
                    || matches!(entry.status, LspServerStatus::Failed(_))
                    || entry.session.as_ref().is_some_and(|s| s.is_exited())
            }
        };

        if needs_spawn {
            if let Some(mut old) = self.lsp.servers.remove(group)
                && let Some(s) = old.session.take()
            {
                s.shutdown();
            }
            let generation = self.lsp.next_generation;
            self.lsp.next_generation += 1;
            self.lsp
                .servers
                .insert(group.to_string(), ServerEntry::new(sig.clone(), generation));
            self.start_lsp_event_pump(cx);

            let group_owned = group.to_string();
            let event_tx = self.lsp.event_tx.clone();
            let cmd = sig.0;
            let args = sig.1;
            cx.spawn(async move |this, cx| {
                let spawn_root = root.clone();
                let ev_group = group_owned.clone();
                let init_res = cx
                    .background_executor()
                    .spawn(async move {
                        let session = LspSession::spawn(
                            &cmd,
                            &args,
                            &spawn_root,
                            Arc::new(move |ev| {
                                let _ = event_tx.send((ev_group.clone(), ev));
                            }),
                        )?;
                        session.initialize(&spawn_root, Duration::from_secs(15))?;
                        Ok::<LspSession, anyhow::Error>(session)
                    })
                    .await;

                let _ = this.update(cx, |wb, cx| {
                    // 若工作区已切换、信任已撤销或已被新一代启动取代，立即关闭新会话
                    let still_valid = wb.workspace_trusted
                        && wb.workspace_root.as_ref() == Some(&root)
                        && wb
                            .lsp
                            .servers
                            .get(&group_owned)
                            .is_some_and(|e| e.generation == generation);
                    match init_res {
                        Ok(session) => {
                            if !still_valid {
                                session.shutdown();
                                return;
                            }
                            if let Some(entry) = wb.lsp.servers.get_mut(&group_owned) {
                                entry.session = Some(session);
                                entry.status = LspServerStatus::Ready;
                            }
                            wb.sync_group_open_docs(&group_owned, cx);
                            cx.notify();
                        }
                        Err(err) => {
                            if still_valid
                                && let Some(entry) = wb.lsp.servers.get_mut(&group_owned)
                            {
                                entry.status = LspServerStatus::Failed(err.to_string());
                            }
                            cx.notify();
                        }
                    }
                });
            })
            .detach();
            return;
        }

        // 服务端已就绪：发送 didOpen（若尚未打开）
        let Ok(uri) = path_to_file_uri(path) else {
            return;
        };
        if let Some(entry) = self.lsp.servers.get_mut(group)
            && matches!(
                entry.status,
                LspServerStatus::Ready | LspServerStatus::Indexing(_)
            )
            && let Some(session) = entry.session.as_ref()
        {
            let uri_str = uri.to_string();
            let already_same = entry
                .opened_docs
                .get(&uri_str)
                .is_some_and(|d| d.lsp_id == lang.lsp_id);
            if !already_same {
                let ver = version.min(i32::MAX as u64) as i32;
                if session.did_open(&uri, lang.lsp_id, ver, text).is_ok() {
                    entry.opened_docs.insert(
                        uri_str,
                        OpenDocSync {
                            lsp_id: lang.lsp_id.to_string(),
                            version: ver,
                        },
                    );
                }
            }
        }
    }

    fn sync_group_open_docs(&mut self, group: &str, cx: &App) {
        let docs: Vec<(PathBuf, String, i32, String)> = self
            .tabs
            .iter()
            .filter_map(|tab| match &tab.kind {
                OpenTabKind::Code { doc, editor, .. }
                    if doc.language.lsp_server_group == Some(group) =>
                {
                    let path = doc.path.clone()?;
                    Some((
                        path,
                        doc.language.lsp_id.to_string(),
                        doc.version().min(i32::MAX as u64) as i32,
                        editor.read(cx).value().to_string(),
                    ))
                }
                _ => None,
            })
            .collect();

        if let Some(entry) = self.lsp.servers.get_mut(group)
            && let Some(session) = entry.session.as_ref()
        {
            for (path, lsp_id, ver, text) in docs {
                if let Ok(uri) = path_to_file_uri(&path) {
                    let uri_str = uri.to_string();
                    if !entry.opened_docs.contains_key(&uri_str)
                        && session.did_open(&uri, &lsp_id, ver, &text).is_ok()
                    {
                        entry.opened_docs.insert(
                            uri_str,
                            OpenDocSync {
                                lsp_id,
                                version: ver,
                            },
                        );
                    }
                }
            }
        }
    }

    pub(super) fn schedule_lsp_did_change(&self, tab_id: usize, cx: &mut Context<Self>) {
        if !self.workspace_trusted {
            return;
        }
        let Some((version, group)) = self.tabs.iter().find(|t| t.id == tab_id).and_then(|t| {
            match &t.kind {
                OpenTabKind::Code { doc, .. } => {
                    Some((doc.version(), doc.language.lsp_server_group?))
                }
                _ => None,
            }
        }) else {
            return;
        };
        if self.lsp.ready_session(group).is_none() {
            return;
        }
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(120))
                .await;
            let _ = this.update(cx, |wb, cx| {
                if !wb.workspace_trusted {
                    return;
                }
                let Some((path, cur_ver, lsp_id, text)) =
                    wb.tabs.iter().find(|t| t.id == tab_id).and_then(|t| match &t.kind {
                        OpenTabKind::Code { doc, editor, .. } if doc.version() == version => Some((
                            doc.path.clone()?,
                            doc.version(),
                            doc.language.lsp_id,
                            editor.read(cx).value().to_string(),
                        )),
                        _ => None,
                    })
                else {
                    return;
                };
                let Ok(uri) = path_to_file_uri(&path) else {
                    return;
                };
                if let Some(entry) = wb.lsp.servers.get_mut(group)
                    && let Some(session) = entry.session.as_ref()
                {
                    let uri_str = uri.to_string();
                    let ver = cur_ver.min(i32::MAX as u64) as i32;
                    if let Some(open_doc) = entry.opened_docs.get_mut(&uri_str) {
                        if ver > open_doc.version {
                            let _ = session.did_change_full(&uri, ver, &text);
                            open_doc.version = ver;
                        }
                    } else if session.did_open(&uri, lsp_id, ver, &text).is_ok() {
                        entry.opened_docs.insert(
                            uri_str,
                            OpenDocSync {
                                lsp_id: lsp_id.to_string(),
                                version: ver,
                            },
                        );
                    }
                }
            });
        })
        .detach();
    }

    pub(super) fn notify_lsp_did_save(&mut self, idx: usize, cx: &App) {
        if !self.workspace_trusted {
            return;
        }
        let Some((path, group, text)) = self.tabs.get(idx).and_then(|t| match &t.kind {
            OpenTabKind::Code { doc, editor, .. } => Some((
                doc.path.clone()?,
                doc.language.lsp_server_group?,
                editor.read(cx).value().to_string(),
            )),
            _ => None,
        }) else {
            return;
        };
        let Ok(uri) = path_to_file_uri(&path) else {
            return;
        };
        if let Some(entry) = self.lsp.servers.get(group)
            && entry.opened_docs.contains_key(uri.as_str())
            && let Some(session) = entry.session.as_ref()
        {
            let _ = session.did_save(&uri, Some(&text));
        }
    }

    pub(super) fn notify_lsp_did_close(&mut self, tab: &OpenTab) {
        let OpenTabKind::Code { doc, .. } = &tab.kind else {
            return;
        };
        let Some(path) = &doc.path else {
            return;
        };
        let Some(group) = doc.language.lsp_server_group else {
            return;
        };
        let Ok(uri) = path_to_file_uri(path) else {
            return;
        };
        self.lsp.diagnostics_by_uri.remove(uri.as_str());
        if let Some(entry) = self.lsp.servers.get_mut(group)
            && entry.opened_docs.remove(uri.as_str()).is_some()
            && let Some(session) = entry.session.as_ref()
        {
            let _ = session.did_close(&uri);
        }
    }

    fn start_lsp_event_pump(&mut self, cx: &mut Context<Self>) {
        if self.lsp.pump_running {
            return;
        }
        self.lsp.pump_running = true;
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(120))
                    .await;
                let keep_going = this
                    .update(cx, |wb, cx| {
                        let mut changed = false;
                        let mut pending_events = Vec::new();
                        while let Ok(ev) = wb.lsp.event_rx.try_recv() {
                            pending_events.push(ev);
                        }
                        for (group, ev) in pending_events {
                            wb.handle_lsp_event(&group, ev, cx);
                            changed = true;
                        }
                        if changed {
                            cx.notify();
                        }
                        let live = wb.lsp.has_live_servers();
                        if !live {
                            wb.lsp.pump_running = false;
                        }
                        live
                    })
                    .unwrap_or(false);
                if !keep_going {
                    break;
                }
            }
        })
        .detach();
    }

    fn handle_lsp_event(&mut self, group: &str, event: LspEvent, cx: &mut Context<Self>) {
        match event {
            LspEvent::Diagnostics {
                uri,
                version,
                diagnostics,
            } => {
                self.lsp
                    .diagnostics_by_uri
                    .insert(uri.clone(), (version, diagnostics.clone()));
                self.apply_diagnostics_to_matching_tab(&uri, version, &diagnostics, cx);
            }
            LspEvent::Progress {
                title,
                message,
                percentage,
                done,
                ..
            } => {
                if let Some(entry) = self.lsp.servers.get_mut(group) {
                    if done {
                        entry.status = LspServerStatus::Ready;
                    } else {
                        let mut label = title.unwrap_or_else(|| "索引中".to_string());
                        if let Some(m) = message
                            && !m.is_empty()
                        {
                            label = format!("{label}: {m}");
                        }
                        if let Some(pct) = percentage {
                            label = format!("{label} ({pct}%)");
                        }
                        entry.status = LspServerStatus::Indexing(label);
                    }
                }
            }
            LspEvent::ServerExited { reason } => {
                if let Some(entry) = self.lsp.servers.get_mut(group) {
                    entry.session = None;
                    entry.opened_docs.clear();
                    if !matches!(entry.status, LspServerStatus::Unconfigured) {
                        entry.status = LspServerStatus::Failed(reason);
                    }
                }
            }
        }
    }

    fn apply_diagnostics_to_matching_tab(
        &self,
        uri: &str,
        version: Option<i32>,
        diagnostics: &[Diagnostic],
        cx: &mut Context<Self>,
    ) {
        let Some(target_path) = file_uri_to_path(uri) else {
            return;
        };
        for tab in &self.tabs {
            if let OpenTabKind::Code { doc, editor, .. } = &tab.kind
                && let Some(doc_path) = &doc.path
                && paths_equal_normalized(doc_path, &target_path)
            {
                // 忽略明显过期版本的诊断
                if let Some(ver) = version
                    && (ver as u64) < doc.version()
                {
                    return;
                }
                let list = diagnostics.to_vec();
                editor.update(cx, |ed, cx| {
                    let rope = ed.text().clone();
                    if let Some(set) = ed.diagnostics_mut() {
                        set.reset(&rope);
                        set.extend(list);
                    }
                    cx.notify();
                });
                break;
            }
        }
    }

    pub(super) fn apply_lsp_group_settings(&mut self, group: &str, cx: &mut Context<Self>) {
        let Some(inputs) = self.lsp_inputs.get(group) else {
            return;
        };
        let command = inputs.command.read(cx).value().trim().to_string();
        let args = parse_args_string(inputs.args.read(cx).value().as_ref());
        let entry = self
            .settings
            .lsp_servers
            .entry(group.to_string())
            .or_default();
        entry.command = command;
        entry.args = args;
        let enabled = entry.enabled && !entry.command.is_empty();
        self.save_settings();

        self.lsp.shutdown_group(group, &self.tabs, cx);
        if enabled && self.workspace_trusted {
            self.sync_open_tabs_to_lsp(cx);
            self.set_toast(format!("已应用 {group} 语言服务器配置"), cx);
        } else if !enabled {
            self.set_toast(format!("已停用 {group} 语言服务器，继续使用本地补全"), cx);
        } else {
            self.set_toast("配置已保存，信任工作区后生效", cx);
        }
        cx.notify();
    }

    pub(super) fn fill_recommended_lsp_group(
        &mut self,
        group: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (rec_cmd, rec_args) = recommended_lsp_server(group);
        if rec_cmd.is_empty() {
            return;
        }
        let rec_args_vec: Vec<String> = rec_args.iter().map(|s| (*s).to_string()).collect();
        if let Some(inputs) = self.lsp_inputs.get(group) {
            let cmd = rec_cmd.to_string();
            let args_str = rec_args_vec.join(" ");
            inputs
                .command
                .update(cx, |st, cx| st.set_value(cmd, window, cx));
            inputs
                .args
                .update(cx, |st, cx| st.set_value(args_str, window, cx));
        }
        self.settings.lsp_servers.insert(
            group.to_string(),
            LspServerSettings {
                enabled: true,
                command: rec_cmd.to_string(),
                args: rec_args_vec,
            },
        );
        self.save_settings();
        self.lsp.shutdown_group(group, &self.tabs, cx);
        if self.workspace_trusted {
            self.sync_open_tabs_to_lsp(cx);
        }
        self.set_toast(format!("已填入 {group} 推荐命令并启用"), cx);
        cx.notify();
    }

    pub(super) fn render_lsp_settings_card(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = &self.palette;
        let bg = to_hsla(p.paper);
        let rail = to_hsla(p.rail);
        let border = to_hsla(p.line);
        let text = to_hsla(p.text);
        let muted = to_hsla(p.text_muted);
        let accent = to_hsla(p.accent);
        let accent_text = to_hsla(p.accent_text);
        let danger = to_hsla(p.deleted);
        let ok_col = to_hsla(p.added);

        div()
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
                    .child("语言服务 (LSP) — 本地按需接入"),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(muted)
                    .child("GlesCode 不内置语言服务器或自动下载工具。启用并填写本机命令后，仅在受信任的工作区打开对应语言文件时按需启动；未配置、受限模式或索引期间自动使用零依赖本地词语补全。"),
            )
            .children(LSP_SERVER_GROUPS.iter().enumerate().map(|(idx, &(group, label))| {
                let exts = match group {
                    "rust" => ".rs",
                    "python" => ".py / .pyi",
                    "js_ts" => ".js / .jsx / .ts / .tsx",
                    "c_cpp" => ".c / .h / .cpp / .hpp",
                    _ => "",
                };
                let cfg = self
                    .settings
                    .lsp_servers
                    .get(group)
                    .cloned()
                    .unwrap_or_default();
                let status = self
                    .lsp
                    .status_for_group(group, &self.settings, self.workspace_trusted);
                let status_col = match &status {
                    LspServerStatus::Ready => ok_col,
                    LspServerStatus::Failed(_) => danger,
                    LspServerStatus::Starting | LspServerStatus::Indexing(_) => accent,
                    _ => muted,
                };
                let inputs = self.lsp_inputs.get(group);
                let group_toggle = group.to_string();
                let group_rec = group.to_string();
                let group_apply = group.to_string();

                div()
                    .p_3()
                    .rounded(px(6.0))
                    .bg(bg)
                    .border_1()
                    .border_color(border)
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        div()
                                            .id(("lsp-toggle", idx))
                                            .px_2()
                                            .py_0p5()
                                            .rounded(px(4.0))
                                            .border_1()
                                            .border_color(if cfg.enabled { accent } else { border })
                                            .bg(if cfg.enabled { accent } else { rail })
                                            .text_color(if cfg.enabled { accent_text } else { muted })
                                            .text_xs()
                                            .cursor_pointer()
                                            .on_click(cx.listener(move |this, _, _w, cx| {
                                                let entry = this
                                                    .settings
                                                    .lsp_servers
                                                    .entry(group_toggle.clone())
                                                    .or_default();
                                                entry.enabled = !entry.enabled;
                                                this.apply_lsp_group_settings(&group_toggle, cx);
                                            }))
                                            .child(if cfg.enabled { "已启用" } else { "未启用" }),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .text_color(text)
                                            .child(label),
                                    )
                                    .child(div().text_size(px(11.0)).text_color(muted).child(exts)),
                            )
                            .child(
                                div()
                                    .text_size(px(11.0))
                                    .text_color(status_col)
                                    .child(status.badge_text()),
                            ),
                    )
                    .when_some(inputs, |d, inp| {
                        d.child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w(px(180.0))
                                        .child(Input::new(&inp.command)),
                                )
                                .child(
                                    div()
                                        .w(px(160.0))
                                        .child(Input::new(&inp.args)),
                                )
                                .child(
                                    div()
                                        .id(("lsp-rec", idx))
                                        .px_2p5()
                                        .py_1()
                                        .rounded(px(5.0))
                                        .border_1()
                                        .border_color(border)
                                        .bg(rail)
                                        .text_xs()
                                        .text_color(text)
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.fill_recommended_lsp_group(&group_rec, window, cx);
                                        }))
                                        .child("填入推荐命令"),
                                )
                                .child(
                                    div()
                                        .id(("lsp-apply", idx))
                                        .px_2p5()
                                        .py_1()
                                        .rounded(px(5.0))
                                        .bg(accent)
                                        .text_color(accent_text)
                                        .text_xs()
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |this, _, _w, cx| {
                                            this.apply_lsp_group_settings(&group_apply, cx);
                                        }))
                                        .child("应用"),
                                ),
                        )
                    })
            }))
    }
}

pub(super) fn header_is_cpp(settings: &AppSettings) -> bool {
    settings.header_language == HeaderLanguage::Cpp
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lsp_status_enforces_unconfigured_and_restricted_boundaries() {
        let mgr = LspManager::new();
        let mut settings = AppSettings::default();
        // 方案 A 默认未启用且命令为空
        assert_eq!(
            mgr.status_for_group("rust", &settings, true),
            LspServerStatus::Unconfigured
        );
        // 启用并填写命令，但在受限模式下必须保持 Restricted
        settings.lsp_servers.insert(
            "rust".into(),
            LspServerSettings {
                enabled: true,
                command: "rust-analyzer".into(),
                args: vec![],
            },
        );
        assert_eq!(
            mgr.status_for_group("rust", &settings, false),
            LspServerStatus::Restricted
        );
        // 本地词语补全兜底可独立产出补全项
        let text = "fn calculate_delta() {}\nlet v = calc";
        let resp = local_completions_to_response(text, text.len(), "rust", &[]);
        match resp {
            CompletionResponse::Array(items) => {
                assert!(items.iter().any(|i| i.label == "calculate_delta"));
            }
            _ => panic!("expected array response"),
        }
    }
}
