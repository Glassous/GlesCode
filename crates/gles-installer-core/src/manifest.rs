use std::fs;
use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::Command;

use anyhow::Result;

use crate::ownership::check_no_reparse;
use crate::process::path_inside;
use crate::shortcut::{encode_ps_utf16, ps_quote};
use crate::types::{Manifest, System};

impl System {
    pub fn load_manifest(&self) -> Result<Manifest> {
        let raw = fs::read_to_string(self.manifest_path())?;
        Ok(serde_json::from_str(&raw)?)
    }

    pub fn save_manifest(&self, m: &Manifest) -> Result<()> {
        fs::create_dir_all(self.user_data_dir())?;
        let data = serde_json::to_string_pretty(m)?;
        let tmp = self
            .user_data_dir()
            .join(format!(".install-{}.tmp", uuid::Uuid::new_v4().simple()));
        fs::write(&tmp, data)?;
        if let Err(e) = fs::rename(&tmp, self.manifest_path()) {
            let _ = fs::remove_file(&tmp);
            return Err(e.into());
        }
        Ok(())
    }

    pub fn existing_install(&self) -> (Option<Manifest>, Option<String>) {
        if let Ok(m) = self.load_manifest()
            && !m.install_dir.is_empty()
        {
            let dir = m.install_dir.clone();
            return (Some(m), Some(dir));
        }
        if let Some(loc) = self.installed_location() {
            return (None, Some(loc));
        }
        (None, None)
    }
}

/// 仅移除卸载器本体与已空的安装根目录；绝不递归删除安装目录，保护用户无关文件。
pub fn schedule_self_delete(dir: &Path, delete_user_data: bool) {
    if !dir.is_absolute()
        || dir.parent().is_none()
        || check_no_reparse(dir).is_err()
    {
        return;
    }
    let exe = dir.join("Uninstall.exe");
    if check_no_reparse(&exe).is_err() {
        return;
    }
    let mut ps = format!(
        "$exe = {}; $dir = {}; \
         for ($i = 0; $i -lt 15; $i++) {{ Start-Sleep -Milliseconds 600; \
         try {{ [System.IO.File]::Delete($exe); break }} catch {{ continue }} }}; \
         try {{ [System.IO.Directory]::Delete($dir, $false) }} catch {{ }}",
        ps_quote(&exe.to_string_lossy()),
        ps_quote(&dir.to_string_lossy()),
    );
    if delete_user_data {
        let sys = System::default_system();
        let data = sys.user_data_dir();
        if !sys.local_app_data.as_os_str().is_empty()
            && data.is_absolute()
            && !path_inside(dir, &data)
            && !path_inside(&data, dir)
            && check_no_reparse(&data).is_ok()
        {
            ps.push_str(&format!(
                "; $data = {}; for ($i = 0; $i -lt 15; $i++) {{ Start-Sleep -Milliseconds 600; \
                 try {{ if ([System.IO.Directory]::Exists($data)) {{ [System.IO.Directory]::Delete($data, $true) }}; break }} catch {{ continue }} }}",
                ps_quote(&data.to_string_lossy())
            ));
        }
    }
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let _ = Command::new("powershell.exe")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-WindowStyle",
            "Hidden",
            "-EncodedCommand",
            &encode_ps_utf16(&ps),
        ])
        .current_dir(std::env::temp_dir())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn();
}
