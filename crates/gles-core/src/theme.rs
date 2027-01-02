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

    pub const fn r(self) -> u8 {
        ((self.0 >> 16) & 0xFF) as u8
    }

    pub const fn g(self) -> u8 {
        ((self.0 >> 8) & 0xFF) as u8
    }

    pub const fn b(self) -> u8 {
        (self.0 & 0xFF) as u8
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

    /// 按 WCAG 2.1 计算相对亮度（0.0 ~ 1.0）。
    pub fn relative_luminance(self) -> f64 {
        fn channel(v: u8) -> f64 {
            let s = f64::from(v) / 255.0;
            if s <= 0.03928 {
                s / 12.92
            } else {
                ((s + 0.055) / 1.055).powf(2.4)
            }
        }
        0.2126 * channel(self.r()) + 0.7152 * channel(self.g()) + 0.0722 * channel(self.b())
    }

    /// 按 WCAG 2.1 计算两色对比度（1.0 ~ 21.0）。
    pub fn contrast_ratio(self, other: Rgb) -> f64 {
        let l1 = self.relative_luminance();
        let l2 = other.relative_luminance();
        let (hi, lo) = if l1 >= l2 { (l1, l2) } else { (l2, l1) };
        (hi + 0.05) / (lo + 0.05)
    }
}

/// GlesCode 视觉设计色板：深色采用「墨灰雾蓝」，保留「现代浅色」与外部 Zed 主题兼容。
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
    pub active_line: Rgb,
    pub selected: Rgb,
    pub match_bg: Rgb,
    pub match_border: Rgb,
    pub danger: Rgb,
    pub warning: Rgb,
    pub added: Rgb,
    pub modified: Rgb,
    pub deleted: Rgb,
    pub syntax_keyword: Rgb,
    pub syntax_type: Rgb,
    pub syntax_function: Rgb,
    pub syntax_string: Rgb,
    pub syntax_number: Rgb,
    pub syntax_comment: Rgb,
    pub syntax_punctuation: Rgb,
}

impl GlesPalette {
    /// 内置深色主题：墨灰雾蓝。
    /// 编辑区 `#121419`，侧栏 `#191C23`，正文 `#E2E7F0`，分隔线 `#2C3240`，
    /// 雾蓝 `#91BAFF` 突出活动操作，淡紫 `#C7ABFF` 区分关键字，浅蓝 `#A7CCF4` 区分类型。
    pub fn ink_mist_dark() -> Self {
        Self {
            name: "墨灰雾蓝".to_string(),
            is_dark: true,
            paper: Rgb::hex(0x121419),
            rail: Rgb::hex(0x191C23),
            surface_hover: Rgb::hex(0x232834),
            text: Rgb::hex(0xE2E7F0),
            text_muted: Rgb::hex(0x929EB2),
            accent: Rgb::hex(0x91BAFF),
            accent_text: Rgb::hex(0x121419),
            line: Rgb::hex(0x2C3240),
            active_line: Rgb::hex(0x1C2535),
            selected: Rgb::hex(0x273650),
            match_bg: Rgb::hex(0x35517D),
            match_border: Rgb::hex(0x91BAFF),
            danger: Rgb::hex(0xF07575),
            warning: Rgb::hex(0xE8B968),
            added: Rgb::hex(0x68A8FF),
            modified: Rgb::hex(0xC7ABFF),
            deleted: Rgb::hex(0xF07575),
            syntax_keyword: Rgb::hex(0xC7ABFF),
            syntax_type: Rgb::hex(0xA7CCF4),
            syntax_function: Rgb::hex(0x91BAFF),
            syntax_string: Rgb::hex(0x9AD6B6),
            syntax_number: Rgb::hex(0xF0B98C),
            syntax_comment: Rgb::hex(0x929EB2),
            syntax_punctuation: Rgb::hex(0xAAB6CA),
        }
    }

    /// 兼容旧调用名称，默认深色即为「墨灰雾蓝」。
    pub fn dark_modern() -> Self {
        Self::ink_mist_dark()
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
            active_line: Rgb::hex(0xEFF3F9),
            selected: Rgb::hex(0xDDE8F7),
            match_bg: Rgb::hex(0xC7DCF7),
            match_border: Rgb::hex(0x1758A8),
            danger: Rgb::hex(0xC4362B),
            warning: Rgb::hex(0xB56E00),
            added: Rgb::hex(0x1E72C8),
            modified: Rgb::hex(0x7B4CE2),
            deleted: Rgb::hex(0xC4362B),
            syntax_keyword: Rgb::hex(0x6F42C1),
            syntax_type: Rgb::hex(0x0E639C),
            syntax_function: Rgb::hex(0x1758A8),
            syntax_string: Rgb::hex(0x1E7E4A),
            syntax_number: Rgb::hex(0xB55D00),
            syntax_comment: Rgb::hex(0x647080),
            syntax_punctuation: Rgb::hex(0x505D6E),
        }
    }

    pub fn for_mode(mode: ThemeMode, system_dark: bool) -> Self {
        match mode {
            ThemeMode::Dark => Self::ink_mist_dark(),
            ThemeMode::Light => Self::light_modern(),
            ThemeMode::System => {
                if system_dark {
                    Self::ink_mist_dark()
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
        assert_eq!(Rgb::from_hex_str("#91BAFF"), Some(Rgb::hex(0x91BAFF)));
        assert_eq!(Rgb::from_hex_str("#1758A8ff"), Some(Rgb::hex(0x1758A8)));
        let dark = GlesPalette::ink_mist_dark();
        assert_eq!(dark.name, "墨灰雾蓝");
        assert_eq!(dark.paper.to_hex_string(), "#121419");
        assert_eq!(dark.rail.to_hex_string(), "#191C23");
        assert_eq!(dark.text.to_hex_string(), "#E2E7F0");
        assert_eq!(dark.line.to_hex_string(), "#2C3240");
        assert_eq!(dark.accent.to_hex_string(), "#91BAFF");
        assert_eq!(dark.active_line.to_hex_string(), "#1C2535");
        assert_eq!(dark.selected.to_hex_string(), "#273650");
        assert_eq!(dark.match_bg.to_hex_string(), "#35517D");
        assert_eq!(dark.syntax_keyword.to_hex_string(), "#C7ABFF");
        assert_eq!(dark.syntax_type.to_hex_string(), "#A7CCF4");
        assert_eq!(dark.syntax_comment.to_hex_string(), "#929EB2");
        assert_eq!(GlesPalette::light_modern().paper.to_hex_string(), "#FAF9F6");
    }

    #[test]
    fn ink_mist_dark_meets_contrast_targets() {
        let p = GlesPalette::ink_mist_dark();
        let on_paper = p.text.contrast_ratio(p.paper);
        let on_sel = p.text.contrast_ratio(p.selected);
        let on_match = p.text.contrast_ratio(p.match_bg);
        let kw_on_match = p.syntax_keyword.contrast_ratio(p.match_bg);

        assert!(on_paper > 14.5 && on_paper < 15.5, "on_paper={on_paper:.2}");
        assert!(on_sel > 9.3 && on_sel < 10.3, "on_sel={on_sel:.2}");
        assert!(on_match > 6.0 && on_match < 7.0, "on_match={on_match:.2}");
        // 验证关键字原色在命中底上确实低于 4.5，从而解释命中时覆盖为正文色的必要性
        assert!(kw_on_match < 4.5, "kw_on_match={kw_on_match:.2}");
        assert!(p.accent.contrast_ratio(p.accent_text) > 8.0);
    }
}
