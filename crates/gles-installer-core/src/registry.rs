use std::path::Path;

use anyhow::Result;
use windows_registry::CURRENT_USER;

use crate::types::{
    APP_CLASS_KEY_REL, APP_NAME, APP_PATHS_KEY_REL, CODE_EXTENSIONS, DIR_BG_SHELL_KEY_REL,
    DIR_SHELL_KEY_REL, Options, PROG_ID, PROG_ID_KEY_REL, System, UNINSTALL_KEY_REL,
};

fn write_shell_command(
    sys: &System,
    rel: &str,
    sub: &str,
    label: &str,
    icon: &str,
    cmd: &str,
) -> Result<()> {
    let target = if sub.is_empty() {
        rel.to_string()
    } else {
        format!(r"{rel}\{sub}")
    };
    let k = CURRENT_USER.create(sys.reg_path(&target))?;
    k.set_string("", label)?;
    if !icon.is_empty() {
        k.set_string("Icon", icon)?;
    }
    let ck = k.create("command")?;
    ck.set_string("", cmd)?;
    Ok(())
}

impl System {
    pub fn apply_registry(
        &self,
        opts: &Options,
        dir: &Path,
        version: &str,
        estimated_kb: u32,
    ) -> Result<Vec<String>> {
        let dir_str = dir.to_string_lossy().to_string();
        let exe = dir.join("GlesCode.exe").to_string_lossy().to_string();
        let icon = format!("{exe},0");
        let uninst_exe = dir.join("Uninstall.exe").to_string_lossy().to_string();
        let uninst_cmd = format!(r#""{uninst_exe}""#);

        let uk = CURRENT_USER.create(self.reg_path(UNINSTALL_KEY_REL))?;
        uk.set_string("DisplayName", APP_NAME)?;
        uk.set_string("DisplayVersion", version)?;
        uk.set_string("Publisher", APP_NAME)?;
        uk.set_string("DisplayIcon", &icon)?;
        uk.set_string("UninstallString", &uninst_cmd)?;
        uk.set_string("QuietUninstallString", format!("{uninst_cmd} /S"))?;
        uk.set_string("InstallLocation", &dir_str)?;
        uk.set_u32("EstimatedSize", estimated_kb)?;
        uk.set_u32("NoModify", 1)?;
        uk.set_u32("NoRepair", 1)?;
        uk.set_u32("Language", 2052)?;

        let apk = CURRENT_USER.create(self.reg_path(APP_PATHS_KEY_REL))?;
        apk.set_string("", &exe)?;
        apk.set_string("Path", &dir_str)?;

        if CURRENT_USER.open(self.reg_path(DIR_SHELL_KEY_REL)).is_ok()
            || CURRENT_USER
                .open(self.reg_path(DIR_BG_SHELL_KEY_REL))
                .is_ok()
        {
            let _ = self.remove_context_menu();
        }
        if CURRENT_USER.open(self.reg_path(PROG_ID_KEY_REL)).is_ok()
            || CURRENT_USER.open(self.reg_path(APP_CLASS_KEY_REL)).is_ok()
        {
            let _ = self.remove_file_assoc(None);
        }

        if opts.context_menu {
            write_shell_command(
                self,
                DIR_SHELL_KEY_REL,
                "",
                "使用 GlesCode 打开",
                &icon,
                &format!(r#""{exe}" "%1""#),
            )?;
            write_shell_command(
                self,
                DIR_BG_SHELL_KEY_REL,
                "",
                "使用 GlesCode 打开",
                &icon,
                &format!(r#""{exe}" "%V""#),
            )?;
        }

        let mut added = Vec::new();
        if opts.file_assoc {
            let prog_open = format!(r#""{exe}" "%1""#);
            let pk = CURRENT_USER.create(self.reg_path(PROG_ID_KEY_REL))?;
            pk.set_string("", "GlesCode 代码文件")?;
            let dk = CURRENT_USER.create(self.reg_path(&format!(r"{PROG_ID_KEY_REL}\DefaultIcon")))?;
            dk.set_string("", &icon)?;
            let ik = CURRENT_USER.create(self.reg_path(APP_CLASS_KEY_REL))?;
            ik.set_string("Icon", &icon)?;

            write_shell_command(self, PROG_ID_KEY_REL, r"shell\open", APP_NAME, "", &prog_open)?;
            write_shell_command(self, APP_CLASS_KEY_REL, r"shell\open", APP_NAME, "", &prog_open)?;

            let st =
                CURRENT_USER.create(self.reg_path(&format!(r"{APP_CLASS_KEY_REL}\SupportedTypes")))?;
            for ext in CODE_EXTENSIONS {
                let _ = st.set_string(ext, "");
            }

            for ext in CODE_EXTENSIONS {
                let ok = CURRENT_USER
                    .create(self.reg_path(&format!(r"Software\Classes\{ext}\OpenWithProgids")))?;
                ok.set_string(PROG_ID, "")?;
                added.push((*ext).to_string());
            }
        }
        Ok(added)
    }

    pub fn delete_sub_key(&self, rel: &str) -> Result<()> {
        let full = self.reg_path(rel);
        let _ = CURRENT_USER.remove_tree(&full);
        Ok(())
    }

    pub fn remove_context_menu(&self) -> Result<()> {
        let _ = self.delete_sub_key(DIR_SHELL_KEY_REL);
        let _ = self.delete_sub_key(DIR_BG_SHELL_KEY_REL);
        Ok(())
    }

    pub fn remove_file_assoc(&self, exts: Option<&[String]>) -> Result<()> {
        let iter: Vec<String> = match exts {
            Some(list) => list.to_vec(),
            None => CODE_EXTENSIONS.iter().map(|s| (*s).to_string()).collect(),
        };
        for ext in iter {
            let path = self.reg_path(&format!(r"Software\Classes\{ext}\OpenWithProgids"));
            if let Ok(k) = CURRENT_USER.options().read().write().open(&path) {
                let _ = k.remove_value(PROG_ID);
            }
        }
        let _ = self.delete_sub_key(PROG_ID_KEY_REL);
        let _ = self.delete_sub_key(APP_CLASS_KEY_REL);
        Ok(())
    }

    pub fn remove_registry(&self, exts: &[String]) -> Result<()> {
        let _ = self.remove_context_menu();
        let _ = self.remove_file_assoc(Some(exts));
        let _ = self.delete_sub_key(APP_PATHS_KEY_REL);
        let _ = self.delete_sub_key(UNINSTALL_KEY_REL);
        Ok(())
    }

    pub fn installed_location(&self) -> Option<String> {
        let k = CURRENT_USER.open(self.reg_path(UNINSTALL_KEY_REL)).ok()?;
        let loc = k.get_string("InstallLocation").ok()?;
        (!loc.is_empty()).then_some(loc)
    }
}
