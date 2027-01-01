# 开发导航

根目录 [AGENTS.md](../AGENTS.md) 是项目协作入口。[项目 README](../README.md) 说明安装、运行和架构概览。

| 修改目标 | 入口 | 如何验证 |
| --- | --- | --- |
| 窗口入口、工作台布局、快捷键与主题 | [main.rs](../apps/gui/src/main.rs)、[workbench.rs](../apps/gui/src/workbench.rs)、[theme.rs](../apps/gui/src/theme.rs) | [窗口检查](verification.md#窗口检查) |
| 纯 Rust 自绘目录/文件选择器 | [folder_picker.rs](../apps/gui/src/folder_picker.rs)、[win32_util.rs](../apps/gui/src/win32_util.rs) | [核心与工作台检查](verification.md#核心与工作台检查) |
| 代码编辑、搜索、Git/Diff、终端与 Zed WASM 扩展 | [crates/](../crates/)、[diff_view.rs](../apps/gui/src/diff_view.rs)、[terminal_view.rs](../apps/gui/src/terminal_view.rs) | [核心与工作台检查](verification.md#核心与工作台检查) |
| 安装/卸载安全引擎与纯 Rust 图形向导 | [crates/gles-installer-core/](../crates/gles-installer-core/)、[setup.rs](../apps/gui/src/bin/setup.rs)、[uninstall.rs](../apps/gui/src/bin/uninstall.rs) | [打包与安装检查](verification.md#打包与安装检查) |
| 构建脚本、PE 图标与许可声明 | [build.ps1](../build.ps1)、[build.rs](../apps/gui/build.rs)、[LICENSE](../LICENSE)、[notices/](../notices/) | [打包与安装检查](verification.md#打包与安装检查) |

个人笔记放在已忽略的 `local/`，临时分析文件放在已忽略的 `.tmp/`。
