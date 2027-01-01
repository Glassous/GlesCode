use std::io::{Read, Write};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;

use alacritty_terminal::event::{Event, EventListener};
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line};
use alacritty_terminal::term::Config as TermConfig;
use alacritty_terminal::term::cell::Flags as CellFlags;
use alacritty_terminal::term::Term;
use alacritty_terminal::vte::ansi::{Color as AnsiColor, NamedColor, Processor};
use anyhow::{Context, Result};
use parking_lot::Mutex;
use portable_pty::{CommandBuilder, MasterPty, PtySize, native_pty_system};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TerminalRgb {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

#[derive(Debug, Clone)]
pub struct TerminalSpan {
    pub text: String,
    pub fg: Option<TerminalRgb>,
    pub bg: Option<TerminalRgb>,
    pub bold: bool,
}

#[derive(Debug, Clone)]
pub struct TerminalLineSnapshot {
    pub spans: Vec<TerminalSpan>,
}

#[derive(Debug, Clone)]
pub struct TerminalSnapshot {
    pub cols: usize,
    pub rows: usize,
    pub cursor_row: usize,
    pub cursor_col: usize,
    pub lines: Vec<TerminalLineSnapshot>,
    pub exited: bool,
}

#[derive(Clone)]
struct PtyEventProxy {
    writer: Arc<Mutex<Box<dyn Write + Send>>>,
}

impl EventListener for PtyEventProxy {
    fn send_event(&self, event: Event) {
        if let Event::PtyWrite(text) = event {
            let mut w = self.writer.lock();
            let _ = w.write_all(text.as_bytes());
            let _ = w.flush();
        }
    }
}

struct TermDims {
    cols: usize,
    rows: usize,
}

impl Dimensions for TermDims {
    fn total_lines(&self) -> usize {
        self.rows
    }

    fn screen_lines(&self) -> usize {
        self.rows
    }

    fn columns(&self) -> usize {
        self.cols
    }
}

pub struct TerminalSession {
    term: Arc<Mutex<Term<PtyEventProxy>>>,
    writer: Arc<Mutex<Box<dyn Write + Send>>>,
    master: Mutex<Box<dyn MasterPty + Send>>,
    child: Mutex<Box<dyn portable_pty::Child + Send + Sync>>,
    exited: Arc<AtomicBool>,
    cols: Mutex<usize>,
    rows: Mutex<usize>,
}

impl TerminalSession {
    pub fn spawn(shell: &str, cwd: &Path, cols: u16, rows: u16) -> Result<Self> {
        let pty_system = native_pty_system();
        let size = PtySize {
            rows: rows.max(4),
            cols: cols.max(20),
            pixel_width: 0,
            pixel_height: 0,
        };
        let pair = pty_system
            .openpty(size)
            .context("创建 Windows ConPTY 会话失败")?;

        let mut cmd = CommandBuilder::new(shell);
        if shell.to_ascii_lowercase().contains("powershell") || shell.eq_ignore_ascii_case("pwsh") {
            cmd.arg("-NoLogo");
        }
        cmd.cwd(cwd);

        let child = pair
            .slave
            .spawn_command(cmd)
            .with_context(|| format!("启动终端 Shell 失败: {shell}"))?;
        drop(pair.slave);

        let mut reader = pair.master.try_clone_reader().context("获取 PTY 读取端失败")?;
        let writer = Arc::new(Mutex::new(
            pair.master.take_writer().context("获取 PTY 写入端失败")?,
        ));

        let dims = TermDims {
            cols: size.cols as usize,
            rows: size.rows as usize,
        };
        let proxy = PtyEventProxy {
            writer: Arc::clone(&writer),
        };
        let term = Arc::new(Mutex::new(Term::new(
            TermConfig::default(),
            &dims,
            proxy,
        )));
        let exited = Arc::new(AtomicBool::new(false));

        let term_bg = Arc::clone(&term);
        let exited_bg = Arc::clone(&exited);
        thread::spawn(move || {
            let mut processor: Processor = Processor::new();
            let mut buf = [0u8; 8192];
            loop {
                match reader.read(&mut buf) {
                    Ok(0) | Err(_) => {
                        exited_bg.store(true, Ordering::SeqCst);
                        break;
                    }
                    Ok(n) => {
                        let mut guard = term_bg.lock();
                        processor.advance(&mut *guard, &buf[..n]);
                    }
                }
            }
        });

        Ok(Self {
            term,
            writer,
            master: Mutex::new(pair.master),
            child: Mutex::new(child),
            exited,
            cols: Mutex::new(size.cols as usize),
            rows: Mutex::new(size.rows as usize),
        })
    }

    pub fn write_bytes(&self, data: &[u8]) -> Result<()> {
        let mut w = self.writer.lock();
        w.write_all(data)?;
        w.flush()?;
        Ok(())
    }

    pub fn write_str(&self, text: &str) -> Result<()> {
        self.write_bytes(text.as_bytes())
    }

    pub fn resize(&self, cols: u16, rows: u16) -> Result<()> {
        let cols = cols.max(20);
        let rows = rows.max(4);
        let mut cur_cols = self.cols.lock();
        let mut cur_rows = self.rows.lock();
        if *cur_cols == cols as usize && *cur_rows == rows as usize {
            return Ok(());
        }
        *cur_cols = cols as usize;
        *cur_rows = rows as usize;
        self.master.lock().resize(PtySize {
            rows,
            cols,
            pixel_width: 0,
            pixel_height: 0,
        })?;
        let dims = TermDims {
            cols: cols as usize,
            rows: rows as usize,
        };
        self.term.lock().resize(dims);
        Ok(())
    }

    pub fn is_exited(&self) -> bool {
        self.exited.load(Ordering::SeqCst)
    }

    pub fn snapshot(&self, dark_theme: bool) -> TerminalSnapshot {
        let guard = self.term.lock();
        let grid = guard.grid();
        let rows = grid.screen_lines();
        let cols = grid.columns();
        let cursor = grid.cursor.point;

        let mut lines = Vec::with_capacity(rows);
        for row_idx in 0..rows {
            let line = Line(row_idx as i32);
            let mut spans: Vec<TerminalSpan> = Vec::new();
            for col_idx in 0..cols {
                let cell = &grid[line][Column(col_idx)];
                if cell.flags.contains(CellFlags::WIDE_CHAR_SPACER) {
                    continue;
                }
                let ch = cell.c;
                let fg = map_ansi_color(cell.fg, dark_theme, true);
                let bg = map_ansi_color(cell.bg, dark_theme, false);
                let bold = cell.flags.contains(CellFlags::BOLD);
                if let Some(last) = spans.last_mut()
                    && last.fg == fg
                    && last.bg == bg
                    && last.bold == bold
                {
                    last.text.push(ch);
                } else {
                    let mut text = String::with_capacity(16);
                    text.push(ch);
                    spans.push(TerminalSpan {
                        text,
                        fg,
                        bg,
                        bold,
                    });
                }
            }
            // 修剪行尾默认空格以减少渲染开销。
            while let Some(last) = spans.last_mut() {
                if last.bg.is_none() {
                    let trimmed = last.text.trim_end_matches(' ');
                    if trimmed.is_empty() {
                        spans.pop();
                    } else {
                        last.text.truncate(trimmed.len());
                        break;
                    }
                } else {
                    break;
                }
            }
            lines.push(TerminalLineSnapshot { spans });
        }

        TerminalSnapshot {
            cols,
            rows,
            cursor_row: cursor.line.0.max(0) as usize,
            cursor_col: cursor.column.0,
            lines,
            exited: self.is_exited(),
        }
    }

    pub fn kill(&self) {
        let _ = self.child.lock().kill();
    }
}

impl Drop for TerminalSession {
    fn drop(&mut self) {
        self.kill();
    }
}

fn map_ansi_color(color: AnsiColor, dark: bool, is_fg: bool) -> Option<TerminalRgb> {
    match color {
        AnsiColor::Spec(rgb) => Some(TerminalRgb {
            r: rgb.r,
            g: rgb.g,
            b: rgb.b,
        }),
        AnsiColor::Named(named) => match named {
            NamedColor::Foreground | NamedColor::BrightForeground if is_fg => None,
            NamedColor::Background if !is_fg => None,
            NamedColor::Black => Some(rgb(if dark { 0x1D2129 } else { 0x233043 })),
            NamedColor::Red => Some(rgb(if dark { 0xF07167 } else { 0xC4362B })),
            NamedColor::Green => Some(rgb(if dark { 0x5BD1A0 } else { 0x1E824C })),
            NamedColor::Yellow => Some(rgb(if dark { 0xE8B968 } else { 0xB56E00 })),
            NamedColor::Blue => Some(rgb(if dark { 0x6AA9F5 } else { 0x1758A8 })),
            NamedColor::Magenta => Some(rgb(if dark { 0xC792EA } else { 0x8E44AD })),
            NamedColor::Cyan => Some(rgb(if dark { 0x71DFCD } else { 0x0E7C86 })),
            NamedColor::White => Some(rgb(if dark { 0xDFE6ED } else { 0x647080 })),
            NamedColor::BrightBlack => Some(rgb(0x647080)),
            NamedColor::BrightRed => Some(rgb(0xFF8A80)),
            NamedColor::BrightGreen => Some(rgb(0x71DFCD)),
            NamedColor::BrightYellow => Some(rgb(0xFFD166)),
            NamedColor::BrightBlue => Some(rgb(0x82B1FF)),
            NamedColor::BrightMagenta => Some(rgb(0xEA80FC)),
            NamedColor::BrightCyan => Some(rgb(0x84FFFF)),
            NamedColor::BrightWhite => Some(rgb(if dark { 0xFFFFFF } else { 0x15181E })),
            _ => None,
        },
        AnsiColor::Indexed(idx) => Some(indexed_256_color(idx)),
    }
}

fn rgb(hex: u32) -> TerminalRgb {
    TerminalRgb {
        r: ((hex >> 16) & 0xFF) as u8,
        g: ((hex >> 8) & 0xFF) as u8,
        b: (hex & 0xFF) as u8,
    }
}

fn indexed_256_color(idx: u8) -> TerminalRgb {
    match idx {
        0..=15 => {
            const BASE: [u32; 16] = [
                0x1D2129, 0xF07167, 0x5BD1A0, 0xE8B968, 0x6AA9F5, 0xC792EA, 0x71DFCD, 0xDFE6ED,
                0x647080, 0xFF8A80, 0x71DFCD, 0xFFD166, 0x82B1FF, 0xEA80FC, 0x84FFFF, 0xFFFFFF,
            ];
            rgb(BASE[idx as usize])
        }
        16..=231 => {
            let n = idx - 16;
            let r = (n / 36) % 6;
            let g = (n / 6) % 6;
            let b = n % 6;
            let map = |v: u8| if v == 0 { 0 } else { 55 + v * 40 };
            TerminalRgb {
                r: map(r),
                g: map(g),
                b: map(b),
            }
        }
        232..=255 => {
            let v = 8 + (idx - 232) * 10;
            TerminalRgb { r: v, g: v, b: v }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::time::{Duration, Instant};
    use tempfile::tempdir;

    #[test]
    fn spawns_conpty_and_executes_command_in_temp_dir() {
        let dir = tempdir().unwrap();
        let out_file = dir.path().join("pty-out.txt");
        let session = TerminalSession::spawn("powershell.exe", dir.path(), 100, 30).unwrap();

        // 等待 PowerShell 提示符在 ConPTY 中就绪再输入命令。
        let prompt_deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < prompt_deadline {
            let snap = session.snapshot(true);
            let screen: String = snap
                .lines
                .iter()
                .flat_map(|l| l.spans.iter().map(|s| s.text.as_str()))
                .collect();
            if screen.contains("PS ") || screen.contains('>') {
                break;
            }
            thread::sleep(Duration::from_millis(150));
        }

        session
            .write_str("Set-Content -Path pty-out.txt -Value 'GLES_PTY_OK'\r")
            .unwrap();

        let deadline = Instant::now() + Duration::from_secs(12);
        while Instant::now() < deadline {
            if let Ok(text) = fs::read_to_string(&out_file)
                && text.contains("GLES_PTY_OK")
            {
                let snap = session.snapshot(true);
                assert_eq!(snap.cols, 100);
                assert_eq!(snap.rows, 30);
                session.kill();
                return;
            }
            thread::sleep(Duration::from_millis(200));
        }
        session.kill();
        panic!("ConPTY terminal did not produce expected file within timeout");
    }
}
