# 架构与维护

## 应用边界

仓库采用纯 Rust Cargo Workspace：
- `crates/` 存放不依赖 GUI 的核心能力（配置与色板、工作区信任、增量 Rope 文档模型与原生 LSP 客户端、本地词语补全、ripgrep 全局搜索、Git 状态/Diff 与行号区变更计算、ConPTY 终端仿真、Zed WASM 扩展管理、Windows 安装卸载安全引擎）。
- `apps/gui/` 存放基于 `gpui 0.3` + `gpui-component 1.2`（均为 Apache-2.0 许可）的 Windows 原生 GPU 渲染主程序、克制动效引擎、GPU 自绘小地图、统一关闭保护与自绘目录选择器。
- `apps/installer/` 存放独立轻量的纯 Rust Win32 + Direct2D/DirectWrite 图形安装/卸载向导（`GlesCodeSetup`、`Uninstall`）及 BCJ + Zstd PE Overlay 打包工具（`gles-pack`），与主程序解耦以显著压缩安装器、卸载器与安装包体积，并采用原生 COM `IShellLinkW` 实现亚秒级安装。
- 根目录 `build.ps1` 负责构建 `dist/GlesCode.exe`、`dist/Uninstall.exe` 与 `release/GlesCode-*-win-x64-setup.exe`，完全不依赖 Code OSS、WebView2、Node.js 或 Go。

## 启动、安全与关闭保护

1. `apps/gui/src/main.rs` 解析启动参数（无参数欢迎模式、文件夹路径、单文件路径含空格），并将当前进程绑定至带 `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` 的 Windows Job Object，保证退出时自动回收所有 ConPTY 终端与语言服务器子进程；同时注册 Windows 标准编辑器快捷键（多光标、行操作、注释、`Ctrl+Space`、`F12`）。
2. 设置文件（`settings.json`）与工作区信任清单（`trusted-workspaces.json`）持久化在 `%LOCALAPPDATA%\GlesCode\`，旧版设置文件可通过 `#[serde(default)]` 无缝迁移。
3. 打开未信任文件夹时弹出模态确认框，受限模式下在标题栏下方展示受限横幅并严格禁止启动任何 LSP 进程；撤销信任、切换项目或关闭窗口时，立即关闭全部语言服务器并清空诊断。
4. `apps/gui/src/workbench/close_guard.rs` 统一接管单标签关闭、`Ctrl+W`、批量关闭、切换工作区与窗口关闭，对未保存文档逐个弹窗确认；保存失败时保留修改与脏标记并中止关闭，按 `Esc`/取消时精确恢复原标签、光标与焦点。

## 界面、动效与编辑体验约定

- **品牌与色板**：采用六角 `G` 几何品牌图标（`apps/gui/assets/logo.svg`、`apps/gui/assets/icon.ico` 含 16–256px 七档清晰图标与 `apps/gui/src/brand.rs`）。深色主题升级为「墨灰雾蓝」（`#121419` / `#191C23` / `#E2E7F0` / `#91BAFF` / `#C7ABFF` / `#A7CCF4` / `#68A8FF` / `#F07575`），通过 `Theme::update(cx, ...)` 同步至 GPUI Base/Component 语义层与语法高亮表，确保所有正文与高亮对比度满足 WCAG AA。
- **克制动效**：`apps/gui/src/motion.rs` 统一管理缓动曲线与时长（悬停 120ms、浮层 200ms + 4px、侧栏/面板 280ms、Toast 200ms 淡入淡出）。检测 Windows `SPI_GETCLIENTAREAANIMATION` 并结合设置项联动 `cx.set_reduce_motion`，减少动态效果模式下零位移、零惯性、无残留遮挡。
- **编辑与导航**：
  - 文档热路径由 `InputEditsEvent` 驱动增量版本更新与零分配脏状态检测，避免按键拷贝全文。
  - `apps/gui/src/workbench/breadcrumbs.rs` 与 `tabs.rs` 提供文件面包屑与兄弟文件快切、同目录提示、标签拖拽重排、右键菜单及 `Ctrl+Shift+T` 恢复最近关闭标签。
  - `apps/gui/src/workbench/find_replace.rs`、`git_gutter.rs` 与 `apps/gui/src/minimap.rs` 实现查找替换高对比度着色、行号区三色 Git 标记与基于 `DisplayMap` 缓存的 GPU 小地图（默认开启，拖拽仅滚动视口不改变光标选区）。
  - `apps/gui/src/workbench/lsp_bridge.rs` 以工作区为作用域复用语言服务器实例，内置过期版本拦截、请求取消（`$/cancelRequest`）、跨文件跳转自动展开折叠块，以及零依赖本地词语补全兜底。
- **扩展与自绘控件**：扩展系统采用纯 Zed WASM 生态，完整保留外部主题语法与语义字段；目录/文件选择统一使用 `apps/gui/src/folder_picker.rs` 纯 Rust GPUI 自绘选择器。
