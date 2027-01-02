use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use base64::Engine as _;
use windows::Win32::Foundation::RPC_E_CHANGED_MODE;
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
    CoTaskMemFree, CoUninitialize, IPersistFile,
};
use windows::Win32::UI::Shell::{
    FOLDERID_Desktop, IShellLinkW, KF_FLAG_DEFAULT, SHGetKnownFolderPath, ShellLink,
};
use windows::core::{Interface, PCWSTR};

use crate::types::{APP_NAME, Options, System};

pub fn ps_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

pub fn encode_ps_utf16(script: &str) -> String {
    let bytes: Vec<u8> = script
        .encode_utf16()
        .flat_map(|w| w.to_le_bytes())
        .collect();
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

struct ComGuard {
    should_uninit: bool,
}

impl ComGuard {
    fn init() -> Result<Self> {
        let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        if hr.is_ok() {
            Ok(Self {
                should_uninit: true,
            })
        } else if hr == RPC_E_CHANGED_MODE {
            Ok(Self {
                should_uninit: false,
            })
        } else {
            Err(windows::core::Error::from(hr)).context("初始化 Windows COM 环境失败")
        }
    }
}

impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.should_uninit {
            unsafe {
                CoUninitialize();
            }
        }
    }
}

/// 直接调用 Windows 原生 COM `IShellLinkW` + `IPersistFile` 创建 `.lnk` 快捷方式（< 5 ms，零子进程，原生支持 Unicode 路径）。
fn create_shortcut_com(
    lnk_path: &Path,
    target: &Path,
    work_dir: &Path,
    icon_exe: &Path,
    description: &str,
) -> Result<()> {
    let target_w = to_wide(&target.to_string_lossy());
    let work_dir_w = to_wide(&work_dir.to_string_lossy());
    let icon_w = to_wide(&icon_exe.to_string_lossy());
    let desc_w = to_wide(description);
    let lnk_w = to_wide(&lnk_path.to_string_lossy());

    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)
            .context("创建 ShellLink COM 对象失败")?;
        link.SetPath(PCWSTR(target_w.as_ptr()))
            .context("设置快捷方式目标路径失败")?;
        link.SetWorkingDirectory(PCWSTR(work_dir_w.as_ptr()))
            .context("设置快捷方式工作目录失败")?;
        link.SetIconLocation(PCWSTR(icon_w.as_ptr()), 0)
            .context("设置快捷方式图标失败")?;
        link.SetDescription(PCWSTR(desc_w.as_ptr()))
            .context("设置快捷方式描述失败")?;

        let persist: IPersistFile = link.cast().context("获取 IPersistFile 接口失败")?;
        persist
            .Save(PCWSTR(lnk_w.as_ptr()), true)
            .with_context(|| format!("保存快捷方式失败：{}", lnk_path.display()))?;
    }
    Ok(())
}

impl System {
    pub fn desktop_dir(&self) -> Result<PathBuf> {
        if let Some(ref custom) = self.desktop_dir {
            return Ok(custom.clone());
        }
        unsafe {
            let pwstr = SHGetKnownFolderPath(&FOLDERID_Desktop, KF_FLAG_DEFAULT, None)?;
            let s = pwstr.to_string()?;
            CoTaskMemFree(Some(pwstr.0 as *const _));
            Ok(PathBuf::from(s))
        }
    }

    pub fn apply_shortcuts(&self, opts: &Options, dir: &Path) -> Result<()> {
        let exe = dir.join(format!("{APP_NAME}.exe"));
        let uninst = dir.join("Uninstall.exe");
        let start_dir = self.start_menu_dir();
        fs::create_dir_all(&start_dir)?;

        let mut desk_link = None;
        if opts.desktop_shortcut {
            let desk = self.desktop_dir()?;
            fs::create_dir_all(&desk)?;
            desk_link = Some(desk.join(format!("{APP_NAME}.lnk")));
        } else if let Ok(desk) = self.desktop_dir() {
            let _ = fs::remove_file(desk.join(format!("{APP_NAME}.lnk")));
        }

        let _com = ComGuard::init()?;
        create_shortcut_com(
            &start_dir.join(format!("{APP_NAME}.lnk")),
            &exe,
            dir,
            &exe,
            "GlesCode 代码编辑器",
        )?;
        create_shortcut_com(
            &start_dir.join("卸载 GlesCode.lnk"),
            &uninst,
            dir,
            &exe,
            "卸载 GlesCode",
        )?;
        if let Some(dl) = desk_link {
            create_shortcut_com(&dl, &exe, dir, &exe, "GlesCode 代码编辑器")?;
        }
        Ok(())
    }

    pub fn remove_shortcuts(&self) {
        let start_dir = self.start_menu_dir();
        let _ = fs::remove_file(start_dir.join(format!("{APP_NAME}.lnk")));
        let _ = fs::remove_file(start_dir.join("卸载 GlesCode.lnk"));
        let _ = fs::remove_dir(&start_dir);
        if let Ok(desk) = self.desktop_dir() {
            let _ = fs::remove_file(desk.join(format!("{APP_NAME}.lnk")));
        }
    }
}
