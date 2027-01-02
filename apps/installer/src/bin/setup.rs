#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;

use gles_core::theme::GlesPalette;
use gles_installer_core::{
    Options, PayloadSource, Progress, System, default_install_dir, disk_free_bytes,
    has_running_processes, install_from_source, open_embedded_overlay,
    payload_uncompressed_size_from_source, validate_install_dir,
};
use glescode_installer::ui::{
    D2dCanvas, DipRect, EditThemeResources, PaintCtx, apply_dark_titlebar, centered_window_rect,
    current_hinstance, dip_to_px, enable_per_monitor_dpi, load_app_icon, pick_folder_dialog,
    px_to_dip, rgb_to_colorref, system_palette, to_wide, window_dpi,
};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, EndPaint, HDC, InvalidateRect, PAINTSTRUCT, SetBkColor, SetTextColor,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent, VK_ESCAPE, VK_RETURN,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CREATESTRUCTW, CW_USEDEFAULT, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW,
    EN_CHANGE, ES_AUTOHSCROLL, GWLP_USERDATA, GetClientRect, GetMessageW, GetWindowLongPtrW,
    GetWindowTextLengthW, GetWindowTextW, IDC_ARROW, IDC_HAND, LoadCursorW, MINMAXINFO, MSG,
    MoveWindow, PostMessageW, PostQuitMessage, RegisterClassW, SW_HIDE, SW_SHOW, SendMessageW,
    SetCursor, SetWindowLongPtrW, SetWindowTextW, ShowWindow, TranslateMessage, WINDOW_EX_STYLE,
    WM_APP, WM_CLOSE, WM_COMMAND, WM_CTLCOLOREDIT, WM_DESTROY, WM_DPICHANGED, WM_ERASEBKGND,
    WM_GETMINMAXINFO, WM_KEYDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_NCCREATE,
    WM_PAINT, WM_SETFONT, WM_SIZE, WNDCLASSW, WS_CHILD, WS_CLIPSIBLINGS, WS_OVERLAPPEDWINDOW,
    WS_TABSTOP,
};
use windows::core::{PCWSTR, w};

const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
const WM_APP_UPDATE: u32 = WM_APP + 1;
const WM_MOUSELEAVE: u32 = 0x02A3;
const ID_DIR_EDIT: u16 = 2001;

const RAIL_W: f32 = 224.0;
const FOOTER_H: f32 = 60.0;
const WIN_W_DIP: f32 = 860.0;
const WIN_H_DIP: f32 = 560.0;
const MIN_W_DIP: f32 = 780.0;
const MIN_H_DIP: f32 = 500.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HitId {
    Browse,
    OptPath,
    OptCtx,
    OptAssoc,
    OptDesk,
    ForceClose,
    LaunchToggle,
    Cancel,
    Back,
    Next,
}

#[derive(Clone, Default)]
struct SharedInstallState {
    percent: u8,
    step: String,
    detail: String,
    running: bool,
    done: bool,
    cancelled: bool,
    error: Option<String>,
    installed_dir: Option<String>,
}

struct SetupApp {
    hwnd: HWND,
    edit_hwnd: HWND,
    updating_edit: bool,
    canvas: D2dCanvas,
    edit_res: EditThemeResources,
    palette: GlesPalette,
    payload: Option<PayloadSource<'static>>,
    need_mb: u64,
    step: usize, // 0..=4
    opts: Options,
    dir_error: Option<String>,
    free_mb: u64,
    launch_after: bool,
    running_detected: bool,
    close_running_confirmed: bool,
    shared: Arc<Mutex<SharedInstallState>>,
    cancel_flag: Arc<AtomicBool>,
    hits: Vec<(HitId, DipRect)>,
    hovered: Option<HitId>,
    tracking_mouse: bool,
}

impl SetupApp {
    fn new(payload: Option<PayloadSource<'static>>) -> anyhow::Result<Self> {
        let palette = system_palette();
        let canvas = D2dCanvas::new()?;
        let edit_res = EditThemeResources::new(&palette, 96.0);

        let sys = System::default_system();
        let (existing_manifest, old_dir) = sys.existing_install();
        let default_dir =
            old_dir.unwrap_or_else(|| default_install_dir().to_string_lossy().to_string());
        let opts = existing_manifest
            .map(|m| {
                let mut o = m.options;
                o.dir = default_dir.clone();
                o
            })
            .unwrap_or_else(|| Options::defaults_for(default_dir));

        let need_mb = payload
            .as_ref()
            .and_then(|s| payload_uncompressed_size_from_source(s).ok())
            .map(|b| (b / (1024 * 1024)).max(1))
            .unwrap_or(1);
        let free_mb = disk_free_bytes(&PathBuf::from(&opts.dir))
            .map(|b| b / (1024 * 1024))
            .unwrap_or(0);

        Ok(Self {
            hwnd: HWND::default(),
            edit_hwnd: HWND::default(),
            updating_edit: false,
            canvas,
            edit_res,
            palette,
            payload,
            need_mb,
            step: 0,
            opts,
            dir_error: None,
            free_mb,
            launch_after: true,
            running_detected: false,
            close_running_confirmed: false,
            shared: Arc::new(Mutex::new(SharedInstallState::default())),
            cancel_flag: Arc::new(AtomicBool::new(false)),
            hits: Vec::new(),
            hovered: None,
            tracking_mouse: false,
        })
    }

