use std::borrow::Cow;

use gpui::{
    App, AssetSource, Hsla, IntoElement, Pixels, RenderOnce, Result, SharedString, Styled, Window,
    px, svg,
};

/// GlesCode 统一矢量图标枚举（内嵌 Lucide 风格单色 `currentColor` SVG，零 Emoji）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GlesIcon {
    Files,
    Search,
    GitBranch,
    GitCommit,
    GitMerge,
    Blocks,
    Folder,
    FolderOpen,
    FolderPlus,
    File,
    FilePlus,
    PanelLeft,
    PanelBottom,
    Terminal,
    Sun,
    Moon,
    Command,
    Minus,
    Plus,
    Close,
    Maximize,
    Restore,
    ChevronRight,
    ChevronDown,
    ChevronUp,
    ChevronLeft,
    Refresh,
    Undo,
    Check,
    CheckSquare,
    SquareUnchecked,
    CloudUpload,
    CloudDownload,
    Sync,
    Archive,
    History,
    Diff,
    AlertCircle,
    MoreHorizontal,
    ExternalLink,
    SplitHorizontal,
    Trash,
    Eraser,
    ShieldCheck,
    ShieldAlert,
    ArrowLeft,
    ArrowRight,
    ArrowUp,
    ArrowLeftRight,
    Settings,
    Home,
    HardDrive,
    MaximizePanel,
    MinimizePanel,
    GitRepo,
    Tag,
    Info,
    CloseCircle,
    Copy,
    Eye,
    EyeOff,
}

impl GlesIcon {
    pub const fn path(self) -> &'static str {
        match self {
            Self::Files => "icons/files.svg",
            Self::Search => "icons/search.svg",
            Self::GitBranch => "icons/git-branch.svg",
            Self::GitCommit => "icons/git-commit.svg",
            Self::GitMerge => "icons/git-merge.svg",
            Self::Blocks => "icons/blocks.svg",
            Self::Folder => "icons/folder.svg",
            Self::FolderOpen => "icons/folder-open.svg",
            Self::FolderPlus => "icons/folder-plus.svg",
            Self::File => "icons/file.svg",
            Self::FilePlus => "icons/file-plus.svg",
            Self::PanelLeft => "icons/panel-left.svg",
            Self::PanelBottom => "icons/panel-bottom.svg",
            Self::Terminal => "icons/terminal.svg",
            Self::Sun => "icons/sun.svg",
            Self::Moon => "icons/moon.svg",
            Self::Command => "icons/command.svg",
            Self::Minus => "icons/minus.svg",
            Self::Plus => "icons/plus.svg",
            Self::Close => "icons/x.svg",
            Self::Maximize => "icons/square.svg",
            Self::Restore => "icons/restore.svg",
            Self::ChevronRight => "icons/chevron-right.svg",
            Self::ChevronDown => "icons/chevron-down.svg",
            Self::ChevronUp => "icons/chevron-up.svg",
            Self::ChevronLeft => "icons/chevron-left.svg",
            Self::Refresh => "icons/refresh.svg",
            Self::Undo => "icons/undo.svg",
            Self::Check => "icons/check.svg",
            Self::CheckSquare => "icons/check-square.svg",
            Self::SquareUnchecked => "icons/square-unchecked.svg",
            Self::CloudUpload => "icons/cloud-upload.svg",
            Self::CloudDownload => "icons/cloud-download.svg",
            Self::Sync => "icons/sync.svg",
            Self::Archive => "icons/archive.svg",
            Self::History => "icons/history.svg",
            Self::Diff => "icons/diff.svg",
            Self::AlertCircle => "icons/alert-circle.svg",
            Self::MoreHorizontal => "icons/more-horizontal.svg",
            Self::ExternalLink => "icons/external-link.svg",
            Self::SplitHorizontal => "icons/split-horizontal.svg",
            Self::Trash => "icons/trash.svg",
            Self::Eraser => "icons/eraser.svg",
            Self::ShieldCheck => "icons/shield-check.svg",
            Self::ShieldAlert => "icons/shield-alert.svg",
            Self::ArrowLeft => "icons/arrow-left.svg",
            Self::ArrowRight => "icons/arrow-right.svg",
            Self::ArrowUp => "icons/arrow-up.svg",
            Self::ArrowLeftRight => "icons/arrow-left-right.svg",
            Self::Settings => "icons/settings.svg",
            Self::Home => "icons/home.svg",
            Self::HardDrive => "icons/hard-drive.svg",
            Self::MaximizePanel => "icons/maximize-panel.svg",
            Self::MinimizePanel => "icons/minimize-panel.svg",
            Self::GitRepo => "icons/git-repo.svg",
            Self::Tag => "icons/tag.svg",
            Self::Info => "icons/info.svg",
            Self::CloseCircle => "icons/close-circle.svg",
            Self::Copy => "icons/copy.svg",
            Self::Eye => "icons/eye.svg",
            Self::EyeOff => "icons/eye-off.svg",
        }
    }
}

