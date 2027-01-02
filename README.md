# GlesCode

GlesCode 是面向 Windows 的 **100% 纯 Rust 原生轻量代码编辑器**，基于稳定版 **Rust 1.101+** 与 Zed 开源的 **GPUI（DirectX 11 + DirectWrite）** GPU 加速渲染框架构建，适合在本地项目中快速阅读代码、编辑多语言项目、查看并排/内联 Diff、运行命令并提交 Git。当前版本为 **0.2.0 纯 Rust 原生版**，支持 Windows x64。

**零 Code OSS、零 WebView2、零 Electron、零 Node.js** —— 单个原生可执行文件即可启动运行。界面采用高对比度「**墨灰雾蓝**」（Ink-Mist Dark）深色与现代浅色双主题（默认跟随系统），配备全新六角 `G` 几何品牌图标、克制舒缓动效（完整支持系统减少动态效果）、文件面包屑导航、可拖拽多标签栏、多光标编辑、语法树代码折叠、行号区 Git 变更标记、右侧 GPU 自绘代码小地图，以及基于标准协议的多语言原生 LSP 接入与零依赖本地词语补全兜底。

## 仓库结构

按核心库与应用划分 Cargo Workspace。将来需要终端界面或移动端时，可分别增加 `apps/tui/` 或其他前端并复用 `crates/`。

| 路径 | 内容 |
| --- | --- |
| [crates/gles-core/](crates/gles-core/) | 设置持久化（含动效/小地图/LSP 组配置）、工作区信任存储、墨灰雾蓝与浅色色板（WCAG 校验）、CLI 解析与中文命令表 |
| [crates/gles-editor/](crates/gles-editor/) | Rope 增量文档模型、零分配脏检测、多语言检测（含 `.h` C/C++ 覆盖）、零依赖本地词语补全与通用原生 LSP 客户端 |
| [crates/gles-search/](crates/gles-search/) | 基于 ripgrep 核心的全局搜索替换与 nucleo 模糊文件跳转 |
| [crates/gles-git/](crates/gles-git/) | Git 状态、暂存/取消暂存/提交/历史、imara-diff 并排/内联计算与编辑器行号区变更标记 |
| [crates/gles-terminal/](crates/gles-terminal/) | Windows ConPTY (`portable-pty`) + `alacritty_terminal` 终端仿真 |
| [crates/gles-extensions/](crates/gles-extensions/) | 纯 Zed WASM 扩展生态（`extension.toml`、主题加载、`wasmparser` 规范校验与 WinHTTP 扩展索引） |
| [crates/gles-installer-core/](crates/gles-installer-core/) | Windows 安装/卸载安全引擎（清单、防重解析点、回滚、BCJ+Zstd 固实归档、PE Overlay、注册表、PATH、原生 COM 快捷方式） |
| [apps/gui/](apps/gui/) | Windows 纯 Rust GPUI 桌面应用、动效引擎、GPU 小地图、关闭保护与自绘目录选择器 |
| [apps/installer/](apps/installer/) | 独立超轻量纯 Rust Win32 + Direct2D/DirectWrite 图形安装/卸载程序及 BCJ+Zstd 打包器 |
| [build.ps1](build.ps1) | 从仓库根目录构建 Windows 可执行文件与安装包 |
| [.agents/](.agents/) | 开发约定、架构说明与验证步骤 |

## 快速开始

无需安装 WebView2 Runtime、Node.js 或 Electron。使用 Git 功能需安装系统 Git，提交前请配置 Git 用户名和邮箱。

已有安装包时，运行 `GlesCode-0.2.0-win-x64-setup.exe` 完成当前用户安装（无需管理员权限，支持 `/S` 静默安装与 `/D=<目录>` 指定位置），再从开始菜单或桌面启动并选择本地文件夹。