    fn client_dip_size(&self) -> (f32, f32) {
        let mut rc = RECT::default();
        unsafe {
            let _ = GetClientRect(self.hwnd, &mut rc);
        }
        let dpi = window_dpi(self.hwnd);
        (
            px_to_dip((rc.right - rc.left).max(1), dpi),
            px_to_dip((rc.bottom - rc.top).max(1), dpi),
        )
    }

    fn edit_box_dip_rect(&self) -> DipRect {
        let (cw, _) = self.client_dip_size();
        let content_x = RAIL_W + 32.0;
        let content_w = (cw - RAIL_W - 64.0).max(200.0);
        let top_offset = if self.running_detected { 54.0 } else { 0.0 };
        DipRect::new(content_x, 114.0 + top_offset, content_w - 98.0, 34.0)
    }

    fn sync_edit_control(&mut self) {
        if self.edit_hwnd.0.is_null() {
            return;
        }
        let visible = self.step == 1;
        unsafe {
            if visible {
                let dpi = window_dpi(self.hwnd);
                let box_r = self.edit_box_dip_rect();
                let x = dip_to_px(box_r.x + 10.0, dpi);
                let y = dip_to_px(box_r.y + 8.0, dpi);
                let w = dip_to_px((box_r.w - 20.0).max(40.0), dpi);
                let h = dip_to_px(20.0, dpi);
                let _ = MoveWindow(self.edit_hwnd, x, y, w, h, true);
                let _ = ShowWindow(self.edit_hwnd, SW_SHOW);
            } else {
                let _ = ShowWindow(self.edit_hwnd, SW_HIDE);
            }
        }
    }

    fn set_edit_text(&mut self, text: &str) {
        if self.edit_hwnd.0.is_null() {
            return;
        }
        self.updating_edit = true;
        let wide = to_wide(text);
        unsafe {
            let _ = SetWindowTextW(self.edit_hwnd, PCWSTR(wide.as_ptr()));
        }
        self.updating_edit = false;
    }

    fn on_edit_changed(&mut self) {
        if self.updating_edit || self.edit_hwnd.0.is_null() {
            return;
        }
        let len = unsafe { GetWindowTextLengthW(self.edit_hwnd) };
        let mut buf = vec![0u16; (len.max(0) as usize) + 1];
        let got = unsafe { GetWindowTextW(self.edit_hwnd, &mut buf) } as usize;
        let val = String::from_utf16_lossy(&buf[..got]);
        self.opts.dir = val;
        self.dir_error = validate_install_dir(&System::default_system(), &self.opts.dir)
            .err()
            .map(|e| e.to_string());
        self.free_mb = disk_free_bytes(&PathBuf::from(&self.opts.dir))
            .map(|b| b / (1024 * 1024))
            .unwrap_or(0);
        self.invalidate();
    }

    fn invalidate(&self) {
        unsafe {
            let _ = InvalidateRect(Some(self.hwnd), None, false);
        }
    }

