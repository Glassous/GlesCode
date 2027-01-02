use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use gles_core::theme::{GlesPalette, Rgb};
use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, RECT};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_RECT_F, D2D_SIZE_U, D2D1_COLOR_F, D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_END_CLOSED,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_ELLIPSE, D2D1_FACTORY_TYPE_SINGLE_THREADED,
    D2D1_HWND_RENDER_TARGET_PROPERTIES, D2D1_PRESENT_OPTIONS_NONE, D2D1_RENDER_TARGET_PROPERTIES,
    D2D1_ROUNDED_RECT, D2D1CreateFactory, ID2D1Factory, ID2D1HwndRenderTarget,
    ID2D1SolidColorBrush,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL,
    DWRITE_FONT_WEIGHT, DWRITE_FONT_WEIGHT_BOLD, DWRITE_FONT_WEIGHT_REGULAR,
    DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_MEASURING_MODE_NATURAL, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    DWRITE_PARAGRAPH_ALIGNMENT_NEAR, DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING,
    DWRITE_WORD_WRAPPING_NO_WRAP, DWRITE_WORD_WRAPPING_WRAP, DWriteCreateFactory, IDWriteFactory,
    IDWriteTextFormat,
};
use windows::Win32::Graphics::Dwm::{DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute};
use windows::Win32::Graphics::Gdi::{
    CLEARTYPE_QUALITY, CreateFontW, CreateSolidBrush, DEFAULT_CHARSET, DEFAULT_PITCH,
    DeleteObject, FF_DONTCARE, FW_NORMAL, HBRUSH, HFONT, OUT_DEFAULT_PRECIS,
};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
    CoUninitialize,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForWindow, SetProcessDpiAwarenessContext,
};
use windows::Win32::UI::Shell::{
    FOS_FORCEFILESYSTEM, FOS_PATHMUSTEXIST, FOS_PICKFOLDERS, FileOpenDialog, IFileOpenDialog,
    IShellItem, SHCreateItemFromParsingName, SIGDN_FILESYSPATH,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetClientRect, GetSystemMetrics, HICON, IDI_APPLICATION, IMAGE_ICON, LR_DEFAULTSIZE, LR_SHARED,
    LoadIconW, LoadImageW, SM_CXSCREEN, SM_CYSCREEN,
};
use windows::core::{PCWSTR, w};
use windows_numerics::Vector2;

/// 与 `apps/gui/assets/logo.svg` 完全一致的六角内折短横 `G` 矢量顶点（viewBox 0..100）。
const LOGO_G_POINTS: [(f32, f32); 18] = [
    (28.0, 10.0),
    (72.0, 10.0),
    (84.0, 30.0),
    (68.0, 30.0),
    (64.0, 24.0),
    (36.0, 24.0),
    (21.0, 50.0),
    (36.0, 76.0),
    (64.0, 76.0),
    (74.0, 59.0),
    (50.0, 59.0),
    (50.0, 45.0),
    (92.0, 45.0),
    (95.0, 50.0),
    (72.0, 90.0),
    (28.0, 90.0),
    (5.0, 50.0),
    (28.0, 10.0),
];

#[derive(Debug, Clone, Copy, Default)]
pub struct DipRect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl DipRect {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }

    pub fn contains(self, px: f32, py: f32) -> bool {
        px >= self.x && px <= self.x + self.w && py >= self.y && py <= self.y + self.h
    }

    pub fn to_d2d(self) -> D2D_RECT_F {
        D2D_RECT_F {
            left: self.x,
            top: self.y,
            right: self.x + self.w,
            bottom: self.y + self.h,
        }
    }
}

pub fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn to_wide_no_nul(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

pub fn rgb_to_d2d(c: Rgb, alpha: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: f32::from(c.r()) / 255.0,
        g: f32::from(c.g()) / 255.0,
        b: f32::from(c.b()) / 255.0,
        a: alpha,
    }
}

