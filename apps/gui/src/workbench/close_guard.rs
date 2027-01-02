use std::collections::VecDeque;
use std::path::PathBuf;

use gpui::prelude::*;
use gpui::{Context, FocusHandle, Focusable, MouseButton, Window, div, px};
use gpui_component::input::Position;

use super::{GlesWorkbench, OpenTabKind, sessions};
use crate::folder_picker::{FolderPickerView, PickMode};
use crate::icons::{GlesIcon, gles_icon};
use crate::theme::{to_hsla, to_hsla_alpha};

/// 所有待关闭标签处理完毕后执行的后续动作。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum AfterCloseAction {
    None,
    CloseWindow,
    SwitchWorkspace(PathBuf),
}

/// 关闭保护队列：统一覆盖单标签关闭按钮、Ctrl+W、批量关闭、切换项目与关闭窗口。
#[derive(Debug, Clone)]
pub(super) struct CloseSession {
    pub remaining_tab_ids: VecDeque<usize>,
    pub prompting_tab_id: Option<usize>,
    pub after: AfterCloseAction,
    pub restore_tab_id: Option<usize>,
    pub restore_cursor: Option<Position>,
    pub restore_focus: Option<FocusHandle>,
}

/// 用于单元测试驱动关闭队列核心状态流转的结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum QueueStep {
    RemoveClean(usize),
    PromptDirty(usize),
    Finished(AfterCloseAction),
}

impl CloseSession {
    pub(super) fn new(
        tab_ids: Vec<usize>,
        after: AfterCloseAction,
        restore_tab_id: Option<usize>,
        restore_cursor: Option<Position>,
        restore_focus: Option<FocusHandle>,
    ) -> Self {
        Self {
            remaining_tab_ids: VecDeque::from(tab_ids),
            prompting_tab_id: None,
            after,
            restore_tab_id,
            restore_cursor,
            restore_focus,
        }
    }

    /// 计算下一步动作（纯函数，便于单测验证顺序与保护语义）。
    pub(super) fn next_step(&mut self, mut is_tab_dirty: impl FnMut(usize) -> Option<bool>) -> QueueStep {
        while let Some(tab_id) = self.remaining_tab_ids.pop_front() {
            match is_tab_dirty(tab_id) {
                None => continue,
                Some(false) => return QueueStep::RemoveClean(tab_id),
                Some(true) => {
                    self.prompting_tab_id = Some(tab_id);
                    return QueueStep::PromptDirty(tab_id);
                }
            }
        }
        self.prompting_tab_id = None;
        QueueStep::Finished(self.after.clone())
    }
}

impl GlesWorkbench {
    pub(super) fn has_close_prompt(&self) -> bool {
        self.close_session
            .as_ref()
            .is_some_and(|s| s.prompting_tab_id.is_some())
    }

    /// 单标签关闭统一入口（关闭按钮与 Ctrl+W 共用）。
    pub(super) fn request_close_tab(
        &mut self,
        idx: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.tabs.get(idx) else {
            return;
        };
        let tab_id = tab.id;
        self.request_close_tabs(vec![tab_id], AfterCloseAction::None, window, cx);
    }

    /// 批量关闭其他标签（保留 `keep_idx`）。
    pub(super) fn request_close_other_tabs(
        &mut self,
        keep_idx: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(keep_id) = self.tabs.get(keep_idx).map(|t| t.id) else {
            return;
        };
        let ids: Vec<usize> = self
            .tabs
            .iter()
            .filter(|t| t.id != keep_id)
            .map(|t| t.id)
            .collect();
        self.request_close_tabs(ids, AfterCloseAction::None, window, cx);
    }

    /// 批量关闭右侧标签。
    pub(super) fn request_close_tabs_to_right(
        &mut self,
        from_idx: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if from_idx + 1 >= self.tabs.len() {
            return;
        }
        let ids: Vec<usize> = self.tabs[from_idx + 1..].iter().map(|t| t.id).collect();
        self.request_close_tabs(ids, AfterCloseAction::None, window, cx);
    }

    /// 批量关闭全部标签。
    pub(super) fn request_close_all_tabs(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ids: Vec<usize> = self.tabs.iter().map(|t| t.id).collect();
        self.request_close_tabs(ids, AfterCloseAction::None, window, cx);
    }