    fn start_install(&mut self) {
        if let Err(err) = validate_install_dir(&System::default_system(), &self.opts.dir) {
            self.dir_error = Some(err.to_string());
            self.step = 1;
            self.sync_edit_control();
            self.invalidate();
            return;
        }
        if has_running_processes(&PathBuf::from(&self.opts.dir)) && !self.close_running_confirmed {
            self.running_detected = true;
            self.sync_edit_control();
            self.invalidate();
            return;
        }
        self.running_detected = false;
        self.step = 3;
        self.sync_edit_control();
        self.cancel_flag.store(false, Ordering::SeqCst);
        {
            let mut st = self.shared.lock().unwrap();
            *st = SharedInstallState {
                percent: 1,
                step: "准备安装".into(),
                detail: "正在初始化安装流程".into(),
                running: true,
                ..Default::default()
            };
        }
        self.invalidate();

        let opts = self.opts.clone();
        let shared = Arc::clone(&self.shared);
        let cancel = Arc::clone(&self.cancel_flag);
        let close_running = self.close_running_confirmed;
        let payload = self.payload.clone().unwrap_or(PayloadSource::Bytes(&[]));
        let hwnd_raw = self.hwnd.0 as isize;

        thread::spawn(move || {
            let sys = System::default_system();
            let res = install_from_source(
                &sys,
                opts,
                APP_VERSION,
                &payload,
                close_running,
                Some(&cancel),
                |p: Progress| {
                    if let Ok(mut st) = shared.lock() {
                        st.percent = p.percent;
                        st.step = p.step;
                        st.detail = p.detail;
                    }
                    unsafe {
                        let _ = PostMessageW(
                            Some(HWND(hwnd_raw as *mut _)),
                            WM_APP_UPDATE,
                            WPARAM(0),
                            LPARAM(0),
                        );
                    }
                },
            );
            if let Ok(mut st) = shared.lock() {
                st.running = false;
                match res {
                    Ok(m) => {
                        st.percent = 100;
                        st.done = true;
                        st.installed_dir = Some(m.install_dir);
                    }
                    Err(err) => {
                        let msg = err.to_string();
                        if msg.contains("已取消") {
                            st.cancelled = true;
                        }
                        st.error = Some(msg);
                    }
                }
            }
            unsafe {
                let _ = PostMessageW(
                    Some(HWND(hwnd_raw as *mut _)),
                    WM_APP_UPDATE,
                    WPARAM(1),
                    LPARAM(0),
                );
            }
        });
    }

    fn handle_click(&mut self, id: HitId) {
        match id {
            HitId::Browse => {
                let cur = PathBuf::from(&self.opts.dir);
                if let Some(chosen) =
                    pick_folder_dialog(self.hwnd, "GlesCode · 选择安装位置", Some(&cur))
                {
                    let s = gles_core::normalize_display_path(&chosen);
                    self.opts.dir = s.clone();
                    self.set_edit_text(&s);
                    self.dir_error =
                        validate_install_dir(&System::default_system(), &self.opts.dir)
                            .err()
                            .map(|e| e.to_string());
                    self.free_mb = disk_free_bytes(&PathBuf::from(&self.opts.dir))
                        .map(|b| b / (1024 * 1024))
                        .unwrap_or(0);
                    self.invalidate();
                }
            }
            HitId::OptPath => {
                self.opts.add_to_path = !self.opts.add_to_path;
                self.invalidate();
            }
            HitId::OptCtx => {
                self.opts.context_menu = !self.opts.context_menu;
                self.invalidate();
            }
            HitId::OptAssoc => {
                self.opts.file_assoc = !self.opts.file_assoc;
                self.invalidate();
            }
            HitId::OptDesk => {
                self.opts.desktop_shortcut = !self.opts.desktop_shortcut;
                self.invalidate();
            }
            HitId::ForceClose => {
                self.close_running_confirmed = true;
                self.start_install();
            }
            HitId::LaunchToggle => {
                self.launch_after = !self.launch_after;
                self.invalidate();
            }
            HitId::Cancel => {
                let running = self.shared.lock().unwrap().running;
                if running {
                    self.cancel_flag.store(true, Ordering::SeqCst);
                } else {
                    unsafe {
                        let _ = DestroyWindow(self.hwnd);
                    }
                }
            }
            HitId::Back => {
                self.step = self.step.saturating_sub(1);
                self.sync_edit_control();
                self.invalidate();
            }
            HitId::Next => self.advance(),
        }
    }

    fn advance(&mut self) {
        match self.step {
            0 => {
                self.step = 1;
                self.sync_edit_control();
                self.invalidate();
            }
            1 => {
                match validate_install_dir(&System::default_system(), &self.opts.dir) {
                    Ok(()) => {
                        self.dir_error = None;
                        self.step = 2;
                    }
                    Err(err) => self.dir_error = Some(err.to_string()),
                }
                self.sync_edit_control();
                self.invalidate();
            }
            2 => self.start_install(),
            3 => {
                let running = self.shared.lock().unwrap().running;
                if !running {
                    self.step = 1;
                    self.sync_edit_control();
                    self.invalidate();
                }
            }
            4 => {
                if self.launch_after {
                    let dir = self
                        .shared
                        .lock()
                        .unwrap()
                        .installed_dir
                        .clone()
                        .unwrap_or_else(|| self.opts.dir.clone());
                    let _ = Command::new(PathBuf::from(dir).join("GlesCode.exe")).spawn();
                }
                unsafe {
                    let _ = DestroyWindow(self.hwnd);
                }
            }
            _ => {}
        }
    }