| 操作 | 快捷键或入口 |
| --- | --- |
| 浏览文件 | `Ctrl+Shift+E` |
| 快速跳转文件 | `Ctrl+P` |
| 全局搜索与替换 | `Ctrl+Shift+F` |
| 页内查找 / 替换 | `Ctrl+F` / `Ctrl+H` |
| 多光标（选中下一处 / 全部匹配） | `Ctrl+D` / `Ctrl+Shift+L`、`Alt+点击`、`Ctrl+Alt+↑/↓` |
| 切换行注释 / 移动或复制当前行 / 删除行 | `Ctrl+/`、`Alt+↑/↓`、`Shift+Alt+↑/↓`、`Ctrl+Shift+K` |
| 触发代码补全 / 跳转到定义 | `Ctrl+Space` / `F12` |
| 切换关闭标签 / 重新打开刚关闭标签 | `Ctrl+W` / `Ctrl+Shift+T` |
| 切换代码小地图 | 命令面板「切换代码小地图」或设置页（默认开启） |
| 查看 Git 变更与 Diff | `Ctrl+Shift+G`，点击变更文件打开 Diff |
| 浏览与安装 Zed WASM 扩展 | `Ctrl+Shift+X` |
| 打开或收起终端 | `Ctrl+反引号` |
| 打开设置与工作区信任（含 LSP 配置） | `Ctrl+,` |
| 打开命令面板 | `Ctrl+Shift+P` |

## 会话与项目欢迎区

直接启动会恢复上次打开的文件夹、标签顺序、当前文件、光标和滚动位置。启动时指定文件或目录会优先打开指定目标。关闭最后一个标签后，项目欢迎区显示当前目录、Git 状态、常用操作和最近关闭的项目文件。终端在需要时创建，重启后不会恢复进程或执行先前的命令。

关闭窗口时，编辑器把未保存的文本和未命名草稿以明文写入本机用户数据目录的 `sessions.json`，不会自动写回源文件。备份失败会阻止关闭。若重启时原文件已被删除或内容发生变化，编辑器会将备份作为独立草稿打开。主动关闭标签或切换目录时仍会询问如何处理未保存的修改。

## 源代码管理

更改列表默认按内容分配高度。上下拖动列表与源代码管理图之间的分隔线可调整比例，松开后自动记住。双击分隔线恢复自动布局。

在源代码管理侧栏切换列表或目录树，悬停文件可打开、暂存或取消暂存。提交消息支持多行输入，按 `Ctrl+Enter` 提交。没有暂存项时，提交操作会先暂存全部更改。展开源代码管理图中的提交可查看变更文件。点击状态栏分支名可搜索、签出、创建或合并本地分支，旁边的同步按钮显示传入和传出数量。

并排与内联 Diff 的行号旁提供逐行暂存和取消暂存操作。未加入索引、特殊编码或行尾不兼容的文件请使用文件级操作。

## 多语言与本地 LSP 说明

内置 20+ 语言 Tree-sitter 语法高亮与折叠，重点完善 **Rust、Python、JavaScript / JSX、TypeScript / TSX、C 与 C++**（`.h` 头文件支持在状态栏或设置页一键切换 C / C++ 归属）。

GlesCode **不内置语言服务器运行时，也不自动联网下载工具**。可在「设置 → 语言服务 (LSP)」中按需填写本机已安装的语言服务器命令（或点击「填入推荐命令」快速填充 `rust-analyzer`、`pyright-langserver --stdio`、`typescript-language-server --stdio`、`clangd`）：
- 仅在**受信任的工作区**打开匹配语言文件时按需启动，撤销信任、切换项目或关闭窗口时立即终止子进程并清空诊断。
- 未配置、处于受限模式、正在索引或启动失败时，自动无感回退到**零依赖本地词语补全**。

## 从源码构建

在 Windows x64 上准备 **Rust 1.101.0+**（MSVC 工具链与 Windows 10/11 SDK），在仓库根目录运行：

```powershell
.\build.ps1
.\dist\GlesCode.exe .
```

运行 `.\build.ps1 -Installer` 可直接编译纯 Rust 轻量图形安装向导、卸载程序与 BCJ+Zstd 固实打包器，并在 `release\` 生成 `GlesCode-0.2.0-win-x64-setup.exe` 与 `SHA256.txt`（无需 Inno Setup 或任何外部打包工具）。

## 开发与测试

```powershell
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

详见 [架构说明](.agents/architecture.md) 和 [验证清单](.agents/verification.md)。

## 许可证

GlesCode 的原创代码采用 [MIT 许可证](LICENSE)。第三方 Rust 组件（含 Apache-2.0 许可的 GPUI 与 GPUI Kit）遵循各自的许可条款，详见 [notices](notices/)。