pub fn rgb_to_colorref(c: Rgb) -> COLORREF {
    COLORREF(u32::from(c.r()) | (u32::from(c.g()) << 8) | (u32::from(c.b()) << 16))
}

pub fn is_system_dark_mode() -> bool {
    if let Ok(key) = windows_registry::CURRENT_USER
        .open(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize")
        && let Ok(val) = key.get_u32("AppsUseLightTheme")
    {
        return val == 0;
    }
    false
}

pub fn system_palette() -> GlesPalette {
    if is_system_dark_mode() {
        GlesPalette::ink_mist_dark()
    } else {
        GlesPalette::light_modern()
    }
}

pub fn enable_per_monitor_dpi() {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
}

pub fn apply_dark_titlebar(hwnd: HWND, dark: bool) {
    let val: i32 = i32::from(dark);
    unsafe {
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            &val as *const i32 as *const _,
            std::mem::size_of::<i32>() as u32,
        );
    }
}

pub fn current_hinstance() -> HINSTANCE {
    unsafe { GetModuleHandleW(None).map(HINSTANCE::from).unwrap_or_default() }
}

pub fn load_app_icon(hinst: HINSTANCE) -> HICON {
    unsafe {
        if let Ok(h) = LoadImageW(
            Some(hinst),
            PCWSTR(std::ptr::without_provenance(1)),
            IMAGE_ICON,
            0,
            0,
            LR_DEFAULTSIZE | LR_SHARED,
        ) && !h.0.is_null()
        {
            return HICON(h.0);
        }
        LoadIconW(None, IDI_APPLICATION).unwrap_or_default()
    }
}

pub fn centered_window_rect(width_px: i32, height_px: i32) -> (i32, i32) {
    unsafe {
        let sw = GetSystemMetrics(SM_CXSCREEN);
        let sh = GetSystemMetrics(SM_CYSCREEN);
        (((sw - width_px) / 2).max(0), ((sh - height_px) / 2).max(0))
    }
}

pub fn window_dpi(hwnd: HWND) -> f32 {
    let d = unsafe { GetDpiForWindow(hwnd) };
    if d == 0 { 96.0 } else { d as f32 }
}

pub fn dip_to_px(dip: f32, dpi: f32) -> i32 {
    (dip * dpi / 96.0).round() as i32
}

pub fn px_to_dip(px: i32, dpi: f32) -> f32 {
    (px as f32) * 96.0 / dpi
}

pub fn create_edit_font(dpi: f32) -> HFONT {
    let height = -dip_to_px(13.5, dpi);
    unsafe {
        CreateFontW(
            height,
            0,
            0,
            0,
            FW_NORMAL.0 as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET,
            OUT_DEFAULT_PRECIS,
            windows::Win32::Graphics::Gdi::CLIP_DEFAULT_PRECIS,
            CLEARTYPE_QUALITY,
            (DEFAULT_PITCH.0 | FF_DONTCARE.0) as u32,
            w!("Microsoft YaHei UI"),
        )
    }
}

pub struct EditThemeResources {
    pub bg_brush: HBRUSH,
    pub font: HFONT,
}

impl EditThemeResources {
    pub fn new(palette: &GlesPalette, dpi: f32) -> Self {
        let bg_brush = unsafe { CreateSolidBrush(rgb_to_colorref(palette.paper)) };
        let font = create_edit_font(dpi);
        Self { bg_brush, font }
    }

    pub fn update_dpi(&mut self, dpi: f32) {
        if !self.font.0.is_null() {
            unsafe {
                let _ = DeleteObject(self.font.into());
            }
        }
        self.font = create_edit_font(dpi);
    }
}

impl Drop for EditThemeResources {
    fn drop(&mut self) {
        unsafe {
            if !self.bg_brush.0.is_null() {
                let _ = DeleteObject(self.bg_brush.into());
            }
            if !self.font.0.is_null() {
                let _ = DeleteObject(self.font.into());
            }
        }
    }
}

