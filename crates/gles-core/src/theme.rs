use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum ThemeMode {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rgb(pub u32);

impl Rgb {
    pub const fn hex(value: u32) -> Self {
        Self(value)
    }

    pub fn from_hex_str(s: &str) -> Option<Self> {
        let s = s.trim().trim_start_matches('#');
        let hex = match s.len() {
            6 => s,
            8 => &s[..6],
            _ => return None,
        };
        u32::from_str_radix(hex, 16).ok().map(Self)
    }

    pub fn to_hex_string(self) -> String {
        format!("#{:06X}", self.0 & 0x00FF_FFFF)
    }
}

/// GlesCode 精确复刻的视觉设计色板（对齐原 adapt.mjs / workspace.css）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GlesPalette {
    pub name: String,
    pub is_dark: bool,
    pub paper: Rgb,
    pub rail: Rgb,
    pub surface_hover: Rgb,
    pub text: Rgb,
    pub text_muted: Rgb,
    pub accent: Rgb,
    pub accent_text: Rgb,
    pub line: Rgb,
    pub selected: Rgb,
    pub danger: Rgb,
    pub added: Rgb,
    pub modified: Rgb,
    pub deleted: Rgb,
}

impl GlesPalette {
    pub fn dark_modern() -> Self {
        Self {
            name: "现代深色".to_string(),
            is_dark: true,
            paper: Rgb::hex(0x15181E),
            rail: Rgb::hex(0x1D2129),
            surface_hover: Rgb::hex(0x262C36),
            text: Rgb::hex(0xDFE6ED),
            text_muted: Rgb::hex(0x98A4B3),
            accent: Rgb::hex(0x71DFCD),
            accent_text: Rgb::hex(0x15181E),
            line: Rgb::hex(0x303743),
            selected: Rgb::hex(0x27343A),
            danger: Rgb::hex(0xF07167),
            added: Rgb::hex(0x5BD1A0),
            modified: Rgb::hex(0xE8B968),
            deleted: Rgb::hex(0xF07167),
        }
    }

    pub fn light_modern() -> Self {
        Self {
            name: "现代浅色".to_string(),
            is_dark: false,
            paper: Rgb::hex(0xFAF9F6),
            rail: Rgb::hex(0xF0EFEA),
            surface_hover: Rgb::hex(0xE6E4DD),
            text: Rgb::hex(0x233043),
            text_muted: Rgb::hex(0x647080),
            accent: Rgb::hex(0x1758A8),
            accent_text: Rgb::hex(0xFAF9F6),
            line: Rgb::hex(0xDDDCD8),
            selected: Rgb::hex(0xDDE8F7),
            danger: Rgb::hex(0xC4362B),
            added: Rgb::hex(0x1E824C),
            modified: Rgb::hex(0xB56E00),
            deleted: Rgb::hex(0xC4362B),
        }
    }

    pub fn for_mode(mode: ThemeMode, system_dark: bool) -> Self {
        match mode {
            ThemeMode::Dark => Self::dark_modern(),
            ThemeMode::Light => Self::light_modern(),
            ThemeMode::System => {
                if system_dark {
                    Self::dark_modern()
                } else {
                    Self::light_modern()
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_hex_and_palettes() {
        assert_eq!(Rgb::from_hex_str("#71DFCD"), Some(Rgb::hex(0x71DFCD)));
        assert_eq!(Rgb::from_hex_str("#1758A8ff"), Some(Rgb::hex(0x1758A8)));
        assert_eq!(GlesPalette::dark_modern().paper.to_hex_string(), "#15181E");
        assert_eq!(GlesPalette::light_modern().paper.to_hex_string(), "#FAF9F6");
    }
}