    /// 退出窗口或切换工作区的统一保护入口。
    /// 关闭窗口时先写入热退出备份，主动关闭标签或切换目录仍沿用确认流程。
    /// 返回 `false` 表示已启动逐个保存确认流程或持久化失败。
    pub(super) fn request_leave_workspace(
        &mut self,
        after: AfterCloseAction,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) -> bool {
        let dirty_ids: Vec<usize> = self
            .tabs
            .iter()
            .enumerate()
            .filter_map(|(i, t)| self.is_tab_dirty_live(i, cx).then_some(t.id))
            .collect();
        if dirty_ids.is_empty() || matches!(after, AfterCloseAction::CloseWindow) {
            if let Err(e) = self.persist(cx) {
                self.set_error_toast(format!("保存工作区会话失败：{e}"), cx);
                return false;
            }
            return true;
        }

        let (restore_tab_id, restore_cursor, restore_focus) = self.capture_restore_context(cx);
        let session = CloseSession::new(
            dirty_ids,
            after,
            restore_tab_id,
            restore_cursor,
            restore_focus,
        );
        self.close_session = Some(session);
        if let Some(window) = window {
            self.advance_close_session(window, cx);
        } else {
            // `on_window_should_close` 回调无 `&mut Window`，只需锁定第一个脏标签弹出确认框。
            self.advance_close_session_headless(cx);
        }
        false
    }

    pub(super) fn request_close_tabs(
        &mut self,
        tab_ids: Vec<usize>,
        after: AfterCloseAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if tab_ids.is_empty() && after == AfterCloseAction::None {
            return;
        }
        let (restore_tab_id, restore_cursor, restore_focus) = self.capture_restore_context(cx);
        self.close_session = Some(CloseSession::new(
            tab_ids,
            after,
            restore_tab_id,
            restore_cursor,
            restore_focus,
        ));
        self.advance_close_session(window, cx);
    }

    fn capture_restore_context(
        &self,
        cx: &Context<Self>,
    ) -> (Option<usize>, Option<Position>, Option<FocusHandle>) {
        let Some(idx) = self.active_tab else {
            return (None, None, Some(self.focus_handle.clone()));
        };
        let Some(tab) = self.tabs.get(idx) else {
            return (None, None, Some(self.focus_handle.clone()));
        };
        let (cursor, focus) = match &tab.kind {
            OpenTabKind::Code { editor, .. } => {
                let st = editor.read(cx);
                (Some(st.cursor_position()), Some(st.focus_handle(cx)))
            }
            _ => (None, Some(self.focus_handle.clone())),
        };
        (Some(tab.id), cursor, focus)
    }

    fn advance_close_session_headless(&mut self, cx: &mut Context<Self>) {
        let Some(mut session) = self.close_session.take() else {
            return;
        };
        loop {
            let step = session.next_step(|tab_id| {
                self.tabs
                    .iter()
                    .position(|t| t.id == tab_id)
                    .map(|idx| self.is_tab_dirty_live(idx, cx))
            });
            match step {
                QueueStep::RemoveClean(tab_id) => {
                    if let Some(idx) = self.tabs.iter().position(|t| t.id == tab_id) {
                        self.remove_tab_now(idx, cx);
                    }
                }
                QueueStep::PromptDirty(tab_id) => {
                    if let Some(idx) = self.tabs.iter().position(|t| t.id == tab_id) {
                        self.active_tab = Some(idx);
                    }
                    self.close_session = Some(session);
                    cx.notify();
                    return;
                }
                QueueStep::Finished(_) => {
                    cx.notify();
                    return;
                }
            }
        }
    }

    pub(super) fn advance_close_session(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(mut session) = self.close_session.take() else {
            return;
        };
        loop {
            let step = session.next_step(|tab_id| {
                self.tabs
                    .iter()
                    .position(|t| t.id == tab_id)
                    .map(|idx| self.is_tab_dirty_live(idx, cx))
            });
            match step {
                QueueStep::RemoveClean(tab_id) => {
                    if let Some(idx) = self.tabs.iter().position(|t| t.id == tab_id) {
                        self.remove_tab_now(idx, cx);
                    }
                }
                QueueStep::PromptDirty(tab_id) => {
                    if let Some(idx) = self.tabs.iter().position(|t| t.id == tab_id) {
                        self.active_tab = Some(idx);
                    }
                    self.close_session = Some(session);
                    cx.notify();
                    return;
                }
                QueueStep::Finished(after) => {
                    self.complete_after_close_action(after, window, cx);
                    cx.notify();
                    return;
                }
            }
        }
    }