/// 打开 Windows 现代原生文件夹选择对话框（`IFileOpenDialog` + `FOS_PICKFOLDERS`），零外部依赖。
pub fn pick_folder_dialog(owner: HWND, title: &str, initial_dir: Option<&Path>) -> Option<PathBuf> {
    unsafe {
        let hr = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let should_uninit = hr.is_ok();
        let res = (|| -> Result<Option<PathBuf>> {
            let dialog: IFileOpenDialog =
                CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
            let opts = dialog.GetOptions()?;
            dialog.SetOptions(opts | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM | FOS_PATHMUSTEXIST)?;
            let title_w = to_wide(title);
            dialog.SetTitle(PCWSTR(title_w.as_ptr()))?;

            if let Some(dir) = initial_dir {
                let mut cur = Some(dir);
                while let Some(p) = cur {
                    if p.is_dir() {
                        let pw = to_wide(&p.to_string_lossy());
                        if let Ok(item) =
                            SHCreateItemFromParsingName::<_, _, IShellItem>(PCWSTR(pw.as_ptr()), None)
                        {
                            let _ = dialog.SetFolder(&item);
                        }
                        break;
                    }
                    cur = p.parent();
                }
            }

            if dialog.Show(Some(owner)).is_err() {
                return Ok(None);
            }
            let item = dialog.GetResult()?;
            let pwstr = item.GetDisplayName(SIGDN_FILESYSPATH)?;
            let s = pwstr.to_string()?;
            windows::Win32::System::Com::CoTaskMemFree(Some(pwstr.0 as *const _));
            Ok(Some(PathBuf::from(s)))
        })();
        if should_uninit {
            CoUninitialize();
        }
        res.ok().flatten()
    }
}

pub struct TextStyles {
    pub title_22_bold: IDWriteTextFormat,
    pub title_18_bold: IDWriteTextFormat,
    pub heading_15_semi: IDWriteTextFormat,
    pub body_13_semi: IDWriteTextFormat,
    pub body_13: IDWriteTextFormat,
    pub small_12: IDWriteTextFormat,
    pub small_12_semi: IDWriteTextFormat,
    pub small_12_center: IDWriteTextFormat,
    pub small_12_semi_center: IDWriteTextFormat,
    pub tiny_11: IDWriteTextFormat,
}

impl TextStyles {
    fn create(dw: &IDWriteFactory) -> Result<Self> {
        let mk = |size: f32,
                  weight: DWRITE_FONT_WEIGHT,
                  align_center: bool,
                  vcenter: bool,
                  wrap: bool|
         -> Result<IDWriteTextFormat> {
            unsafe {
                let fmt = dw.CreateTextFormat(
                    w!("Microsoft YaHei UI"),
                    None,
                    weight,
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    size,
                    w!("zh-CN"),
                )?;
                fmt.SetTextAlignment(if align_center {
                    DWRITE_TEXT_ALIGNMENT_CENTER
                } else {
                    DWRITE_TEXT_ALIGNMENT_LEADING
                })?;
                fmt.SetParagraphAlignment(if vcenter {
                    DWRITE_PARAGRAPH_ALIGNMENT_CENTER
                } else {
                    DWRITE_PARAGRAPH_ALIGNMENT_NEAR
                })?;
                fmt.SetWordWrapping(if wrap {
                    DWRITE_WORD_WRAPPING_WRAP
                } else {
                    DWRITE_WORD_WRAPPING_NO_WRAP
                })?;
                Ok(fmt)
            }
        };

        Ok(Self {
            title_22_bold: mk(21.0, DWRITE_FONT_WEIGHT_BOLD, false, false, true)?,
            title_18_bold: mk(18.0, DWRITE_FONT_WEIGHT_BOLD, false, false, false)?,
            heading_15_semi: mk(15.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, false, true, false)?,
            body_13_semi: mk(13.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, false, false, false)?,
            body_13: mk(13.0, DWRITE_FONT_WEIGHT_REGULAR, false, false, true)?,
            small_12: mk(12.0, DWRITE_FONT_WEIGHT_REGULAR, false, false, true)?,
            small_12_semi: mk(12.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, false, true, false)?,
            small_12_center: mk(12.0, DWRITE_FONT_WEIGHT_REGULAR, true, true, false)?,
            small_12_semi_center: mk(12.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, true, true, false)?,
            tiny_11: mk(11.0, DWRITE_FONT_WEIGHT_REGULAR, false, false, true)?,
        })
    }
}

