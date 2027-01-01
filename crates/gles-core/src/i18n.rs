//! 简体中文界面文案常量与命令元数据，集中管理以保持工作台与安装程序一致。

pub const WELCOME_SUBTITLE: &str = "打开项目文件夹或新建文件以开始";
pub const TRUST_DIALOG_TITLE: &str = "是否信任此文件夹中的文件的作者？";
pub const TRUST_DIALOG_BODY: &str =
    "GlesCode 提供保护工作区安全的受限模式。信任此文件夹后将启用语言服务器、WASM 扩展及工作区任务。";
pub const TRUST_ACCEPT: &str = "是，我信任作者";
pub const TRUST_DECLINE: &str = "否，我不信任";
pub const RESTRICTED_BANNER: &str = "受限模式：部分自动化扩展与语言服务功能已禁用";

pub const SIDEBAR_EXPLORER: &str = "资源管理器";
pub const SIDEBAR_SEARCH: &str = "搜索";
pub const SIDEBAR_SCM: &str = "源代码管理";
pub const SIDEBAR_EXTENSIONS: &str = "扩展 (Zed WASM)";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommandId {
    OpenFolder,
    OpenFile,
    NewUntitledFile,
    SaveFile,
    SaveAll,
    CloseTab,
    QuickOpen,
    FindInFiles,
    FindInFile,
    ShowExplorer,
    ShowSearch,
    ShowScm,
    ShowExtensions,
    ToggleSidebar,
    TogglePanel,
    ToggleTerminal,
    NewTerminal,
    SplitTerminal,
    KillTerminal,
    ToggleTheme,
    OpenSettings,
    ManageWorkspaceTrust,
    GitInit,
    GitStageAll,
    GitUnstageAll,
    GitDiscardAll,
    GitCommit,
    GitRefresh,
    GitPull,
    GitPush,
    GitSync,
    GitStash,
    ToggleDiffMode,
    ShowCommandPalette,
}

#[derive(Debug, Clone, Copy)]
pub struct CommandMeta {
    pub id: CommandId,
    pub label: &'static str,
    pub shortcut: &'static str,
    pub category: &'static str,
}

pub const COMMANDS: &[CommandMeta] = &[
    CommandMeta {
        id: CommandId::OpenFolder,
        label: "打开文件夹",
        shortcut: "Ctrl+K Ctrl+O",
        category: "文件",
    },
    CommandMeta {
        id: CommandId::OpenFile,
        label: "打开文件",
        shortcut: "Ctrl+O",
        category: "文件",
    },
    CommandMeta {
        id: CommandId::NewUntitledFile,
        label: "新建文件",
        shortcut: "Ctrl+N",
        category: "文件",
    },
    CommandMeta {
        id: CommandId::SaveFile,
        label: "保存",
        shortcut: "Ctrl+S",
        category: "文件",
    },
    CommandMeta {
        id: CommandId::SaveAll,
        label: "全部保存",
        shortcut: "Ctrl+Shift+S",
        category: "文件",
    },
    CommandMeta {
        id: CommandId::CloseTab,
        label: "关闭当前标签页",
        shortcut: "Ctrl+W",
        category: "视图",
    },
    CommandMeta {
        id: CommandId::QuickOpen,
        label: "转到文件",
        shortcut: "Ctrl+P",
        category: "导航",
    },
    CommandMeta {
        id: CommandId::FindInFiles,
        label: "全局搜索",
        shortcut: "Ctrl+Shift+F",
        category: "搜索",
    },
    CommandMeta {
        id: CommandId::FindInFile,
        label: "在当前文件中查找",
        shortcut: "Ctrl+F",
        category: "编辑",
    },
    CommandMeta {
        id: CommandId::ShowExplorer,
        label: "显示资源管理器",
        shortcut: "Ctrl+Shift+E",
        category: "视图",
    },
    CommandMeta {
        id: CommandId::ShowSearch,
        label: "显示搜索",
        shortcut: "Ctrl+Shift+F",
        category: "视图",
    },
    CommandMeta {
        id: CommandId::ShowScm,
        label: "显示源代码管理",
        shortcut: "Ctrl+Shift+G",
        category: "视图",
    },
    CommandMeta {
        id: CommandId::ShowExtensions,
        label: "显示扩展",
        shortcut: "Ctrl+Shift+X",
        category: "视图",
    },
    CommandMeta {
        id: CommandId::ToggleSidebar,
        label: "切换侧栏",
        shortcut: "Ctrl+B",
        category: "视图",
    },
    CommandMeta {
        id: CommandId::TogglePanel,
        label: "切换面板",
        shortcut: "Ctrl+J",
        category: "视图",
    },
    CommandMeta {
        id: CommandId::ToggleTerminal,
        label: "切换终端",
        shortcut: "Ctrl+`",
        category: "终端",
    },
    CommandMeta {
        id: CommandId::NewTerminal,
        label: "新建终端",
        shortcut: "Ctrl+Shift+`",
        category: "终端",
    },
    CommandMeta {
        id: CommandId::SplitTerminal,
        label: "拆分终端",
        shortcut: "",
        category: "终端",
    },
    CommandMeta {
        id: CommandId::KillTerminal,
        label: "终止当前终端",
        shortcut: "",
        category: "终端",
    },
    CommandMeta {
        id: CommandId::ToggleTheme,
        label: "切换深浅主题",
        shortcut: "深/浅色",
        category: "首选项",
    },
    CommandMeta {
        id: CommandId::OpenSettings,
        label: "打开设置",
        shortcut: "Ctrl+,",
        category: "首选项",
    },
    CommandMeta {
        id: CommandId::ManageWorkspaceTrust,
        label: "管理工作区信任",
        shortcut: "",
        category: "工作区",
    },
    CommandMeta {
        id: CommandId::GitInit,
        label: "Git: 初始化仓库",
        shortcut: "",
        category: "Git",
    },
    CommandMeta {
        id: CommandId::GitStageAll,
        label: "Git: 暂存所有更改",
        shortcut: "",
        category: "Git",
    },
    CommandMeta {
        id: CommandId::GitUnstageAll,
        label: "Git: 取消暂存所有更改",
        shortcut: "",
        category: "Git",
    },
    CommandMeta {
        id: CommandId::GitDiscardAll,
        label: "Git: 放弃所有更改",
        shortcut: "",
        category: "Git",
    },
    CommandMeta {
        id: CommandId::GitCommit,
        label: "Git: 提交已暂存的更改",
        shortcut: "Ctrl+Enter",
        category: "Git",
    },
    CommandMeta {
        id: CommandId::GitRefresh,
        label: "Git: 刷新状态",
        shortcut: "",
        category: "Git",
    },
    CommandMeta {
        id: CommandId::GitPull,
        label: "Git: 拉取 (Pull)",
        shortcut: "",
        category: "Git",
    },
    CommandMeta {
        id: CommandId::GitPush,
        label: "Git: 推送 (Push)",
        shortcut: "",
        category: "Git",
    },
    CommandMeta {
        id: CommandId::GitSync,
        label: "Git: 同步更改",
        shortcut: "",
        category: "Git",
    },
    CommandMeta {
        id: CommandId::GitStash,
        label: "Git: 储藏更改 (Stash)",
        shortcut: "",
        category: "Git",
    },
    CommandMeta {
        id: CommandId::ToggleDiffMode,
        label: "切换并排/内联 Diff 视图",
        shortcut: "",
        category: "视图",
    },
    CommandMeta {
        id: CommandId::ShowCommandPalette,
        label: "命令面板",
        shortcut: "Ctrl+Shift+P",
        category: "视图",
    },
];