    fn complete_after_close_action(
        &mut self,
        after: AfterCloseAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match after {
            AfterCloseAction::None => {}
            AfterCloseAction::CloseWindow => {
                if let Err(e) = self.persist(cx) {
                    self.set_error_toast(format!("保存工作区会话失败：{e}"), cx);
                    return;
                }
                window.remove_window();
            }
            AfterCloseAction::SwitchWorkspace(path) => {
                if let Err(e) = self.persist(cx) {
                    self.set_error_toast(format!("保存工作区会话失败：{e}"), cx);
                    return;
                }
                self.enter_folder(path, window, cx);
            }
        }
    }

    /// 取消当前关闭流程并把焦点和光标恢复到触发关闭前的位置。
    pub(super) fn cancel_close_session(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(session) = self.close_session.take() else {
            return;
        };
        if let Some(restore_id) = session.restore_tab_id
            && let Some(idx) = self.tabs.iter().position(|t| t.id == restore_id)
        {
            self.active_tab = Some(idx);
            if let OpenTabKind::Code { editor, .. } = &self.tabs[idx].kind {
                editor.update(cx, |ed, cx| {
                    if let Some(pos) = session.restore_cursor {
                        ed.set_cursor_position(pos, window, cx);
                    }
                    ed.focus(window, cx);
                });
                cx.notify();
                return;
            }
        }
        if let Some(fh) = session.restore_focus {
            fh.focus(window, cx);
        } else {
            self.focus_handle.focus(window, cx);
        }
        cx.notify();
    }

