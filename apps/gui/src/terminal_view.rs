use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use gles_core::theme::GlesPalette;
use gles_terminal::{TerminalRgb, TerminalSession};
use gpui::prelude::*;
use gpui::{App, Context, FocusHandle, Focusable, KeyDownEvent, Window, div, px, rgb};

use crate::theme::to_hsla;

/// 纯 Rust GPU 渲染的集成终端视图（ConPTY + `alacritty_terminal`）。
pub struct TerminalView {
    session: Option<Arc<TerminalSession>>,
    error: Option<String>,
    shell: String,
    cwd: PathBuf,
    palette: GlesPalette,
    font_family: String,
    font_size: f32,
    focus_handle: FocusHandle,
}

impl TerminalView {
    pub fn new(
        shell: String,
        cwd: PathBuf,
        palette: GlesPalette,
        font_family: String,
        font_size: f32,
        cx: &mut Context<Self>,
    ) -> Self {
        let (session, error) = match TerminalSession::spawn(&shell, &cwd, 120, 22) {
            Ok(s) => (Some(Arc::new(s)), None),
            Err(e) => (None, Some(e.to_string())),
        };

        // 轻量后台定时刷新终端网格快照，保持流畅输出。
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(45))
                    .await;
                let ok = this.update(cx, |_, cx| cx.notify()).is_ok();
                if !ok {
                    break;
                }
            }
        })
        .detach();

        Self {
            session,
            error,
            shell,
            cwd,
            palette,
            font_family,
            font_size,
            focus_handle: cx.focus_handle(),
        }
    }

    pub fn set_palette(&mut self, palette: GlesPalette) {
        self.palette = palette;
    }

    pub fn restart(&mut self, new_cwd: &Path) {
        self.cwd = new_cwd.to_path_buf();
        if let Some(old) = self.session.take() {
            old.kill();
        }
        match TerminalSession::spawn(&self.shell, &self.cwd, 120, 22) {
            Ok(s) => {
                self.session = Some(Arc::new(s));
                self.error = None;
            }
            Err(e) => {
                self.error = Some(e.to_string());
            }
        }
    }

    pub fn send_text(&self, text: &str) {
        if let Some(s) = &self.session {
            let _ = s.write_str(text);
        }
    }

    fn on_key_down(&mut self, ev: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let Some(session) = &self.session else {
            return;
        };
        let mods = ev.keystroke.modifiers;
        let key = ev.keystroke.key.as_str();

        // 粘贴快捷键 Ctrl+V / Ctrl+Shift+V
        if mods.control && key.eq_ignore_ascii_case("v") {
            if let Some(item) = cx.read_from_clipboard()
                && let Some(text) = item.text()
            {
                let _ = session.write_str(&text);
            }
            cx.stop_propagation();
            return;
        }

        // Ctrl+字母控制字符（如 Ctrl+C = 0x03, Ctrl+D = 0x04, Ctrl+L = 0x0C）
        if mods.control && !mods.alt && key.len() == 1 {
            let ch = key.as_bytes()[0].to_ascii_lowercase();
            if ch.is_ascii_lowercase() {
                let ctrl_byte = ch - b'a' + 1;
                let _ = session.write_bytes(&[ctrl_byte]);
                cx.stop_propagation();
                return;
            }
        }

        let seq: Option<&[u8]> = match key {
            "enter" => Some(b"\r"),
            "backspace" => Some(b"\x7f"),
            "tab" => Some(b"\t"),
            "escape" => Some(b"\x1b"),
            "up" => Some(b"\x1b[A"),
            "down" => Some(b"\x1b[B"),
            "right" => Some(b"\x1b[C"),
            "left" => Some(b"\x1b[D"),
            "home" => Some(b"\x1b[H"),
            "end" => Some(b"\x1b[F"),
            "delete" => Some(b"\x1b[3~"),
            "pageup" => Some(b"\x1b[5~"),
            "pagedown" => Some(b"\x1b[6~"),
            _ => None,
        };

        if let Some(bytes) = seq {
            let _ = session.write_bytes(bytes);
            cx.stop_propagation();
        } else if let Some(ch) = &ev.keystroke.key_char
            && !mods.control
            && !mods.alt
        {
            let _ = session.write_str(ch);
            cx.stop_propagation();
        }
    }
}

impl Focusable for TerminalView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

fn to_gpui_rgb(c: TerminalRgb) -> gpui::Hsla {
    let hex = ((c.r as u32) << 16) | ((c.g as u32) << 8) | (c.b as u32);
    rgb(hex).into()
}

impl Render for TerminalView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = &self.palette;
        let bg = to_hsla(p.paper);
        let text = to_hsla(p.text);
        let muted = to_hsla(p.text_muted);
        let accent = to_hsla(p.accent);
        let danger = to_hsla(p.danger);
        let focused = self.focus_handle.is_focused(window);

        if let Some(err) = &self.error {
            return div()
                .size_full()
                .bg(bg)
                .p_3()
                .text_xs()
                .text_color(danger)
                .child(format!("终端启动失败：{err}"))
                .into_any_element();
        }

        let Some(session) = &self.session else {
            return div().size_full().bg(bg).into_any_element();
        };

        let snap = session.snapshot(p.is_dark);

        div()
            .id("gles-terminal-surface")
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key_down))
            .on_click(cx.listener(|this, _, window, cx| {
                this.focus_handle.focus(window, cx);
            }))
            .size_full()
            .bg(bg)
            .px_3()
            .py_2()
            .overflow_y_scroll()
            .font_family(self.font_family.clone())
            .text_size(px(self.font_size))
            .line_height(px(self.font_size * 1.38))
            .flex()
            .flex_col()
            .children(snap.lines.into_iter().enumerate().map(|(row_idx, line)| {
                let is_cursor_row = focused && row_idx == snap.cursor_row && !snap.exited;
                div()
                    .w_full()
                    .min_h(px(self.font_size * 1.35))
                    .flex()
                    .flex_row()
                    .items_center()
                    .children(line.spans.into_iter().map(|span| {
                        let fg = span.fg.map(to_gpui_rgb).unwrap_or(text);
                        let mut el = div().text_color(fg).child(span.text);
                        if let Some(span_bg) = span.bg {
                            el = el.bg(to_gpui_rgb(span_bg));
                        }
                        if span.bold {
                            el = el.font_weight(gpui::FontWeight::BOLD);
                        }
                        el
                    }))
                    .when(is_cursor_row, |d| {
                        d.child(div().w(px(7.0)).h(px(self.font_size)).bg(accent))
                    })
            }))
            .when(snap.exited, |d| {
                d.child(
                    div()
                        .mt_2()
                        .text_xs()
                        .text_color(muted)
                        .child("终端进程已退出，点击面板右上角“重启终端”可重新启动。"),
                )
            })
            .into_any_element()
    }
}