    fn paint(&mut self) {
        let (cw, ch) = self.client_dip_size();
        let st = self.shared.lock().unwrap().clone();
        let p = self.palette.clone();
        let step = self.step;
        let hovered = self.hovered;
        let has_payload = self.payload.is_some();
        let running_detected = self.running_detected;
        let opts = self.opts.clone();
        let dir_error = self.dir_error.clone();
        let free_mb = self.free_mb;
        let need_mb = self.need_mb;
        let launch_after = self.launch_after;
        let edit_box = self.edit_box_dip_rect();

        let mut hits = Vec::with_capacity(12);

        self.canvas.paint(self.hwnd, p.paper, |ctx| {
            // 左侧步骤栏
            ctx.fill_rect(DipRect::new(0.0, 0.0, RAIL_W, ch), p.rail, 1.0);
            ctx.draw_line(RAIL_W, 0.0, RAIL_W, ch, 1.0, p.line);

            ctx.draw_brand_badge(24.0, 24.0, 32.0, &p);
            ctx.draw_text(
                DipRect::new(66.0, 25.0, 140.0, 28.0),
                "GlesCode",
                &ctx.styles.title_18_bold,
                p.text,
            );
            ctx.draw_text(
                DipRect::new(24.0, 62.0, 180.0, 20.0),
                &format!("版本 {APP_VERSION} · 纯 Rust"),
                &ctx.styles.small_12,
                p.text_muted,
            );

            let steps = ["欢迎", "安装位置", "集成选项", "安装进度", "完成"];
            for (i, label) in steps.iter().enumerate() {
                let y = 108.0 + (i as f32) * 40.0;
                let active = i == step;
                let done = i < step;
                let cx = 36.0;
                let cy = y + 12.0;
                if done {
                    ctx.fill_circle(cx, cy, 12.0, p.accent);
                    ctx.draw_checkmark(cx, cy, 12.0, p.accent_text);
                } else {
                    ctx.fill_circle(cx, cy, 12.0, p.paper);
                    ctx.stroke_circle(cx, cy, 11.5, 1.2, if active { p.accent } else { p.line });
                    ctx.draw_text(
                        DipRect::new(cx - 12.0, cy - 12.0, 24.0, 24.0),
                        &(i + 1).to_string(),
                        &ctx.styles.small_12_center,
                        if active { p.accent } else { p.text_muted },
                    );
                }
                ctx.draw_text(
                    DipRect::new(58.0, y, 140.0, 24.0),
                    label,
                    if active {
                        &ctx.styles.small_12_semi
                    } else {
                        &ctx.styles.small_12
                    },
                    if active { p.text } else { p.text_muted },
                );
            }

            ctx.draw_text(
                DipRect::new(24.0, ch - 34.0, 184.0, 20.0),
                "当前用户安装 · 免管理员权限",
                &ctx.styles.tiny_11,
                p.text_muted,
            );

            // 右侧主内容区
            let cx = RAIL_W + 32.0;
            let cw_inner = (cw - RAIL_W - 64.0).max(200.0);
            let mut cy = 32.0;

            if running_detected {
                let banner = DipRect::new(cx, cy, cw_inner, 42.0);
                ctx.fill_rounded_rect(banner, 8.0, p.danger, 0.12);
                ctx.stroke_rounded_rect(banner, 8.0, 1.0, p.danger, 1.0);
                ctx.draw_text(
                    DipRect::new(cx + 12.0, cy + 12.0, cw_inner - 116.0, 20.0),
                    "检测到 GlesCode 正在运行，继续安装将自动关闭它。",
                    &ctx.styles.small_12,
                    p.text,
                );
                let btn = DipRect::new(cx + cw_inner - 96.0, cy + 7.0, 86.0, 28.0);
                ctx.draw_button(
                    btn,
                    "关闭并继续",
                    false,
                    hovered == Some(HitId::ForceClose),
                    true,
                    &p,
                );
                hits.push((HitId::ForceClose, btn));
                cy += 54.0;
            }

            match step {
                0 => {
                    ctx.draw_text(
                        DipRect::new(cx, cy, cw_inner, 34.0),
                        "欢迎使用 GlesCode 安装向导",
                        &ctx.styles.title_22_bold,
                        p.text,
                    );
                    ctx.draw_text(
                        DipRect::new(cx, cy + 40.0, cw_inner, 24.0),
                        "100% 纯 Rust 原生 GPU 加速的 Windows 轻量代码编辑器",
                        &ctx.styles.body_13,
                        p.text_muted,
                    );
                    let card = DipRect::new(cx, cy + 82.0, cw_inner, 168.0);
                    ctx.fill_rounded_rect(card, 8.0, p.rail, 1.0);
                    ctx.stroke_rounded_rect(card, 8.0, 1.0, p.line, 1.0);
                    let bullets = [
                        "• 零 WebView、零 Electron、零 Node.js，秒级启动且极低内存占用",
                        "• 内置 20+ 语言语法高亮、全局搜索、Git 暂存提交、并排 Diff 与 ConPTY 终端",
                        "• 支持多语言原生 LSP 接入、零依赖本地词语补全与 Zed WASM 扩展生态",
                        "• 极速 Zstd 固实释放，安装到当前用户目录，无需管理员权限",
                    ];
                    for (idx, line) in bullets.iter().enumerate() {
                        ctx.draw_text(
                            DipRect::new(cx + 16.0, cy + 100.0 + idx as f32 * 34.0, cw_inner - 32.0, 26.0),
                            line,
                            &ctx.styles.small_12,
                            p.text,
                        );
                    }
                }
                1 => {
                    ctx.draw_text(
                        DipRect::new(cx, cy, cw_inner, 34.0),
                        "选择安装位置",
                        &ctx.styles.title_22_bold,
                        p.text,
                    );
                    ctx.draw_text(
                        DipRect::new(cx, cy + 40.0, cw_inner, 24.0),
                        "请选择空目录，或现有 GlesCode 安装目录执行覆盖升级。",
                        &ctx.styles.body_13,
                        p.text_muted,
                    );
                    // 输入框外边框（内部嵌入原生 Win32 EDIT 控件）
                    ctx.fill_rounded_rect(edit_box, 6.0, p.paper, 1.0);
                    ctx.stroke_rounded_rect(
                        edit_box,
                        6.0,
                        1.0,
                        if dir_error.is_some() { p.danger } else { p.line },
                        1.0,
                    );
                    let browse_btn = DipRect::new(edit_box.x + edit_box.w + 10.0, edit_box.y, 88.0, edit_box.h);
                    ctx.draw_button(
                        browse_btn,
                        "浏览...",
                        false,
                        hovered == Some(HitId::Browse),
                        false,
                        &p,
                    );
                    hits.push((HitId::Browse, browse_btn));

                    ctx.draw_text(
                        DipRect::new(cx, edit_box.y + 46.0, cw_inner, 22.0),
                        &format!("所需空间：约 {need_mb} MB · 目标磁盘可用：{free_mb} MB"),
                        &ctx.styles.small_12,
                        p.text_muted,
                    );
                    if let Some(err) = &dir_error {
                        ctx.draw_text(
                            DipRect::new(cx, edit_box.y + 72.0, cw_inner, 44.0),
                            err,
                            &ctx.styles.small_12,
                            p.danger,
                        );
                    }
                }
                2 => {
                    ctx.draw_text(
                        DipRect::new(cx, cy, cw_inner, 34.0),
                        "选择系统集成选项",
                        &ctx.styles.title_22_bold,
                        p.text,
                    );
                    ctx.draw_text(
                        DipRect::new(cx, cy + 38.0, cw_inner, 22.0),
                        "所有写入均位于当前用户 (HKCU) 范围，卸载时可完整清理。",
                        &ctx.styles.small_12,
                        p.text_muted,
                    );
                    let rows = [
                        (
                            HitId::OptPath,
                            opts.add_to_path,
                            "添加到用户 PATH 环境变量",
                            "安装后可在终端直接运行 GlesCode 命令",
                        ),
                        (
                            HitId::OptCtx,
                            opts.context_menu,
                            "添加右键菜单“使用 GlesCode 打开”",
                            "在文件夹或空白处右键即可快速打开",
                        ),
                        (
                            HitId::OptAssoc,
                            opts.file_assoc,
                            "注册常见代码文件到“打开方式”",
                            "加入 34 种常见代码文件打开方式，不修改默认关联",
                        ),
                        (
                            HitId::OptDesk,
                            opts.desktop_shortcut,
                            "创建桌面快捷方式",
                            "同时始终创建开始菜单快捷方式与卸载入口",
                        ),
                    ];
                    for (idx, (id, checked, title, desc)) in rows.iter().enumerate() {
                        let card = DipRect::new(cx, cy + 74.0 + idx as f32 * 68.0, cw_inner, 58.0);
                        draw_option_card(ctx, card, *checked, hovered == Some(*id), title, desc, &p);
                        hits.push((*id, card));
                    }
                }
                3 => {
                    ctx.draw_text(
                        DipRect::new(cx, cy, cw_inner, 34.0),
                        if st.error.is_some() {
                            "安装未完成"
                        } else {
                            "正在安装 GlesCode"
                        },
                        &ctx.styles.title_22_bold,
                        p.text,
                    );
                    ctx.draw_text(
                        DipRect::new(cx, cy + 48.0, cw_inner, 22.0),
                        &format!("{} ({}%)", st.step, st.percent),
                        &ctx.styles.small_12,
                        p.text_muted,
                    );
                    ctx.draw_progress_bar(DipRect::new(cx, cy + 80.0, cw_inner, 10.0), st.percent, &p);
                    ctx.draw_text(
                        DipRect::new(cx, cy + 104.0, cw_inner, 22.0),
                        &st.detail,
                        &ctx.styles.small_12,
                        p.text_muted,
                    );
                    if let Some(err) = &st.error {
                        ctx.draw_text(
                            DipRect::new(cx, cy + 136.0, cw_inner, 96.0),
                            err,
                            &ctx.styles.small_12,
                            p.danger,
                        );
                    }
                }
                _ => {
                    ctx.draw_text(
                        DipRect::new(cx, cy, cw_inner, 34.0),
                        "安装完成",
                        &ctx.styles.title_22_bold,
                        p.text,
                    );
                    let installed = st.installed_dir.as_deref().unwrap_or(&opts.dir);
                    ctx.draw_text(
                        DipRect::new(cx, cy + 44.0, cw_inner, 44.0),
                        &format!("GlesCode 已成功安装到：{installed}"),
                        &ctx.styles.body_13,
                        p.text_muted,
                    );
                    let card = DipRect::new(cx, cy + 104.0, cw_inner, 48.0);
                    let bg = if hovered == Some(HitId::LaunchToggle) {
                        p.surface_hover
                    } else {
                        p.rail
                    };
                    ctx.fill_rounded_rect(card, 8.0, bg, 1.0);
                    ctx.stroke_rounded_rect(card, 8.0, 1.0, p.line, 1.0);
                    ctx.draw_checkbox(card.x + 14.0, card.y + 15.0, 18.0, launch_after, &p);
                    ctx.draw_text(
                        DipRect::new(card.x + 42.0, card.y + 14.0, card.w - 56.0, 22.0),
                        "立即启动 GlesCode",
                        &ctx.styles.body_13,
                        p.text,
                    );
                    hits.push((HitId::LaunchToggle, card));
                }
            }

            // 底部按钮栏
            let footer_y = ch - FOOTER_H;
            ctx.fill_rect(DipRect::new(RAIL_W + 1.0, footer_y, cw - RAIL_W - 1.0, FOOTER_H), p.rail, 1.0);
            ctx.draw_line(RAIL_W, footer_y, cw, footer_y, 1.0, p.line);

            ctx.draw_text(
                DipRect::new(RAIL_W + 24.0, footer_y + 21.0, 240.0, 20.0),
                if !has_payload {
                    "开发构建（未附加安装包负载）"
                } else {
                    "无需管理员权限"
                },
                &ctx.styles.small_12,
                p.text_muted,
            );

            let btn_y = footer_y + 14.0;
            let btn_h = 32.0;
            let mut right_x = cw - 24.0;

            let show_next = step != 3 || !st.running;
            if show_next {
                let next_w = 96.0;
                right_x -= next_w;
                let r = DipRect::new(right_x, btn_y, next_w, btn_h);
                let label = match step {
                    0 | 1 => "下一步",
                    2 => "开始安装",
                    3 => "返回重试",
                    _ => "完成",
                };
                ctx.draw_button(r, label, true, hovered == Some(HitId::Next), false, &p);
                hits.push((HitId::Next, r));
                right_x -= 10.0;
            }

            if step == 1 || step == 2 {
                let back_w = 84.0;
                right_x -= back_w;
                let r = DipRect::new(right_x, btn_y, back_w, btn_h);
                ctx.draw_button(r, "上一步", false, hovered == Some(HitId::Back), false, &p);
                hits.push((HitId::Back, r));
                right_x -= 10.0;
            }

            if step < 4 {
                let cancel_w = 78.0;
                right_x -= cancel_w;
                let r = DipRect::new(right_x, btn_y, cancel_w, btn_h);
                ctx.draw_button(r, "取消", false, hovered == Some(HitId::Cancel), false, &p);
                hits.push((HitId::Cancel, r));
            }
        });

        self.hits = hits;
    }

