use std::fs;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, bail};
use base64::Engine as _;
use windows::Win32::UI::Shell::{FOLDERID_Desktop, KF_FLAG_DEFAULT, SHGetKnownFolderPath};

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

pub fn run_powershell_hidden(script: &str) -> Result<Vec<u8>> {
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let out = Command::new("powershell.exe")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-EncodedCommand",
            &encode_ps_utf16(script),
        ])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .context("执行 PowerShell 创建快捷方式失败")?;
    if !out.status.success() {
        let msg = String::from_utf8_lossy(&out.stderr);
        bail!("PowerShell 失败: {}", msg.trim());
    }
    Ok(out.stdout)
}

impl System {
    pub fn desktop_dir(&self) -> Result<PathBuf> {
        if let Some(ref custom) = self.desktop_dir {
            return Ok(custom.clone());
        }
        unsafe {
            let pwstr = SHGetKnownFolderPath(&FOLDERID_Desktop, KF_FLAG_DEFAULT, None)?;
            let s = pwstr.to_string()?;
            windows::Win32::System::Com::CoTaskMemFree(Some(pwstr.0 as *const _));
            Ok(PathBuf::from(s))
        }
    }

    pub fn apply_shortcuts(&self, opts: &Options, dir: &Path) -> Result<()> {
        let exe = dir.join(format!("{APP_NAME}.exe"));
        let uninst = dir.join("Uninstall.exe");
        let icon = format!("{},0", exe.display());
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

        let tmp_link = start_dir.join(format!("gles-uninstall-{}.lnk", uuid::Uuid::new_v4().simple()));
        let mut pairs = vec![
            (start_dir.join(format!("{APP_NAME}.lnk")), exe.clone()),
            (tmp_link.clone(), uninst),
        ];
        if let Some(dl) = desk_link {
            pairs.push((dl, exe));
        }

        let mut script =
            String::from("$ErrorActionPreference='Stop'; $ws=New-Object -ComObject WScript.Shell; ");
        for (lnk, target) in &pairs {
            let work_dir = target.parent().unwrap_or(dir);
            script.push_str(&format!(
                "$l=$ws.CreateShortcut({}); $l.TargetPath={}; $l.WorkingDirectory={}; $l.IconLocation={}; $l.Description='GlesCode 代码编辑器'; $l.Save(); ",
                ps_quote(&lnk.to_string_lossy()),
                ps_quote(&target.to_string_lossy()),
                ps_quote(&work_dir.to_string_lossy()),
                ps_quote(&icon),
            ));
        }
        if let Err(e) = run_powershell_hidden(&script) {
            let _ = fs::remove_file(&tmp_link);
            return Err(e);
        }
        fs::rename(&tmp_link, start_dir.join("卸载 GlesCode.lnk"))
            .context("重命名卸载快捷方式失败")?;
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