pub struct D2dCanvas {
    factory: ID2D1Factory,
    pub styles: TextStyles,
    rt: Option<ID2D1HwndRenderTarget>,
}

impl D2dCanvas {
    pub fn new() -> Result<Self> {
        let factory: ID2D1Factory =
            unsafe { D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None) }
                .context("初始化 Direct2D 失败")?;
        let dwrite: IDWriteFactory =
            unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED) }
                .context("初始化 DirectWrite 失败")?;
        let styles = TextStyles::create(&dwrite).context("创建 DirectWrite 字体样式失败")?;
        Ok(Self {
            factory,
            styles,
            rt: None,
        })
    }

    fn ensure_target(&mut self, hwnd: HWND) -> Result<&ID2D1HwndRenderTarget> {
        if self.rt.is_none() {
            let mut rc = RECT::default();
            unsafe {
                let _ = GetClientRect(hwnd, &mut rc);
            }
            let w = (rc.right - rc.left).max(1) as u32;
            let h = (rc.bottom - rc.top).max(1) as u32;
            let dpi = window_dpi(hwnd);
            let props = D2D1_RENDER_TARGET_PROPERTIES::default();
            let hwnd_props = D2D1_HWND_RENDER_TARGET_PROPERTIES {
                hwnd,
                pixelSize: D2D_SIZE_U {
                    width: w,
                    height: h,
                },
                presentOptions: D2D1_PRESENT_OPTIONS_NONE,
            };
            let rt = unsafe { self.factory.CreateHwndRenderTarget(&props, &hwnd_props) }
                .context("创建 Direct2D 渲染目标失败")?;
            unsafe {
                rt.SetDpi(dpi, dpi);
            }
            self.rt = Some(rt);
        }
        Ok(self.rt.as_ref().unwrap())
    }

    pub fn resize(&mut self, hwnd: HWND, width_px: u32, height_px: u32) {
        if let Some(rt) = &self.rt {
            let dpi = window_dpi(hwnd);
            unsafe {
                rt.SetDpi(dpi, dpi);
                let _ = rt.Resize(&D2D_SIZE_U {
                    width: width_px.max(1),
                    height: height_px.max(1),
                });
            }
        }
    }

    pub fn paint<F>(&mut self, hwnd: HWND, bg: Rgb, draw: F)
    where
        F: FnOnce(&PaintCtx<'_>),
    {
        let Ok(rt) = self.ensure_target(hwnd) else {
            return;
        };
        let rt = rt.clone();
        unsafe {
            rt.BeginDraw();
            let c = rgb_to_d2d(bg, 1.0);
            rt.Clear(Some(&c));
        }
        let ctx = PaintCtx {
            factory: &self.factory,
            rt: &rt,
            styles: &self.styles,
        };
        draw(&ctx);
        let end_res = unsafe { rt.EndDraw(None, None) };
        if end_res.is_err() {
            self.rt = None;
        }
    }
}

pub struct PaintCtx<'a> {
    factory: &'a ID2D1Factory,
    rt: &'a ID2D1HwndRenderTarget,
    pub styles: &'a TextStyles,
}

