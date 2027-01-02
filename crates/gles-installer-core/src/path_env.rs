use std::env;
use std::path::Path;

use anyhow::Result;
use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{
    HWND_BROADCAST, SMTO_ABORTIFHUNG, SMTO_NOTIMEOUTIFNOTHUNG, SendMessageTimeoutW,
    WM_SETTINGCHANGE,
};
use windows_registry::{CURRENT_USER, Type};

use crate::types::{ENVIRONMENT_REL, System};

fn clean_entry(s: &str) -> String {
    let trimmed = s.trim().trim_matches('"');
    if trimmed.is_empty() {
        return String::new();
    }
    let norm = trimmed.replace('/', "\\");
    let collapsed = if norm.len() > 3 {
        norm.trim_end_matches('\\').to_string()
    } else {
        norm
    };
    collapsed.to_ascii_lowercase()
}

fn expand_env_vars(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let chars: Vec<char> = input.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '%'
            && let Some(end_rel) = chars[i + 1..].iter().position(|&c| c == '%')
        {
            let var_name: String = chars[i + 1..i + 1 + end_rel].iter().collect();
            if !var_name.is_empty()
                && let Ok(val) = env::var(&var_name)
            {
                out.push_str(&val);
                i += end_rel + 2;
                continue;
            }
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

fn entry_matches(entry: &str, dir: &str) -> bool {
    let target = clean_entry(dir);
    if target.is_empty() {
        return false;
    }
    if clean_entry(entry) == target {
        return true;
    }
    if entry.contains('%') {
        return clean_entry(&expand_env_vars(entry)) == target;
    }
    false
}

pub fn add_path_entry(path_env: &str, dir: &str) -> (String, bool) {
    let dir_clean = Path::new(dir).to_string_lossy().replace('/', "\\");
    let dir_clean = if dir_clean.len() > 3 {
        dir_clean.trim_end_matches('\\').to_string()
    } else {
        dir_clean
    };
    for part in path_env.split(';') {
        if !part.trim().is_empty() && entry_matches(part, &dir_clean) {
            return (path_env.to_string(), false);
        }
    }
    let mut out = path_env.trim_end_matches(';').to_string();
    if !out.is_empty() {
        out.push(';');
    }
    out.push_str(&dir_clean);
    (out, true)
}

pub fn remove_path_entry(path_env: &str, dir: &str) -> (String, bool) {
    let mut kept = Vec::new();
    let mut changed = false;
    for part in path_env.split(';') {
        if part.trim().is_empty() {
            continue;
        }
        if entry_matches(part, dir) {
            changed = true;
            continue;
        }
        kept.push(part);
    }
    if !changed {
        return (path_env.to_string(), false);
    }
    (kept.join(";"), true)
}

impl System {
    pub fn update_user_path(&self, dir: &str, remove: bool) -> Result<bool> {
        let key = CURRENT_USER.create(self.reg_path(ENVIRONMENT_REL))?;
        let (cur, was_sz) = match key.get_value("Path") {
            Ok(val) => {
                let is_sz = matches!(val.ty(), Type::String);
                let s = String::try_from(val).unwrap_or_default();
                (s, is_sz)
            }
            Err(_) => (String::new(), false),
        };
        let (next, changed) = if remove {
            remove_path_entry(&cur, dir)
        } else {
            add_path_entry(&cur, dir)
        };
        if !changed {
            return Ok(false);
        }
        if was_sz {
            key.set_string("Path", &next)?;
        } else {
            key.set_expand_string("Path", &next)?;
        }
        if !self.skip_broadcast {
            broadcast_environment_change();
        }
        Ok(true)
    }
}

fn broadcast_environment_change() {
    let wide: Vec<u16> = "Environment"
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let mut result = 0usize;
    unsafe {
        let _ = SendMessageTimeoutW(
            HWND_BROADCAST,
            WM_SETTINGCHANGE,
            WPARAM(0),
            LPARAM(wide.as_ptr() as isize),
            SMTO_ABORTIFHUNG | SMTO_NOTIMEOUTIFNOTHUNG,
            300,
            Some(&mut result),
        );
    }
}
