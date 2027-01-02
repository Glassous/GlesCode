#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::thread;

use gles_core::theme::GlesPalette;
use gles_installer_core::{
    Progress, System, UninstallOptions, schedule_self_delete, uninstall,
};
use glescode_installer::ui::{
    D2dCanvas, DipRect, apply_dark_titlebar, centered_window_rect, current_hinstance, dip_to_px,
    enable_per_monitor_dpi, load_app_icon, px_to_dip, system_palette, window_dpi,
};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{BeginPaint, EndPaint, InvalidateRect, PAINTSTRUCT};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent, VK_ESCAPE, VK_RETURN,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CREATESTRUCTW, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GWLP_USERDATA,
    GetClientRect, GetMessageW, GetWindowLongPtrW, IDC_ARROW, IDC_HAND, LoadCursorW, MINMAXINFO,
    MSG, MoveWindow, PostMessageW, PostQuitMessage, RegisterClassW, SW_SHOW, SetCursor,
    SetWindowLongPtrW, ShowWindow, TranslateMessage, WINDOW_EX_STYLE, WM_APP, WM_CLOSE,
    WM_DESTROY, WM_DPICHANGED, WM_ERASEBKGND, WM_GETMINMAXINFO, WM_KEYDOWN, WM_LBUTTONUP,
    WM_MOUSEMOVE, WM_NCCREATE, WM_PAINT, WM_SIZE, WNDCLASSW, WS_OVERLAPPEDWINDOW,
};
use windows::core::w;

const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
const WM_APP_UPDATE: u32 = WM_APP + 2;
const WM_MOUSELEAVE: u32 = 0x02A3;

const HEADER_H: f32 = 76.0;
const FOOTER_H: f32 = 58.0;
const WIN_W_DIP: f32 = 580.0;
const WIN_H_DIP: f32 = 430.0;
const MIN_W_DIP: f32 = 500.0;
const MIN_H_DIP: f32 = 380.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HitId {
    DeleteData,
    Cancel,
    Action,
}

#[derive(Clone, Default)]
struct SharedUninstallState {
    percent: u8,
    step: String,
    detail: String,
    running: bool,
    done: bool,
    error: Option<String>,
    removed_dir: Option<PathBuf>,
}

struct UninstallApp {
    hwnd: HWND,
    canvas: D2dCanvas,
    palette: GlesPalette,
    fallback_dir: PathBuf,
    install_dir_display: String,
    delete_user_data: bool,
    shared: Arc<Mutex<SharedUninstallState>>,
    self_delete_scheduled: bool,
    hits: Vec<(HitId, DipRect)>,
    hovered: Option<HitId>,
    tracking_mouse: bool,
}