impl PaintCtx<'_> {
    fn brush(&self, color: Rgb, alpha: f32) -> Option<ID2D1SolidColorBrush> {
        let c = rgb_to_d2d(color, alpha);
        unsafe { self.rt.CreateSolidColorBrush(&c, None).ok() }
    }

    pub fn fill_rect(&self, rect: DipRect, color: Rgb, alpha: f32) {
        if let Some(b) = self.brush(color, alpha) {
            let r = rect.to_d2d();
            unsafe {
                self.rt.FillRectangle(&r, &b);
            }
        }
    }

    pub fn fill_rounded_rect(&self, rect: DipRect, radius: f32, color: Rgb, alpha: f32) {
        if let Some(b) = self.brush(color, alpha) {
            let rr = D2D1_ROUNDED_RECT {
                rect: rect.to_d2d(),
                radiusX: radius,
                radiusY: radius,
            };
            unsafe {
                self.rt.FillRoundedRectangle(&rr, &b);
            }
        }
    }

    pub fn stroke_rounded_rect(
        &self,
        rect: DipRect,
        radius: f32,
        stroke: f32,
        color: Rgb,
        alpha: f32,
    ) {
        if let Some(b) = self.brush(color, alpha) {
            let rr = D2D1_ROUNDED_RECT {
                rect: rect.to_d2d(),
                radiusX: radius,
                radiusY: radius,
            };
            unsafe {
                self.rt.DrawRoundedRectangle(&rr, &b, stroke, None);
            }
        }
    }

    pub fn draw_line(&self, x0: f32, y0: f32, x1: f32, y1: f32, stroke: f32, color: Rgb) {
        if let Some(b) = self.brush(color, 1.0) {
            unsafe {
                self.rt.DrawLine(
                    Vector2 { X: x0, Y: y0 },
                    Vector2 { X: x1, Y: y1 },
                    &b,
                    stroke,
                    None,
                );
            }
        }
    }

    pub fn fill_circle(&self, cx: f32, cy: f32, radius: f32, color: Rgb) {
        if let Some(b) = self.brush(color, 1.0) {
            let e = D2D1_ELLIPSE {
                point: Vector2 { X: cx, Y: cy },
                radiusX: radius,
                radiusY: radius,
            };
            unsafe {
                self.rt.FillEllipse(&e, &b);
            }
        }
    }

    pub fn stroke_circle(&self, cx: f32, cy: f32, radius: f32, stroke: f32, color: Rgb) {
        if let Some(b) = self.brush(color, 1.0) {
            let e = D2D1_ELLIPSE {
                point: Vector2 { X: cx, Y: cy },
                radiusX: radius,
                radiusY: radius,
            };
            unsafe {
                self.rt.DrawEllipse(&e, &b, stroke, None);
            }
        }
    }

    pub fn draw_text(&self, rect: DipRect, text: &str, format: &IDWriteTextFormat, color: Rgb) {
        if let Some(b) = self.brush(color, 1.0) {
            let wide = to_wide_no_nul(text);
            let r = rect.to_d2d();
            unsafe {
                self.rt.DrawText(
                    &wide,
                    format,
                    &r,
                    &b,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }
        }
    }

    /// 硬件抗锯齿绘制六角 `G` 品牌徽标（与主程序 `apps/gui/src/brand.rs` 视觉完全一致）。
    pub fn draw_brand_badge(&self, x: f32, y: f32, size: f32, palette: &GlesPalette) {
        let radius = (size * 0.24).clamp(4.0, 11.0);
        let box_rect = DipRect::new(x, y, size, size);
        if palette.is_dark {
            self.fill_rounded_rect(box_rect, radius, palette.paper, 1.0);
            self.stroke_rounded_rect(box_rect, radius, 1.0, palette.accent, 0.42);
        } else {
            self.fill_rounded_rect(box_rect, radius, palette.accent, 0.12);
            self.stroke_rounded_rect(box_rect, radius, 1.0, palette.accent, 0.35);
        }

        let glyph_size = (size * 0.74).max(12.0);
        let gx = x + (size - glyph_size) * 0.5;
        let gy = y + (size - glyph_size) * 0.5;
        let scale = glyph_size / 100.0;

        if let (Ok(geom), Some(brush)) = (
            unsafe { self.factory.CreatePathGeometry() },
            self.brush(palette.accent, 1.0),
        ) && let Ok(sink) = unsafe { geom.Open() }
        {
            let first = LOGO_G_POINTS[0];
            unsafe {
                sink.BeginFigure(
                    Vector2 {
                        X: gx + first.0 * scale,
                        Y: gy + first.1 * scale,
                    },
                    D2D1_FIGURE_BEGIN_FILLED,
                );
                let rest: Vec<Vector2> = LOGO_G_POINTS[1..]
                    .iter()
                    .map(|&(px, py)| Vector2 {
                        X: gx + px * scale,
                        Y: gy + py * scale,
                    })
                    .collect();
                sink.AddLines(&rest);
                sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                if sink.Close().is_ok() {
                    self.rt.FillGeometry(&geom, &brush, None);
                }
            }
        }
    }

    pub fn draw_checkmark(&self, cx: f32, cy: f32, size: f32, color: Rgb) {
        let p0 = (cx - size * 0.32, cy + size * 0.02);
        let p1 = (cx - size * 0.06, cy + size * 0.28);
        let p2 = (cx + size * 0.34, cy - size * 0.24);
        self.draw_line(p0.0, p0.1, p1.0, p1.1, 1.8, color);
        self.draw_line(p1.0, p1.1, p2.0, p2.1, 1.8, color);
    }

    pub fn draw_checkbox(&self, x: f32, y: f32, size: f32, checked: bool, palette: &GlesPalette) {
        let r = DipRect::new(x, y, size, size);
        if checked {
            self.fill_rounded_rect(r, 4.0, palette.accent, 1.0);
            self.draw_checkmark(x + size * 0.5, y + size * 0.5, size * 0.85, palette.accent_text);
        } else {
            self.fill_rounded_rect(r, 4.0, palette.paper, 1.0);
            self.stroke_rounded_rect(r, 4.0, 1.2, palette.line, 1.0);
        }
    }

    pub fn draw_button(
        &self,
        rect: DipRect,
        label: &str,
        primary: bool,
        hovered: bool,
        danger: bool,
        palette: &GlesPalette,
    ) {
        if danger {
            let alpha = if hovered { 0.88 } else { 1.0 };
            self.fill_rounded_rect(rect, 6.0, palette.danger, alpha);
            self.draw_text(
                rect,
                label,
                &self.styles.small_12_semi_center,
                Rgb::hex(0xFFFFFF),
            );
        } else if primary {
            let alpha = if hovered { 0.88 } else { 1.0 };
            self.fill_rounded_rect(rect, 6.0, palette.accent, alpha);
            self.draw_text(
                rect,
                label,
                &self.styles.small_12_semi_center,
                palette.accent_text,
            );
        } else {
            let bg = if hovered {
                palette.surface_hover
            } else {
                palette.paper
            };
            self.fill_rounded_rect(rect, 6.0, bg, 1.0);
            self.stroke_rounded_rect(rect, 6.0, 1.0, palette.line, 1.0);
            self.draw_text(rect, label, &self.styles.small_12_center, palette.text);
        }
    }

    pub fn draw_progress_bar(&self, rect: DipRect, percent: u8, palette: &GlesPalette) {
        let radius = rect.h * 0.5;
        self.fill_rounded_rect(rect, radius, palette.line, 1.0);
        let pct = f32::from(percent.min(100)) / 100.0;
        let fill_w = (rect.w * pct).max(if percent > 0 { rect.h } else { 0.0 });
        if fill_w > 0.0 {
            self.fill_rounded_rect(
                DipRect::new(rect.x, rect.y, fill_w.min(rect.w), rect.h),
                radius,
                palette.accent,
                1.0,
            );
        }
    }
}