    /// 用户在确认框中明确点击「不保存」：放弃该标签修改并继续关闭流程。
    pub(super) fn confirm_discard_prompted_tab(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab_id) = self
            .close_session
            .as_mut()
            .and_then(|s| s.prompting_tab_id.take())
        else {
            return;
        };
        let is_leaving = self
            .close_session
            .as_ref()
            .is_some_and(|s| s.after != AfterCloseAction::None);
        if !is_leaving {
            if let Some(idx) = self.tabs.iter().position(|t| t.id == tab_id) {
                self.remove_tab_now(idx, cx);
            }
        } else if let Some(idx) = self.tabs.iter().position(|t| t.id == tab_id)
            && let OpenTabKind::Code { doc, .. } = &mut self.tabs[idx].kind
        {
            // 退出或切换工作区时保留标签列表用于会话记录，但丢弃脏状态（不写盘）。
            let saved = doc.saved_text().to_string();
            doc.sync_from_editor_text(&saved);
        }
        self.advance_close_session(window, cx);
    }

    /// 用户在确认框中点击「保存」：仅在保存成功后才关闭并继续；保存失败则中止流程并保留修改。
    pub(super) fn confirm_save_prompted_tab(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab_id) = self
            .close_session
            .as_ref()
            .and_then(|s| s.prompting_tab_id)
        else {
            return;
        };
        let Some(idx) = self.tabs.iter().position(|t| t.id == tab_id) else {
            if let Some(s) = &mut self.close_session {
                s.prompting_tab_id = None;
            }
            self.advance_close_session(window, cx);
            return;
        };

        let needs_dir_pick = self.workspace_root.is_none()
            && matches!(
                &self.tabs[idx].kind,
                OpenTabKind::Code { doc, .. } if doc.path.is_none()
            );

        if needs_dir_pick {
            self.open_save_dir_picker_for_close_tab(tab_id, window, cx);
            return;
        }

        match self.save_tab_at_index(idx, cx) {
            Ok(()) => {
                let is_leaving = self
                    .close_session
                    .as_ref()
                    .is_some_and(|s| s.after != AfterCloseAction::None);
                if let Some(s) = &mut self.close_session {
                    s.prompting_tab_id = None;
                }
                if !is_leaving
                    && let Some(cur_idx) = self.tabs.iter().position(|t| t.id == tab_id)
                {
                    self.remove_tab_now(cur_idx, cx);
                }
                self.advance_close_session(window, cx);
            }
            Err(err) => {
                // 保存失败：保留未保存内容与脏标记，中止整个关闭流程，并显示可手动关闭的错误提示。
                self.close_session = None;
                self.set_error_toast(format!("保存失败，已保留修改：{err}"), cx);
                if let Some(OpenTabKind::Code { editor, .. }) =
                    self.tabs.get(idx).map(|t| &t.kind)
                {
                    editor.update(cx, |ed, cx| ed.focus(window, cx));
                }
                cx.notify();
            }
        }
    }

    fn open_save_dir_picker_for_close_tab(
        &mut self,
        tab_id: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let weak = cx.weak_entity();
        let cancel_weak = weak.clone();
        let palette = self.palette.clone();
        let picker = cx.new(|cx| {
            FolderPickerView::new(
                PickMode::Folder,
                "选择未命名文件的保存目录",
                "保存到此目录",
                None,
                palette,
                move |folder, window, cx| {
                    let _ = weak.update(cx, |wb, cx| {
                        wb.folder_picker = None;
                        let Some(idx) = wb.tabs.iter().position(|t| t.id == tab_id) else {
                            wb.advance_close_session(window, cx);
                            return;
                        };
                        let target = sessions::untitled_path(&folder, idx);
                        let save_res = wb.save_tab_as_at_index(idx, &target, cx);
                        match save_res {
                            Ok(()) => {
                                let is_leaving = wb
                                    .close_session
                                    .as_ref()
                                    .is_some_and(|s| s.after != AfterCloseAction::None);
                                if let Some(s) = &mut wb.close_session {
                                    s.prompting_tab_id = None;
                                }
                                if !is_leaving
                                    && let Some(cur_idx) =
                                        wb.tabs.iter().position(|t| t.id == tab_id)
                                {
                                    wb.remove_tab_now(cur_idx, cx);
                                }
                                wb.advance_close_session(window, cx);
                            }
                            Err(err) => {
                                wb.close_session = None;
                                wb.set_error_toast(format!("保存失败，已保留修改：{err}"), cx);
                            }
                        }
                        cx.notify();
                    });
                },
                move |window, cx| {
                    let _ = cancel_weak.update(cx, |wb, cx| {
                        wb.folder_picker = None;
                        wb.cancel_close_session(window, cx);
                    });
                },
                window,
                cx,
            )
        });
        self.folder_picker = Some(picker);
        cx.notify();
    }

    pub(super) fn render_close_prompt(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = &self.palette;
        let bg = to_hsla(p.paper);
        let rail = to_hsla(p.rail);
        let border = to_hsla(p.line);
        let text = to_hsla(p.text);
        let muted = to_hsla(p.text_muted);
        let accent = to_hsla(p.accent);
        let accent_text = to_hsla(p.accent_text);
        let hover_bg = to_hsla(p.surface_hover);
        let danger = to_hsla(p.danger);

        let (title, remaining_dirty) = if let Some(session) = &self.close_session {
            let name = session
                .prompting_tab_id
                .and_then(|id| self.tabs.iter().find(|t| t.id == id))
                .map(|t| t.title())
                .unwrap_or_else(|| "当前文档".to_string());
            let more = session
                .remaining_tab_ids
                .iter()
                .filter(|id| {
                    self.tabs
                        .iter()
                        .position(|t| t.id == **id)
                        .is_some_and(|i| self.is_tab_dirty_live(i, cx))
                })
                .count();
            (name, more)
        } else {
            ("当前文档".to_string(), 0)
        };

        div()
            .id("close-guard-backdrop")
            .absolute()
            .inset_0()
            .occlude()
            .bg(to_hsla_alpha(p.paper, 0.72))
            .flex()
            .items_center()
            .justify_center()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    this.cancel_close_session(window, cx);
                }),
            )
            .child(
                div()
                    .w(px(440.0))
                    .p_5()
                    .rounded(px(10.0))
                    .bg(rail)
                    .border_1()
                    .border_color(border)
                    .shadow_lg()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(div().text_color(accent).child(gles_icon(GlesIcon::AlertCircle, 16.0)))
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(gpui::FontWeight::BOLD)
                                    .text_color(text)
                                    .child(format!("是否保存对「{title}」的更改？")),
                            ),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(muted)
                            .child(if remaining_dirty > 0 {
                                format!(
                                    "如果不保存，此文件的未保存修改将丢失。队列中还有 {remaining_dirty} 个未保存文件将逐一确认。"
                                )
                            } else {
                                "如果不保存，此文件的未保存修改将丢失。按 Esc 取消并返回原光标位置。".to_string()
                            }),
                    )
                    .child(
                        div()
                            .pt_2()
                            .flex()
                            .items_center()
                            .justify_end()
                            .gap_2()
                            .child(
                                div()
                                    .id("close-guard-cancel")
                                    .px_3()
                                    .py_1p5()
                                    .rounded(px(6.0))
                                    .border_1()
                                    .border_color(border)
                                    .bg(bg)
                                    .text_xs()
                                    .text_color(text)
                                    .cursor_pointer()
                                    .hover(move |s| s.bg(hover_bg))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.cancel_close_session(window, cx);
                                    }))
                                    .child("取消"),
                            )
                            .child(
                                div()
                                    .id("close-guard-discard")
                                    .px_3()
                                    .py_1p5()
                                    .rounded(px(6.0))
                                    .border_1()
                                    .border_color(border)
                                    .bg(bg)
                                    .text_xs()
                                    .text_color(danger)
                                    .cursor_pointer()
                                    .hover(move |s| s.bg(hover_bg))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.confirm_discard_prompted_tab(window, cx);
                                    }))
                                    .child("不保存"),
                            )
                            .child(
                                div()
                                    .id("close-guard-save")
                                    .px_3p5()
                                    .py_1p5()
                                    .rounded(px(6.0))
                                    .bg(accent)
                                    .text_color(accent_text)
                                    .text_xs()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.confirm_save_prompted_tab(window, cx);
                                    }))
                                    .child("保存"),
                            ),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    #[test]
    fn close_queue_removes_clean_tabs_and_prompts_dirty_tabs_sequentially() {
        let mut dirty_map = HashMap::from([(1, false), (2, true), (3, false), (4, true)]);
        let mut session = CloseSession::new(
            vec![1, 2, 3, 4],
            AfterCloseAction::CloseWindow,
            Some(2),
            Some(Position::new(5, 3)),
            None,
        );

        assert_eq!(
            session.next_step(|id| dirty_map.get(&id).copied()),
            QueueStep::RemoveClean(1)
        );
        dirty_map.remove(&1);

        assert_eq!(
            session.next_step(|id| dirty_map.get(&id).copied()),
            QueueStep::PromptDirty(2)
        );
        assert_eq!(session.prompting_tab_id, Some(2));
        // 模拟保存成功后移除 2，继续推进队列
        dirty_map.remove(&2);
        session.prompting_tab_id = None;

        assert_eq!(
            session.next_step(|id| dirty_map.get(&id).copied()),
            QueueStep::RemoveClean(3)
        );
        dirty_map.remove(&3);

        assert_eq!(
            session.next_step(|id| dirty_map.get(&id).copied()),
            QueueStep::PromptDirty(4)
        );
        // 模拟明确选择“不保存”并移除 4
        dirty_map.remove(&4);
        session.prompting_tab_id = None;

        assert_eq!(
            session.next_step(|id| dirty_map.get(&id).copied()),
            QueueStep::Finished(AfterCloseAction::CloseWindow)
        );
    }

    #[test]
    fn close_queue_skips_missing_tabs_and_preserves_restore_context() {
        let dirty_map = HashMap::from([(10, true)]);
        let mut session = CloseSession::new(
            vec![99, 10],
            AfterCloseAction::None,
            Some(10),
            Some(Position::new(12, 8)),
            None,
        );
        assert_eq!(
            session.next_step(|id| dirty_map.get(&id).copied()),
            QueueStep::PromptDirty(10)
        );
        assert_eq!(session.restore_tab_id, Some(10));
        assert_eq!(session.restore_cursor, Some(Position::new(12, 8)));
    }
}