impl UninstallApp {
    fn new(fallback_dir: PathBuf) -> anyhow::Result<Self> {
        let palette = system_palette();
        let canvas = D2dCanvas::new()?;
        let sys = System::default_system();
        let (_, existing_dir) = sys.existing_install();
        let install_dir_display =
            existing_dir.unwrap_or_else(|| fallback_dir.to_string_lossy().to_string());

        Ok(Self {
            hwnd: HWND::default(),
            canvas,
            palette,
            fallback_dir,
            install_dir_display,
            delete_user_data: false,
            shared: Arc::new(Mutex::new(SharedUninstallState::default())),
            self_delete_scheduled: false,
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

    fn invalidate(&self) {
        unsafe {
            let _ = InvalidateRect(Some(self.hwnd), None, false);
        }
    }

    fn start(&mut self) {
        {
            let mut st = self.shared.lock().unwrap();
            if st.running || st.done {
                return;
            }
            st.running = true;
            st.percent = 2;
            st.step = "正在准备卸载...".into();
            st.detail = String::new();
            st.error = None;
        }
        self.invalidate();

        let fallback = self.fallback_dir.clone();
        let delete_data = self.delete_user_data;
        let shared = Arc::clone(&self.shared);
        let hwnd_raw = self.hwnd.0 as isize;

        thread::spawn(move || {
            let sys = System::default_system();
            let res = uninstall(
                &sys,
                Some(&fallback),
                UninstallOptions {
                    delete_user_data: delete_data,
                },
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
                    Ok(dir) => {
                        st.percent = 100;
                        st.done = true;
                        st.removed_dir = Some(dir);
                    }
                    Err(err) => {
                        st.error = Some(err.to_string());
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

    fn finish_and_quit(&mut self) {
        let st = self.shared.lock().unwrap().clone();
        if st.done && !self.self_delete_scheduled {
            self.self_delete_scheduled = true;
            if let Some(dir) = st.removed_dir {
                schedule_self_delete(&dir, self.delete_user_data);
            }
        }
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
    }

    fn handle_click(&mut self, hit: HitId) {
        match hit {
            HitId::DeleteData => {
                self.delete_user_data = !self.delete_user_data;
                self.invalidate();
            }
            HitId::Cancel => {
                if !self.shared.lock().unwrap().running {
                    self.finish_and_quit();
                }
            }
            HitId::Action => {
                let st = self.shared.lock().unwrap().clone();
                if st.running {
                    return;
                }
                if st.done || st.error.is_some() {
                    self.finish_and_quit();
                } else {
                    self.start();
                }
            }
        }
    }

    fn paint(&mut self) {
        let (cw, ch) = self.client_dip_size();
        let st = self.shared.lock().unwrap().clone();
        let p = self.palette.clone();
        let install_dir = self.install_dir_display.clone();
        let delete_data = self.delete_user_data;
        let hovered = self.hovered;

        let mut hits = Vec::with_capacity(4);

        self.canvas.paint(self.hwnd, p.paper, |ctx| {
            // 顶部品牌栏
            ctx.fill_rect(DipRect::new(0.0, 0.0, cw, HEADER_H), p.rail, 1.0);
            ctx.draw_line(0.0, HEADER_H, cw, HEADER_H, 1.0, p.line);

            ctx.draw_brand_badge(24.0, 20.0, 36.0, &p);
            ctx.draw_text(
                DipRect::new(72.0, 18.0, cw - 96.0, 24.0),
                "卸载 GlesCode",
                &ctx.styles.title_18_bold,
                p.text,
            );
            ctx.draw_text(
                DipRect::new(72.0, 44.0, cw - 96.0, 18.0),
                &format!("版本 {APP_VERSION}"),
                &ctx.styles.small_12,
                p.text_muted,
            );

            // 中部主内容
            let cx = 24.0;
            let cw_inner = (cw - 48.0).max(200.0);
            let cy = HEADER_H + 22.0;

            if !st.running && !st.done && st.error.is_none() {
                ctx.draw_text(
                    DipRect::new(cx, cy, cw_inner, 36.0),
                    "将从当前用户计算机移除 GlesCode 程序文件、右键菜单、环境变量与快捷方式。",
                    &ctx.styles.small_12,
                    p.text_muted,
                );

                let loc_card = DipRect::new(cx, cy + 44.0, cw_inner, 44.0);
                ctx.fill_rounded_rect(loc_card, 7.0, p.rail, 1.0);
                ctx.stroke_rounded_rect(loc_card, 7.0, 1.0, p.line, 1.0);
                ctx.draw_text(
                    DipRect::new(cx + 12.0, loc_card.y + 13.0, cw_inner - 24.0, 20.0),
                    &format!("安装位置：{install_dir}"),
                    &ctx.styles.small_12,
                    p.text,
                );

                let del_card = DipRect::new(cx, cy + 102.0, cw_inner, 60.0);
                let del_hover = hovered == Some(HitId::DeleteData);
                ctx.fill_rounded_rect(
                    del_card,
                    7.0,
                    if del_hover { p.surface_hover } else { p.rail },
                    1.0,
                );
                ctx.stroke_rounded_rect(
                    del_card,
                    7.0,
                    1.0,
                    if del_hover { p.accent } else { p.line },
                    if del_hover { 0.55 } else { 1.0 },
                );
                ctx.draw_checkbox(del_card.x + 14.0, del_card.y + 20.0, 18.0, delete_data, &p);
                ctx.draw_text(
                    DipRect::new(del_card.x + 44.0, del_card.y + 11.0, cw_inner - 58.0, 20.0),
                    "同时删除扩展与个人配置数据",
                    &ctx.styles.body_13_semi,
                    p.text,
                );
                ctx.draw_text(
                    DipRect::new(del_card.x + 44.0, del_card.y + 33.0, cw_inner - 58.0, 18.0),
                    "删除 %LOCALAPPDATA%\\GlesCode 目录（默认保留）",
                    &ctx.styles.tiny_11,
                    p.text_muted,
                );
                hits.push((HitId::DeleteData, del_card));
            } else if st.running {
                ctx.draw_text(
                    DipRect::new(cx, cy, cw_inner, 24.0),
                    &format!("{} ({}%)", st.step, st.percent),
                    &ctx.styles.body_13_semi,
                    p.text,
                );
                ctx.draw_progress_bar(DipRect::new(cx, cy + 36.0, cw_inner, 10.0), st.percent, &p);
                ctx.draw_text(
                    DipRect::new(cx, cy + 58.0, cw_inner, 24.0),
                    &st.detail,
                    &ctx.styles.small_12,
                    p.text_muted,
                );
            } else if st.done {
                ctx.draw_text(
                    DipRect::new(cx, cy, cw_inner, 30.0),
                    "卸载完成",
                    &ctx.styles.title_18_bold,
                    p.text,
                );
                ctx.draw_text(
                    DipRect::new(cx, cy + 40.0, cw_inner, 64.0),
                    "GlesCode 程序文件、快捷方式与注册表项已清理。点击“完成”后卸载器本体和已空的安装目录将自动清除。",
                    &ctx.styles.small_12,
                    p.text_muted,
                );
            } else if let Some(err) = &st.error {
                ctx.draw_text(
                    DipRect::new(cx, cy, cw_inner, 30.0),
                    "卸载失败",
                    &ctx.styles.title_18_bold,
                    p.danger,
                );
                ctx.draw_text(
                    DipRect::new(cx, cy + 38.0, cw_inner, 72.0),
                    err,
                    &ctx.styles.small_12,
                    p.danger,
                );
                ctx.draw_text(
                    DipRect::new(cx, cy + 116.0, cw_inner, 28.0),
                    "已中止后续清理，不会删除目录或无关文件。",
                    &ctx.styles.small_12,
                    p.text_muted,
                );
            }

            // 底部栏
            let footer_y = ch - FOOTER_H;
            ctx.fill_rect(DipRect::new(0.0, footer_y, cw, FOOTER_H), p.rail, 1.0);
            ctx.draw_line(0.0, footer_y, cw, footer_y, 1.0, p.line);

            ctx.draw_text(
                DipRect::new(24.0, footer_y + 20.0, 260.0, 20.0),
                "不会修改或删除您的项目文件",
                &ctx.styles.small_12,
                p.text_muted,
            );

            let btn_y = footer_y + 13.0;
            let btn_h = 32.0;
            let mut right_x = cw - 24.0;

            if !st.running {
                let act_w = 88.0;
                right_x -= act_w;
                let r = DipRect::new(right_x, btn_y, act_w, btn_h);
                let label = if st.done {
                    "完成"
                } else if st.error.is_some() {
                    "关闭"
                } else {
                    "卸载"
                };
                ctx.draw_button(r, label, true, hovered == Some(HitId::Action), false, &p);
                hits.push((HitId::Action, r));
                right_x -= 10.0;
            }

            if !st.running && !st.done && st.error.is_none() {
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

    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut UninstallApp;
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
            app.invalidate();
            LRESULT(0)
        }
        WM_DPICHANGED => {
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
            app.invalidate();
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
                app.handle_click(HitId::Action);
            } else if vk == VK_ESCAPE.0 {
                app.handle_click(HitId::Cancel);
            }
            LRESULT(0)
        }
        WM_APP_UPDATE => {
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
            if !app.shared.lock().unwrap().running {
                app.finish_and_quit();
            }
            LRESULT(0)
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

fn main() {
    let mut silent = false;
    let mut delete_data = false;
    for a in std::env::args().skip(1) {
        match a.to_ascii_lowercase().as_str() {
            "/s" | "/silent" => silent = true,
            "/deletedata" => delete_data = true,
            _ => {}
        }
    }

    let exe = std::env::current_exe().unwrap_or_default();
    let is_uninstaller = exe
        .file_name()
        .and_then(|s| s.to_str())
        .is_some_and(|n| n.eq_ignore_ascii_case("Uninstall.exe"));
    if !is_uninstaller {
        eprintln!("无法确认卸载器文件位置");
        std::process::exit(1);
    }
    let fallback_dir = exe.parent().map(PathBuf::from).unwrap_or_default();

    if silent {
        let sys = System::default_system();
        match uninstall(
            &sys,
            Some(&fallback_dir),
            UninstallOptions {
                delete_user_data: delete_data,
            },
            |_| {},
        ) {
            Ok(dir) => {
                schedule_self_delete(&dir, delete_data);
                std::process::exit(0);
            }
            Err(err) => {
                eprintln!("{err}");
                std::process::exit(1);
            }
        }
    }

    enable_per_monitor_dpi();
    let Ok(mut app) = UninstallApp::new(fallback_dir) else {
        std::process::exit(1);
    };

    let hinst = current_hinstance();
    let icon = load_app_icon(hinst);
    let class_name = w!("GlesCodeUninstallWindow");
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
    let app_ptr = &mut app as *mut UninstallApp;

    let hwnd = match unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            class_name,
            w!("卸载 GlesCode"),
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

    let dpi = window_dpi(hwnd);
    let scaled_w = dip_to_px(WIN_W_DIP, dpi);
    let scaled_h = dip_to_px(WIN_H_DIP, dpi);
    let (cx, cy) = centered_window_rect(scaled_w, scaled_h);
    apply_dark_titlebar(hwnd, app.palette.is_dark);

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
