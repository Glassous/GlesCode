# 架构与维护

## 应用边界

仓库采用纯 Rust Cargo Workspace：
- `crates/` 存放不依赖 GUI 的核心能力（配置、工作区信任、编辑器文本模型与 LSP、ripgrep 全局搜索、Git 与 Diff、ConPTY 终端仿真、Zed WASM 扩展管理、Windows 安装卸载安全引擎）。
- `apps/gui/` 存放基于 `gpui 0.3` + `gpui-component 1.2`（均为 Apache-2.0 许可）的 Windows 原生 GPU 渲染主程序、自绘目录选择器以及纯 Rust 图形安装/卸载程序。
- 根目录 `build.ps1` 负责构建 `dist/GlesCode.exe`、`dist/Uninstall.exe` 与 `release/GlesCode-*-win-x64-setup.exe`，完全不再依赖 Code OSS、WebView2、Node.js 或 Go。

## 启动与生命周期

1. `apps/gui/src/main.rs` 解析启动参数（无参数欢迎模式、文件夹路径、单文件路径含空格），并将当前进程绑定至带 `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` 的 Windows Job Object，保证退出时自动回收所有 ConPTY 终端与语言服务器子进程。
2. 设置文件（`settings.json`）与工作区信任清单（`trusted-workspaces.json`）持久化在 `%LOCALAPPDATA%\GlesCode\`，支持跨启动保留主题、字号、最近打开项目和信任状态。
3. 打开未信任文件夹时弹出模态确认框，选择受限模式后在标题栏正下方固定展示受限横幅，确保不会遮挡标题栏或原生窗口控制按钮。

## 界面与扩展约定

- 左侧固定 48px 活动栏仅保留 4 个入口（资源管理器、全局搜索、源代码管理、Zed WASM 扩展），左下角保持精简。
- 现代深色（`#15181E` / `#1D2129` / `#71DFCD`）与现代浅色（`#FAF9F6` / `#F0EFEA` / `#1758A8`）色板统一由 `gles-core::theme::GlesPalette` 定义，并通过 `apps/gui/src/theme.rs` 同步至 `gpui-component` 主题系统。
- 扩展系统采用纯 Zed WASM 生态（`extension.toml` + 主题 JSON + `wasmtime` 沙箱校验 + Zed 官方扩展索引离线降级查询），不耦合 Open VSX 或 Node.js 扩展宿主。
- 目录和文件选择统一使用 `apps/gui/src/folder_picker.rs` 纯 Rust GPUI 自绘选择器，保持与编辑器主界面一致的深浅主题与快捷键。
