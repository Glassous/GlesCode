use std::path::{Path, PathBuf};

#[cfg(windows)]
use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND};
#[cfg(windows)]
use windows::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_SYSTEM, GetLogicalDrives, GetVolumeInformationW,
};
#[cfg(windows)]
use windows::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
    SetInformationJobObject,
};
#[cfg(windows)]
use windows::Win32::System::Threading::GetCurrentProcess;
#[cfg(windows)]
use windows::Win32::UI::Shell::{
    FOLDERID_Desktop, FOLDERID_Documents, FOLDERID_Downloads, KF_FLAG_DEFAULT, SHGetKnownFolderPath,
};
#[cfg(windows)]
use windows::Win32::UI::WindowsAndMessaging::{
    IsZoomed, MB_ICONERROR, MB_OK, MessageBoxW, SPI_GETCLIENTAREAANIMATION,
    SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SW_MAXIMIZE, SW_RESTORE, ShowWindowAsync,
    SystemParametersInfoW,
};
#[cfg(windows)]
use windows::core::{GUID, PCWSTR};

/// 查询 Windows 当前系统应用深色模式（`AppsUseLightTheme == 0`）。
pub fn is_system_dark_mode() -> bool {
    #[cfg(windows)]
    {
        if let Ok(key) = windows_registry::CURRENT_USER
            .open(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize")
            && let Ok(val) = key.get_u32("AppsUseLightTheme")
        {
            return val == 0;
        }
    }
    false
}

/// 查询 Windows“动画效果”开关（关闭时返回 `true`，对应减少动态效果）。
pub fn is_system_reduced_motion() -> bool {
    #[cfg(windows)]
    unsafe {
        let mut enabled: i32 = 1;
        if SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some(&mut enabled as *mut _ as *mut _),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
        .is_ok()
        {
            return enabled == 0;
        }
    }
    false
}

pub fn show_error_dialog(title: &str, message: &str) {
    #[cfg(windows)]
    {
        let title_w: Vec<u16> = title.encode_utf16().chain(std::iter::once(0)).collect();
        let msg_w: Vec<u16> = message.encode_utf16().chain(std::iter::once(0)).collect();
        unsafe {
            MessageBoxW(
                None,
                PCWSTR(msg_w.as_ptr()),
                PCWSTR(title_w.as_ptr()),
                MB_OK | MB_ICONERROR,
            );
        }
    }
    #[cfg(not(windows))]
    {
        eprintln!("{title}: {message}");
    }
}

/// 绑定当前进程到带 `KILL_ON_JOB_CLOSE` 的 Windows Job Object，确保退出时彻底回收所有子进程（如 ConPTY 终端 / LSP）。
pub struct ProcessJobGuard {
    #[cfg(windows)]
    handle: HANDLE,
}

impl ProcessJobGuard {
    pub fn attach_current_process() -> Option<Self> {
        #[cfg(windows)]
        unsafe {
            let job = CreateJobObjectW(None, None).ok()?;
            let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            let ok = SetInformationJobObject(
                job,
                JobObjectExtendedLimitInformation,
                &info as *const _ as *const _,
                std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            );
            if ok.is_err() {
                let _ = CloseHandle(job);
                return None;
            }
            let _ = AssignProcessToJobObject(job, GetCurrentProcess());
            Some(Self { handle: job })
        }
        #[cfg(not(windows))]
        {
            None
        }
    }
}

impl Drop for ProcessJobGuard {
    fn drop(&mut self) {
        #[cfg(windows)]
        unsafe {
            let _ = CloseHandle(self.handle);
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlaceKind {
    Home,
    Desktop,
    Documents,
    Downloads,
    Drive,
}

#[derive(Debug, Clone)]
pub struct QuickPlace {
    pub label: String,
    pub path: PathBuf,
    pub kind: PlaceKind,
}

#[cfg(windows)]
fn known_folder(id: &GUID) -> Option<PathBuf> {
    unsafe {
        let pwstr = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).ok()?;
        let s = pwstr.to_string().ok()?;
        windows::Win32::System::Com::CoTaskMemFree(Some(pwstr.0 as *const _));
        Some(PathBuf::from(s))
    }
}

pub fn quick_places() -> Vec<QuickPlace> {
    let mut out = Vec::new();
    let mut seen = Vec::<String>::new();
    let mut push = |label: &str, p: Option<PathBuf>, kind: PlaceKind| {
        let Some(path) = p else {
            return;
        };
        if !path.is_dir() {
            return;
        }
        let key = path.to_string_lossy().to_ascii_lowercase();
        if seen.contains(&key) {
            return;
        }
        seen.push(key);
        out.push(QuickPlace {
            label: label.to_string(),
            path,
            kind,
        });
    };

    push("用户目录", std::env::var_os("USERPROFILE").map(PathBuf::from), PlaceKind::Home);
    #[cfg(windows)]
    {
        push("桌面", known_folder(&FOLDERID_Desktop), PlaceKind::Desktop);
        push("文档", known_folder(&FOLDERID_Documents), PlaceKind::Documents);
        push("下载", known_folder(&FOLDERID_Downloads), PlaceKind::Downloads);
    }
    out
}

pub fn local_drives() -> Vec<QuickPlace> {
    let mut out = Vec::new();
    #[cfg(windows)]
    unsafe {
        let mask = GetLogicalDrives();
        for i in 0..26u32 {
            if mask & (1 << i) == 0 {
                continue;
            }
            let letter = (b'A' + i as u8) as char;
            let root = format!(r"{letter}:\");
            let wide: Vec<u16> = root.encode_utf16().chain(std::iter::once(0)).collect();
            let mut vol_buf = vec![0u16; 261];
            let label = if GetVolumeInformationW(
                PCWSTR(wide.as_ptr()),
                Some(&mut vol_buf),
                None,
                None,
                None,
                None,
            )
            .is_ok()
            {
                let end = vol_buf.iter().position(|&c| c == 0).unwrap_or(vol_buf.len());
                let name = String::from_utf16_lossy(&vol_buf[..end]).trim().to_string();
                if !name.is_empty() {
                    format!("{name} ({letter}:)")
                } else {
                    format!("本地磁盘 ({letter}:)")
                }
            } else {
                format!("本地磁盘 ({letter}:)")
            };
            out.push(QuickPlace {
                label,
                path: PathBuf::from(root),
                kind: PlaceKind::Drive,
            });
        }
    }
    out
}

pub fn is_hidden_entry(path: &Path) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if let Ok(meta) = std::fs::metadata(path) {
            let attrs = meta.file_attributes();
            return (attrs & (FILE_ATTRIBUTE_HIDDEN.0 | FILE_ATTRIBUTE_SYSTEM.0)) != 0;
        }
    }
    path.file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.starts_with('.'))
}

#[cfg(windows)]
fn extract_hwnd(window: &gpui::Window) -> Option<HWND> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let handle = HasWindowHandle::window_handle(window).ok()?;
    match handle.as_raw() {
        RawWindowHandle::Win32(win32) => {
            Some(HWND(win32.hwnd.get() as *mut std::ffi::c_void))
        }
        _ => None,
    }
}

/// 判断窗口当前是否处于最大化状态（直接查询 Win32 `IsZoomed`）。
pub fn is_window_maximized(window: &gpui::Window) -> bool {
    #[cfg(windows)]
    {
        if let Some(hwnd) = extract_hwnd(window) {
            return unsafe { IsZoomed(hwnd).as_bool() };
        }
    }
    window.is_maximized()
}

/// 切换窗口最大化/还原状态。
///
/// 绕过 `gpui_platform_windows 0.3.0` 中 `zoom()` 只调用 `SW_MAXIMIZE` 而不切回 `SW_RESTORE` 的缺陷。
pub fn toggle_window_maximize(window: &gpui::Window) {
    #[cfg(windows)]
    {
        if let Some(hwnd) = extract_hwnd(window) {
            unsafe {
                let zoomed = IsZoomed(hwnd).as_bool();
                let cmd = if zoomed { SW_RESTORE } else { SW_MAXIMIZE };
                let _ = ShowWindowAsync(hwnd, cmd);
            }
            return;
        }
    }
    window.zoom_window();
}