/// 矢量 SVG 图标元素：在 `RenderOnce` 阶段自动继承外层 `window.text_style().color`，
/// 解决 `gpui::Svg::paint` 仅读取自身 `style.text.color` 而不继承父容器文字颜色的问题。
#[derive(IntoElement)]
pub struct GlesIconView {
    icon: GlesIcon,
    size: Pixels,
    color: Option<Hsla>,
}

impl GlesIconView {
    pub fn color(mut self, color: impl Into<Hsla>) -> Self {
        self.color = Some(color.into());
        self
    }
}

impl RenderOnce for GlesIconView {
    fn render(self, window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let color = self.color.unwrap_or_else(|| window.text_style().color);
        svg()
            .path(self.icon.path())
            .size(self.size)
            .flex_shrink_0()
            .text_color(color)
    }
}

/// 渲染一个固定尺寸、自动继承外层 `text_color` 的矢量 SVG 图标。
pub fn gles_icon(icon: GlesIcon, size: f32) -> GlesIconView {
    GlesIconView {
        icon,
        size: px(size),
        color: None,
    }
}

/// 内嵌于二进制的零依赖 SVG 资源源，兼容 `gpui_component` 内部常见图标别名。
pub struct GlesAssetSource;

macro_rules! icon_bytes {
    ($name:literal) => {
        include_bytes!(concat!("../assets/icons/", $name))
    };
}

fn lookup_icon(path: &str) -> Option<&'static [u8]> {
    match path {
        "icons/files.svg" => Some(icon_bytes!("files.svg")),
        "icons/search.svg" => Some(icon_bytes!("search.svg")),
        "icons/git-branch.svg" => Some(icon_bytes!("git-branch.svg")),
        "icons/git-commit.svg" => Some(icon_bytes!("git-commit.svg")),
        "icons/git-merge.svg" => Some(icon_bytes!("git-merge.svg")),
        "icons/blocks.svg" => Some(icon_bytes!("blocks.svg")),
        "icons/folder.svg" => Some(icon_bytes!("folder.svg")),
        "icons/folder-open.svg" => Some(icon_bytes!("folder-open.svg")),
        "icons/folder-plus.svg" => Some(icon_bytes!("folder-plus.svg")),
        "icons/file.svg" => Some(icon_bytes!("file.svg")),
        "icons/file-plus.svg" => Some(icon_bytes!("file-plus.svg")),
        "icons/panel-left.svg" => Some(icon_bytes!("panel-left.svg")),
        "icons/panel-bottom.svg" => Some(icon_bytes!("panel-bottom.svg")),
        "icons/terminal.svg" | "icons/square-terminal.svg" => Some(icon_bytes!("terminal.svg")),
        "icons/sun.svg" => Some(icon_bytes!("sun.svg")),
        "icons/moon.svg" => Some(icon_bytes!("moon.svg")),
        "icons/command.svg" => Some(icon_bytes!("command.svg")),
        "icons/minus.svg" => Some(icon_bytes!("minus.svg")),
        "icons/plus.svg" => Some(icon_bytes!("plus.svg")),
        "icons/x.svg" | "icons/close.svg" => Some(icon_bytes!("x.svg")),
        "icons/square.svg" | "icons/window-maximize.svg" => Some(icon_bytes!("square.svg")),
        "icons/restore.svg" | "icons/window-restore.svg" => Some(icon_bytes!("restore.svg")),
        "icons/chevron-right.svg" => Some(icon_bytes!("chevron-right.svg")),
        "icons/chevron-down.svg" => Some(icon_bytes!("chevron-down.svg")),
        "icons/chevron-up.svg" => Some(icon_bytes!("chevron-up.svg")),
        "icons/chevron-left.svg" => Some(icon_bytes!("chevron-left.svg")),
        "icons/refresh.svg" | "icons/refresh-cw.svg" => Some(icon_bytes!("refresh.svg")),
        "icons/undo.svg" | "icons/undo-2.svg" => Some(icon_bytes!("undo.svg")),
        "icons/check.svg" => Some(icon_bytes!("check.svg")),
        "icons/check-square.svg" => Some(icon_bytes!("check-square.svg")),
        "icons/square-unchecked.svg" => Some(icon_bytes!("square-unchecked.svg")),
        "icons/cloud-upload.svg" => Some(icon_bytes!("cloud-upload.svg")),
        "icons/cloud-download.svg" => Some(icon_bytes!("cloud-download.svg")),
        "icons/sync.svg" | "icons/arrow-down-up.svg" => Some(icon_bytes!("sync.svg")),
        "icons/archive.svg" => Some(icon_bytes!("archive.svg")),
        "icons/history.svg" => Some(icon_bytes!("history.svg")),
        "icons/diff.svg" => Some(icon_bytes!("diff.svg")),
        "icons/alert-circle.svg" | "icons/circle-alert.svg" => Some(icon_bytes!("alert-circle.svg")),
        "icons/more-horizontal.svg" | "icons/ellipsis.svg" => Some(icon_bytes!("more-horizontal.svg")),
        "icons/external-link.svg" => Some(icon_bytes!("external-link.svg")),
        "icons/split-horizontal.svg" => Some(icon_bytes!("split-horizontal.svg")),
        "icons/trash.svg" | "icons/trash-2.svg" => Some(icon_bytes!("trash.svg")),
        "icons/eraser.svg" => Some(icon_bytes!("eraser.svg")),
        "icons/shield-check.svg" => Some(icon_bytes!("shield-check.svg")),
        "icons/shield-alert.svg" => Some(icon_bytes!("shield-alert.svg")),
        "icons/arrow-left.svg" => Some(icon_bytes!("arrow-left.svg")),
        "icons/arrow-right.svg" => Some(icon_bytes!("arrow-right.svg")),
        "icons/arrow-up.svg" => Some(icon_bytes!("arrow-up.svg")),
        "icons/arrow-left-right.svg" => Some(icon_bytes!("arrow-left-right.svg")),
        "icons/settings.svg" => Some(icon_bytes!("settings.svg")),
        "icons/home.svg" => Some(icon_bytes!("home.svg")),
        "icons/hard-drive.svg" => Some(icon_bytes!("hard-drive.svg")),
        "icons/maximize-panel.svg" => Some(icon_bytes!("maximize-panel.svg")),
        "icons/minimize-panel.svg" => Some(icon_bytes!("minimize-panel.svg")),
        "icons/git-repo.svg" => Some(icon_bytes!("git-repo.svg")),
        "icons/tag.svg" => Some(icon_bytes!("tag.svg")),
        "icons/info.svg" => Some(icon_bytes!("info.svg")),
        "icons/close-circle.svg" | "icons/circle-x.svg" => Some(icon_bytes!("close-circle.svg")),
        "icons/copy.svg" => Some(icon_bytes!("copy.svg")),
        "icons/eye.svg" => Some(icon_bytes!("eye.svg")),
        "icons/eye-off.svg" => Some(icon_bytes!("eye-off.svg")),
        "logo.svg" => Some(include_bytes!("../assets/logo.svg")),
        _ => None,
    }
}

