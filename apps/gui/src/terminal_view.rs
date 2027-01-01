use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use gles_core::theme::GlesPalette;
use gles_terminal::{ShellProfile, TerminalRgb, TerminalSession};
use gpui::prelude::*;
use gpui::{
    App, Context, FocusHandle, Focusable, KeyDownEvent, ScrollDelta, ScrollEvent, Window, canvas,
    div, px, rgb,
};

use crate::icons::{GlesIcon, gles_icon};
use crate::theme::to_hsla;

/// 纯 Rust GPU 渲染的集成终端视图（ConPTY + `alacritty_terminal`）。
pub struct TerminalView {
    pub id: usize,
    pub title: String,
    pub profile: ShellProfile,
    session: Option<Arc<TerminalSession>>,
    error: Option<String>,
    cwd: PathBuf,
    palette: GlesPalette,
    font_family: String,
    font_size: f32,
    last_cols: u16,
    last_rows: u16,
    focus_handle: FocusHandle,
}

impl TerminalView {
    pub fn new(
        id: usize,
        profile: ShellProfile,
        cwd: PathBuf,
        palette: GlesPalette,
        font_family: String,
        font_size: f32,
        cx: &mut Context<Self>,
    ) -> Self {
        let arg_refs: Vec<&str> = profile.args.iter().map(|s| s.as_str()).collect();
        let (session, error) =
            match TerminalSession::spawn_with_args(&profile.executable, &arg_refs, &cwd, 100, 20) {
                Ok(s) => (Some(Arc::new(s)), None),
                Err(e) => (None, Some(e.to_string())),
            };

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
            id,
            title: profile.label.clone(),
            profile,
            session,
            error,
            cwd,
            palette,
            font_family,
            font_size,
            last_cols: 100,
            last_rows: 20,
            focus_handle: cx.focus_handle(),
        }
    }

    pub fn set_palette(&mut self, palette: GlesPalette) {
        self.palette = palette;
    }

    pub fn set_font_size(&mut self, font_size: f32) {
        self.font_size = font_size.clamp(10.0, 24.0);
    }

    pub fn is_exited(&self) -> bool {
        self.session.as_ref().is_none_or(|s| s.is_exited())
    }

    pub fn clear(&self) {
        if let Some(s) = &self.session {
            s.clear_screen();
        }
    }

    pub fn kill(&mut self) {
        if let Some(old) = self.session.take() {
            old.kill();
        }
    }

    /// 只识别默认 PowerShell/CMD 的本地提示符，无法识别时保留启动目录。
    pub(crate) fn working_directory(&self) -> PathBuf {
        let Some(session) = &self.session else {
            return self.cwd.clone();
        };
        let snapshot = session.snapshot(self.palette.is_dark);
        if snapshot.display_offset == 0
            && let Some(row) = snapshot.lines.get(snapshot.cursor_row)
        {
            let prompt: String = row.spans.iter().map(|s| s.text.as_str()).collect();
            if let Some(path) = prompt_directory(&prompt, &self.profile.id)
                && path.is_dir()
            {
                return path;
            }
        }
        self.cwd.clone()
    }

    pub fn restart(&mut self, new_cwd: &Path) {
        self.cwd = new_cwd.to_path_buf();
        if let Some(old) = self.session.take() {
            old.kill();
        }
        let arg_refs: Vec<&str> = self.profile.args.iter().map(|s| s.as_str()).collect();
        match TerminalSession::spawn_with_args(
            &self.profile.executable,
            &arg_refs,
            &self.cwd,
            self.last_cols.max(40),
            self.last_rows.max(8),
        ) {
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

    fn apply_pixel_size(&mut self, width_px: f32, height_px: f32) {
        let usable_w = (width_px - 24.0).max(160.0);
        let usable_h = (height_px - 16.0).max(60.0);
        // Consolas / 等宽字体经验字符宽高比例
        let char_w = (self.font_size * 0.56).max(6.0);
        let line_h = (self.font_size * 1.38).max(14.0);
        let cols = (usable_w / char_w).floor().clamp(24.0, 260.0) as u16;
        let rows = (usable_h / line_h).floor().clamp(5.0, 120.0) as u16;
        if cols != self.last_cols || rows != self.last_rows {
            self.last_cols = cols;
            self.last_rows = rows;
            if let Some(session) = &self.session {
                let _ = session.resize(cols, rows);
            }
        }
    }

    fn on_scroll_wheel(&mut self, ev: &ScrollEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let Some(session) = &self.session else {
            return;
        };
        let delta_lines = match ev.delta {
            ScrollDelta::Lines(p) => p.y.round() as i32,
            ScrollDelta::Pixels(p) => (f32::from(p.y) / (self.font_size * 1.38)).round() as i32,
        };
        if delta_lines != 0 {
            session.scroll_lines(delta_lines * 2);
            cx.notify();
            cx.stop_propagation();
        }
    }

    fn on_key_down(&mut self, ev: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let Some(session) = &self.session else {
            return;
        };
        let mods = ev.keystroke.modifiers;
        let key = ev.keystroke.key.as_str();

        // 放行工作台级终端快捷键（Ctrl+`、Ctrl+Shift+`、Ctrl+J）
        if mods.control && (key == "`" || (key.eq_ignore_ascii_case("j") && !mods.shift)) {
            return;
        }

        // 粘贴快捷键 Ctrl+V / Ctrl+Shift+V
        if mods.control && key.eq_ignore_ascii_case("v") {
            if let Some(item) = cx.read_from_clipboard()
                && let Some(text) = item.text()
            {
                session.scroll_to_bottom();
                let _ = session.write_str(&text);
            }
            cx.stop_propagation();
            return;
        }

        // Ctrl+字母控制字符（如 Ctrl+C = 0x03, Ctrl+D = 0x04, Ctrl+L = 0x0C）
        if mods.control && !mods.alt && !mods.shift && key.len() == 1 {
            let ch = key.as_bytes()[0].to_ascii_lowercase();
            if ch.is_ascii_lowercase() {
                session.scroll_to_bottom();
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
            session.scroll_to_bottom();
            let _ = session.write_bytes(bytes);
            cx.stop_propagation();
        } else if let Some(ch) = &ev.keystroke.key_char
            && !mods.control
            && !mods.alt
        {
            session.scroll_to_bottom();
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
                .flex()
                .items_center()
                .gap_2()
                .text_xs()
                .text_color(danger)
                .child(gles_icon(GlesIcon::AlertCircle, 14.0))
                .child(format!("终端启动失败：{err}"))
                .into_any_element();
        }

        let Some(session) = &self.session else {
            return div().size_full().bg(bg).into_any_element();
        };

        let snap = session.snapshot(p.is_dark);
        let entity = cx.entity().downgrade();
        let size_tracker = canvas(
            move |bounds, _window, cx| {
                let w = f32::from(bounds.size.width);
                let h = f32::from(bounds.size.height);
                let _ = entity.update(cx, |this, _| {
                    this.apply_pixel_size(w, h);
                });
            },
            |_, _, _, _| {},
        )
        .absolute()
        .inset_0();

        let scrolled_up = snap.display_offset > 0;

        div()
            .id(("gles-terminal-surface", self.id))
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key_down))
            .on_scroll(cx.listener(Self::on_scroll_wheel))
            .on_click(cx.listener(|this, _, window, cx| {
                this.focus_handle.focus(window, cx);
            }))
            .relative()
            .size_full()
            .bg(bg)
            .px_3()
            .py_2()
            .overflow_hidden()
            .font_family(self.font_family.clone())
            .text_size(px(self.font_size))
            .line_height(px(self.font_size * 1.38))
            .flex()
            .flex_col()
            .child(size_tracker)
            .children(snap.lines.into_iter().enumerate().map(|(row_idx, line)| {
                let is_cursor_row =
                    focused && !scrolled_up && row_idx == snap.cursor_row && !snap.exited;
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
            .when(scrolled_up, |d| {
                d.child(
                    div()
                        .id(("term-scroll-bottom", self.id))
                        .absolute()
                        .bottom(px(8.0))
                        .right(px(12.0))
                        .px_2()
                        .py_0p5()
                        .rounded(px(4.0))
                        .bg(to_hsla(p.rail))
                        .border_1()
                        .border_color(accent)
                        .text_size(px(11.0))
                        .text_color(accent)
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, _w, cx| {
                            if let Some(s) = &this.session {
                                s.scroll_to_bottom();
                            }
                            cx.notify();
                        }))
                        .child("回到底部"),
                )
            })
            .when(snap.exited, |d| {
                d.child(
                    div()
                        .mt_2()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .text_xs()
                        .text_color(muted)
                        .child(gles_icon(GlesIcon::Info, 13.0))
                        .child("终端进程已退出，点击工具栏重启按钮可重新启动。"),
                )
            })
            .into_any_element()
    }
}

fn prompt_directory(prompt: &str, shell: &str) -> Option<PathBuf> {
    let prefix = match shell {
        "powershell" | "pwsh" => prompt.strip_prefix("PS ")?,
        "cmd" => prompt,
        _ => return None,
    };
    let (path, _) = prefix.split_once('>')?;
    let path = PathBuf::from(path);
    (path.is_absolute()
        && !path.starts_with(r"\\")
        && !path
            .components()
            .any(|c| c == std::path::Component::ParentDir))
    .then_some(path)
}

#[cfg(windows)]
#[test]
fn local_shell_prompts() {
    assert_eq!(
        prompt_directory(r"PS D:\代码 1\src> echo", "powershell"),
        Some(PathBuf::from(r"D:\代码 1\src"))
    );
    assert_eq!(
        prompt_directory(r"C:\project>", "cmd"),
        Some(PathBuf::from(r"C:\project"))
    );
    assert_eq!(prompt_directory("hello>", "cmd"), None);
}
