# GlesCode

GlesCode 是面向 Windows 的 **100% 纯 Rust 原生轻量代码编辑器**，基于最新稳定版 **Rust 1.101+** 与 Zed 开源的 **GPUI（DirectX 11 + DirectWrite）** GPU 加速渲染框架构建，适合在本地项目中快速审查变更、编辑代码、运行命令并提交 Git。当前版本为 **0.2.0 纯 Rust 原生版**，支持 Windows x64。

**零 Code OSS、零 WebView2、零 Electron、零 Node.js** —— 单个原生可执行文件即可启动运行。文件、搜索、Git 与扩展（Zed WASM 生态）共用左侧精简活动栏，中央多标签页用于代码编辑（内置 20+ 语言 Tree-sitter 高亮）和并排/内联 Diff 对比，底部集成 Windows ConPTY 终端。界面默认使用简体中文，深浅主题跟随系统，内置纯 Rust 自绘目录选择器与纯 Rust 图形安装/卸载程序。

## 仓库结构

按核心库与应用划分 Cargo Workspace。将来需要终端界面或移动端时，可分别增加 `apps/tui/` 或其他前端并复用 `crates/`。

| 路径 | 内容 |
| --- | --- |
| [crates/gles-core/](crates/gles-core/) | 设置持久化、工作区信任存储、GlesCode 深浅色板、CLI 解析与中文命令表 |
| [crates/gles-editor/](crates/gles-editor/) | Rope 文本模型、撤销重做、语言检测、页内查找替换与原生 LSP 客户端 |
| [crates/gles-search/](crates/gles-search/) | 基于 ripgrep 核心的全局搜索替换与 nucleo 模糊文件跳转 |
| [crates/gles-git/](crates/gles-git/) | Git 状态、暂存/取消暂存/提交/历史与 imara-diff 并排/内联计算 |
| [crates/gles-terminal/](crates/gles-terminal/) | Windows ConPTY (`portable-pty`) + `alacritty_terminal` 终端仿真 |
| [crates/gles-extensions/](crates/gles-extensions/) | 纯 Zed WASM 扩展生态（`extension.toml`、主题加载、`wasmtime` 沙箱与 Zed 扩展索引） |
| [crates/gles-installer-core/](crates/gles-installer-core/) | Windows 安装/卸载安全引擎（清单、防重解析点、回滚、注册表、PATH、快捷方式） |
| [apps/gui/](apps/gui/) | Windows 纯 Rust GPUI 桌面应用、自绘目录选择器以及图形安装/卸载程序 |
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
| 页内查找与替换 | `Ctrl+F` |
| 查看 Git 变更与 Diff | `Ctrl+Shift+G`，点击变更文件打开 Diff |
| 浏览与安装 Zed WASM 扩展 | `Ctrl+Shift+X` |
| 打开或收起终端 | `Ctrl+反引号` |
| 打开设置与工作区信任 | `Ctrl+,` |
| 打开命令面板 | `Ctrl+Shift+P` |

## 从源码构建

在 Windows x64 上准备 **Rust 1.101.0+**（MSVC 工具链与 Windows 10/11 SDK），在仓库根目录运行：

```powershell
.\build.ps1
.\dist\GlesCode.exe .
```

运行 `.\build.ps1 -Installer` 可直接编译纯 Rust GPUI 图形安装向导与卸载程序，并在 `release\` 生成 `GlesCode-0.2.0-win-x64-setup.exe` 与 `SHA256.txt`（无需 Inno Setup 或任何外部打包工具）。

## 开发与测试

```powershell
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

详见 [架构说明](.agents/architecture.md) 和 [验证清单](.agents/verification.md)。

## 许可证

GlesCode 的原创代码采用 [MIT 许可证](LICENSE)。第三方 Rust 组件（含 Apache-2.0 许可的 GPUI 与 GPUI Kit）遵循各自的许可条款，详见 [notices](notices/)。