    fn hit_test(&self, px_x: i32, px_y: i32) -> Option<HitId> {
        let dpi = window_dpi(self.hwnd);
        let x = px_to_dip(px_x, dpi);
        let y = px_to_dip(px_y, dpi);
        self.hits
            .iter()
            .rev()
            .find(|(_, r)| r.contains(x, y))
            .map(|(id, _)| *id)
    }
}

fn draw_option_card(
    ctx: &PaintCtx<'_>,
    card: DipRect,
    checked: bool,
    hovered: bool,
    title: &str,
    desc: &str,
    p: &GlesPalette,
) {
    ctx.fill_rounded_rect(
        card,
        8.0,
        if hovered { p.surface_hover } else { p.rail },
        1.0,
    );
    ctx.stroke_rounded_rect(
        card,
        8.0,
        1.0,
        if hovered { p.accent } else { p.line },
        if hovered { 0.55 } else { 1.0 },
    );
    ctx.draw_checkbox(card.x + 14.0, card.y + 19.0, 18.0, checked, p);
    ctx.draw_text(
        DipRect::new(card.x + 44.0, card.y + 10.0, card.w - 58.0, 20.0),
        title,
        &ctx.styles.body_13_semi,
        p.text,
    );
    ctx.draw_text(
        DipRect::new(card.x + 44.0, card.y + 32.0, card.w - 58.0, 18.0),
        desc,
        &ctx.styles.tiny_11,
        p.text_muted,
    );
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_NCCREATE {
        let cs = unsafe { &*(lparam.0 as *const CREATESTRUCTW) };
        unsafe {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, cs.lpCreateParams as isize);
            return DefWindowProcW(hwnd, msg, wparam, lparam);
        }
    }

    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut SetupApp;
    if ptr.is_null() {
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    }
    let app = unsafe { &mut *ptr };

    match msg {
        WM_ERASEBKGND => LRESULT(1),
        WM_GETMINMAXINFO => {
            let mmi = unsafe { &mut *(lparam.0 as *mut MINMAXINFO) };
            let dpi = window_dpi(hwnd);
            mmi.ptMinTrackSize.x = dip_to_px(MIN_W_DIP, dpi);
            mmi.ptMinTrackSize.y = dip_to_px(MIN_H_DIP, dpi);
            LRESULT(0)
        }
        WM_SIZE => {
            let w = (lparam.0 & 0xFFFF) as u32;
            let h = ((lparam.0 >> 16) & 0xFFFF) as u32;
            app.canvas.resize(hwnd, w, h);
            app.sync_edit_control();
            app.invalidate();
            LRESULT(0)
        }
        WM_DPICHANGED => {
            let dpi = (wparam.0 & 0xFFFF) as f32;
            app.edit_res.update_dpi(dpi);
            if !app.edit_hwnd.0.is_null() {
                unsafe {
                    SendMessageW(
                        app.edit_hwnd,
                        WM_SETFONT,
                        Some(WPARAM(app.edit_res.font.0 as usize)),
                        Some(LPARAM(1)),
                    );
                }
            }
            let suggested = unsafe { &*(lparam.0 as *const RECT) };
            unsafe {
                let _ = MoveWindow(
                    hwnd,
                    suggested.left,
                    suggested.top,
                    suggested.right - suggested.left,
                    suggested.bottom - suggested.top,
                    true,
                );
            }
            app.sync_edit_control();
            app.invalidate();
            LRESULT(0)
        }
        WM_CTLCOLOREDIT => {
            let hdc = HDC(wparam.0 as *mut _);
            unsafe {
                SetTextColor(hdc, rgb_to_colorref(app.palette.text));
                SetBkColor(hdc, rgb_to_colorref(app.palette.paper));
            }
            LRESULT(app.edit_res.bg_brush.0 as isize)
        }
        WM_COMMAND => {
            let ctrl_id = (wparam.0 & 0xFFFF) as u16;
            let notif = ((wparam.0 >> 16) & 0xFFFF) as u32;
            if ctrl_id == ID_DIR_EDIT && notif == EN_CHANGE {
                app.on_edit_changed();
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            if !app.tracking_mouse {
                let mut tme = TRACKMOUSEEVENT {
                    cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                unsafe {
                    let _ = TrackMouseEvent(&mut tme);
                }
                app.tracking_mouse = true;
            }
            let x = (lparam.0 & 0xFFFF) as i16 as i32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            let next = app.hit_test(x, y);
            unsafe {
                let cur = LoadCursorW(None, if next.is_some() { IDC_HAND } else { IDC_ARROW });
                if let Ok(c) = cur {
                    SetCursor(Some(c));
                }
            }
            if next != app.hovered {
                app.hovered = next;
                app.invalidate();
            }
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            app.tracking_mouse = false;
            if app.hovered.is_some() {
                app.hovered = None;
                app.invalidate();
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let x = (lparam.0 & 0xFFFF) as i16 as i32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            if let Some(hit) = app.hit_test(x, y) {
                app.handle_click(hit);
            }
            LRESULT(0)
        }
        WM_KEYDOWN => {
            let vk = wparam.0 as u16;
            if vk == VK_RETURN.0 {
                app.advance();
            } else if vk == VK_ESCAPE.0 {
                app.handle_click(HitId::Cancel);
            }
            LRESULT(0)
        }
        WM_APP_UPDATE => {
            let done = app.shared.lock().unwrap().done;
            if done && app.step == 3 {
                app.step = 4;
                app.sync_edit_control();
            }
            app.invalidate();
            LRESULT(0)
        }
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            unsafe {
                let _ = BeginPaint(hwnd, &mut ps);
            }
            app.paint();
            unsafe {
                let _ = EndPaint(hwnd, &ps);
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            let running = app.shared.lock().unwrap().running;
            if running {
                app.cancel_flag.store(true, Ordering::SeqCst);
                LRESULT(0)
            } else {
                unsafe {
                    let _ = DestroyWindow(hwnd);
                }
                LRESULT(0)
            }
        }
        WM_DESTROY => {
            unsafe {
                PostQuitMessage(0);
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

fn parse_args() -> (bool, Option<String>) {
    let mut silent = false;
    let mut dir = None;
    for a in std::env::args().skip(1) {
        let lower = a.to_ascii_lowercase();
        if lower == "/s" || lower == "/silent" {
            silent = true;
        } else if lower.starts_with("/d=") || lower.starts_with("-d=") {
            dir = Some(a[3..].trim().trim_matches('"').to_string());
        }
    }
    (silent, dir)
}

fn resolve_silent_options(sys: &System, dir_arg: Option<String>) -> Options {
    let (existing_manifest, old_dir) = sys.existing_install();
    let dir = dir_arg
        .or(old_dir)
        .unwrap_or_else(|| default_install_dir().to_string_lossy().to_string());
    if let Some(m) = existing_manifest {
        let mut kept = m.options;
        kept.dir = dir;
        kept
    } else {
        Options::defaults_for(dir)
    }
}

fn main() {
    let (silent, dir_arg) = parse_args();
    let exe_path = std::env::current_exe().unwrap_or_default();
    let payload = open_embedded_overlay(&exe_path).ok().flatten();

    if silent {
        let sys = System::default_system();
        let opts = resolve_silent_options(&sys, dir_arg);
        let src = payload.unwrap_or(PayloadSource::Bytes(&[]));
        if let Err(err) = install_from_source(&sys, opts, APP_VERSION, &src, true, None, |_| {}) {
            eprintln!("{err}");
            std::process::exit(1);
        }
        std::process::exit(0);
    }

    enable_per_monitor_dpi();
    let Ok(mut app) = SetupApp::new(payload) else {
        std::process::exit(1);
    };

    let hinst = current_hinstance();
    let icon = load_app_icon(hinst);
    let class_name = w!("GlesCodeSetupWindow");
    let wc = WNDCLASSW {
        lpfnWndProc: Some(wnd_proc),
        hInstance: hinst,
        hIcon: icon,
        hCursor: unsafe { LoadCursorW(None, IDC_ARROW).unwrap_or_default() },
        lpszClassName: class_name,
        ..Default::default()
    };
    unsafe {
        RegisterClassW(&wc);
    }

    let init_w = WIN_W_DIP as i32;
    let init_h = WIN_H_DIP as i32;
    let (x, y) = centered_window_rect(init_w, init_h);
    let app_ptr = &mut app as *mut SetupApp;

    let hwnd = match unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            class_name,
            w!("GlesCode 安装向导"),
            WS_OVERLAPPEDWINDOW,
            x,
            y,
            init_w,
            init_h,
            None,
            None,
            Some(hinst),
            Some(app_ptr as *const _),
        )
    } {
        Ok(h) => h,
        Err(_) => std::process::exit(1),
    };
    app.hwnd = hwnd;

    // 按实际窗口所在显示器 DPI 重新精确缩放并居中
    let dpi = window_dpi(hwnd);
    let scaled_w = dip_to_px(WIN_W_DIP, dpi);
    let scaled_h = dip_to_px(WIN_H_DIP, dpi);
    let (cx, cy) = centered_window_rect(scaled_w, scaled_h);
    app.edit_res.update_dpi(dpi);
    apply_dark_titlebar(hwnd, app.palette.is_dark);

    let edit_text = to_wide(&app.opts.dir);
    if let Ok(edit) = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("EDIT"),
            PCWSTR(edit_text.as_ptr()),
            WS_CHILD | WS_TABSTOP | WS_CLIPSIBLINGS | windows::Win32::UI::WindowsAndMessaging::WINDOW_STYLE(ES_AUTOHSCROLL as u32),
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            200,
            24,
            Some(hwnd),
            Some(windows::Win32::UI::WindowsAndMessaging::HMENU(
                std::ptr::without_provenance_mut(ID_DIR_EDIT as usize),
            )),
            Some(hinst),
            None,
        )
    } {
        app.edit_hwnd = edit;
        unsafe {
            SendMessageW(
                edit,
                WM_SETFONT,
                Some(WPARAM(app.edit_res.font.0 as usize)),
                Some(LPARAM(1)),
            );
        }
    }

    unsafe {
        let _ = MoveWindow(hwnd, cx, cy, scaled_w, scaled_h, false);
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = InvalidateRect(Some(hwnd), None, false);
    }

    let mut msg = MSG::default();
    unsafe {
        while GetMessageW(&mut msg, None, 0, 0).into() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}