impl AssetSource for GlesAssetSource {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        Ok(lookup_icon(path).map(|bytes| {
            let clean = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
            Cow::Borrowed(clean)
        }))
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        if path.is_empty() || path == "icons" || path == "icons/" {
            Ok(vec![
                "icons/files.svg",
                "icons/search.svg",
                "icons/git-branch.svg",
                "icons/git-commit.svg",
                "icons/git-merge.svg",
                "icons/blocks.svg",
                "icons/folder.svg",
                "icons/folder-open.svg",
                "icons/folder-plus.svg",
                "icons/file.svg",
                "icons/file-plus.svg",
                "icons/panel-left.svg",
                "icons/panel-bottom.svg",
                "icons/terminal.svg",
                "icons/sun.svg",
                "icons/moon.svg",
                "icons/command.svg",
                "icons/minus.svg",
                "icons/plus.svg",
                "icons/x.svg",
                "icons/square.svg",
                "icons/restore.svg",
                "icons/chevron-right.svg",
                "icons/chevron-down.svg",
                "icons/chevron-up.svg",
                "icons/chevron-left.svg",
                "icons/refresh.svg",
                "icons/undo.svg",
                "icons/check.svg",
                "icons/check-square.svg",
                "icons/square-unchecked.svg",
                "icons/cloud-upload.svg",
                "icons/cloud-download.svg",
                "icons/sync.svg",
                "icons/archive.svg",
                "icons/history.svg",
                "icons/diff.svg",
                "icons/alert-circle.svg",
                "icons/more-horizontal.svg",
                "icons/external-link.svg",
                "icons/split-horizontal.svg",
                "icons/trash.svg",
                "icons/eraser.svg",
                "icons/shield-check.svg",
                "icons/shield-alert.svg",
                "icons/arrow-left.svg",
                "icons/arrow-right.svg",
                "icons/arrow-up.svg",
                "icons/arrow-left-right.svg",
                "icons/settings.svg",
                "icons/home.svg",
                "icons/hard-drive.svg",
                "icons/maximize-panel.svg",
                "icons/minimize-panel.svg",
                "icons/git-repo.svg",
                "icons/tag.svg",
                "icons/info.svg",
                "icons/close-circle.svg",
                "icons/copy.svg",
                "icons/eye.svg",
                "icons/eye-off.svg",
            ]
            .into_iter()
            .map(SharedString::from)
            .collect())
        } else {
            Ok(Vec::new())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_svg_icons_are_valid_utf8_without_bom() {
        let src = GlesAssetSource;
        let list = src.list("icons").unwrap();
        assert!(list.len() >= 60);
        for path in list {
            let bytes = src
                .load(&path)
                .unwrap()
                .unwrap_or_else(|| panic!("missing icon: {path}"));
            assert!(
                !bytes.starts_with(b"\xEF\xBB\xBF"),
                "icon {path} must not contain UTF-8 BOM"
            );
            assert!(
                bytes.starts_with(b"<svg"),
                "icon {path} must start with <svg"
            );
            assert!(std::str::from_utf8(&bytes).is_ok(), "icon {path} invalid utf8");
        }
    }
}
