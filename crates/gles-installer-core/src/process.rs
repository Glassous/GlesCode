use std::collections::HashSet;
use std::path::Path;
use std::time::{Duration, Instant};

use anyhow::Result;
use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, WAIT_OBJECT_0, WPARAM};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
    PROCESS_TERMINATE, QueryFullProcessImageNameW, TerminateProcess, WaitForSingleObject,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetWindowThreadProcessId, SMTO_ABORTIFHUNG, SendMessageTimeoutW, WM_CLOSE,
};
use windows::core::{BOOL, PWSTR};

pub fn path_inside(dir: &Path, target: &Path) -> bool {
    let d = normalize(dir);
    let t = normalize(target);
    if d.is_empty() || t.is_empty() {
        return false;
    }
    t == d || t.starts_with(&format!(r"{d}\"))
}

fn normalize(p: &Path) -> String {
    let s = p.to_string_lossy().replace('/', "\\");
    let s = s.strip_prefix(r"\\?\").unwrap_or(&s);
    s.trim_end_matches('\\').to_ascii_lowercase()
}

pub fn running_pids(dir: &Path) -> Result<Vec<u32>> {
    let abs_dir = std::fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
    let snap = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0)? };
    let self_pid = std::process::id();
    let mut out = Vec::new();
    let mut pe = PROCESSENTRY32W {
        dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };

    unsafe {
        if Process32FirstW(snap, &mut pe).is_ok() {
            loop {
                let pid = pe.th32ProcessID;
                if pid != 0
                    && pid != self_pid
                    && let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid)
                {
                    let mut buf = vec![0u16; 32768];
                    let mut len = buf.len() as u32;
                    if QueryFullProcessImageNameW(
                        h,
                        PROCESS_NAME_WIN32,
                        PWSTR(buf.as_mut_ptr()),
                        &mut len,
                    )
                    .is_ok()
                    {
                        let exe_path = String::from_utf16_lossy(&buf[..len as usize]);
                        if path_inside(&abs_dir, Path::new(&exe_path)) {
                            out.push(pid);
                        }
                    }
                    let _ = CloseHandle(h);
                }
                if Process32NextW(snap, &mut pe).is_err() {
                    break;
                }
            }
        }
        let _ = CloseHandle(snap);
    }
    Ok(out)
}

unsafe extern "system" fn enum_close_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let pids = unsafe { &*(lparam.0 as *const HashSet<u32>) };
    let mut pid = 0u32;
    unsafe {
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
    }
    if pids.contains(&pid) {
        unsafe {
            let _ = SendMessageTimeoutW(
                hwnd,
                WM_CLOSE,
                WPARAM(0),
                LPARAM(0),
                SMTO_ABORTIFHUNG,
                1000,
                None,
            );
        }
    }
    BOOL(1)
}

pub fn close_running_processes(dir: &Path) -> Result<()> {
    let pids = running_pids(dir)?;
    if pids.is_empty() {
        return Ok(());
    }
    let mut target: HashSet<u32> = pids.into_iter().collect();
    unsafe {
        let _ = EnumWindows(
            Some(enum_close_cb),
            LPARAM(&target as *const HashSet<u32> as isize),
        );
    }

    let deadline = Instant::now() + Duration::from_secs(4);
    while !target.is_empty() && Instant::now() < deadline {
        target.retain(|&pid| unsafe {
            match OpenProcess(PROCESS_SYNCHRONIZE, false, pid) {
                Ok(h) => {
                    let exited = WaitForSingleObject(h, 0) == WAIT_OBJECT_0;
                    let _ = CloseHandle(h);
                    !exited
                }
                Err(_) => false,
            }
        });
        if !target.is_empty() {
            std::thread::sleep(Duration::from_millis(150));
        }
    }

    for pid in target {
        unsafe {
            if let Ok(h) = OpenProcess(PROCESS_TERMINATE | PROCESS_SYNCHRONIZE, false, pid) {
                if WaitForSingleObject(h, 0) != WAIT_OBJECT_0 {
                    let _ = TerminateProcess(h, 1);
                    let _ = WaitForSingleObject(h, 3000);
                }
                let _ = CloseHandle(h);
            }
        }
    }
    Ok(())
}
