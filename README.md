# GlesCode

GlesCode 是面向 Windows 的轻量代码编辑器，适合在本地项目中审查变更、微调代码、运行命令并提交 Git。当前版本为 **0.1.0 架构预览版**，支持 Windows x64。

文件、搜索和 Git 共用左栏，中央标签页用于编辑和查看 Diff，底部集成终端。界面默认使用简体中文，深浅主题跟随系统。GlesCode 独立运行，无需安装 Electron、Node.js 或 Codex。

## 仓库结构

按应用划分目录，当前仅实现 Windows GUI。将来需要 Android 或终端界面时，可分别增加 `apps/android/` 和 `apps/tui/`。有实际复用需求后再提取公共模块。

| 路径 | 内容 |
| --- | --- |
| [apps/gui/](apps/gui/) | Windows 桌面应用、独立 Go 模块和安装脚本 |
| [apps/gui/workbench/](apps/gui/workbench/) | Code OSS Web 适配、主题和界面样式 |
| [apps/gui/tests/](apps/gui/tests/) | 使用临时 Git 仓库的端到端测试 |
| [build.ps1](build.ps1) | 从仓库根目录构建 Windows GUI |
| [.agents/](.agents/) | 开发约定、架构说明与验证步骤 |

## 快速开始

运行环境需要 Microsoft Edge WebView2 Runtime。使用 Git 功能还需安装 Git，提交前请配置 Git 用户名和邮箱。

已有安装包时，运行 `GlesCode-0.1.0-win-x64.exe`，从开始菜单启动并选择本地文件夹。源码仓库不含安装包，可按下方步骤构建。

| 操作 | 快捷键或入口 |
| --- | --- |
| 浏览文件 | Ctrl+Shift+E |
| 全局搜索 | Ctrl+Shift+F |
| 查看 Git 变更 | Ctrl+Shift+G，点击变更文件打开 Diff |
| 打开或收起终端 | Ctrl+反引号 |
| 打开命令面板 | Ctrl+Shift+P |

空白编辑区可直接跳转文件、搜索项目、查看 Git 更改或打开终端。标题栏右侧可以切换侧栏、终端和命令面板。

如果项目处于受限模式，仅对你信任的目录选择 **管理 → 信任**。关闭窗口前请保存修改，退出会结束本次启动的服务和终端进程。

## 从源码构建

在 Windows x64 上准备 Go 1.27.3 或启用 Go 工具链自动下载，并确保 PowerShell 和 `tar.exe` 可用。在仓库根目录运行以下命令。

```powershell
.\build.ps1
.\dist\GlesCode.exe .
```

首次构建会下载并校验 [VSCodium REH Web 1.143.17232](https://github.com/VSCodium/vscodium/releases/tag/1.143.17232)。运行时需将 `dist\runtime` 保留在可执行文件旁。安装 Inno Setup 6 后，运行 `.\build.ps1 -Installer` 可在 `release\` 生成安装包。

## 开发与测试

MyGo 负责 Windows 窗口和进程管理，WebView2 展示 Code OSS Web 工作台，随包 Node.js 提供文件访问、内置 Git 和终端服务。详见[架构说明](.agents/architecture.md)和[开发导航](.agents/README.md)。

运行 `go -C apps/gui vet ./...` 检查 Go 代码。构建后，安装 Python Playwright 并使用本机 Edge 运行 `python -X utf8 apps/gui/tests/smoke.py`，在临时仓库中验证中文导航、主题切换、保存、Diff、终端、暂存和提交。桌面窗口和安装程序另见[验证清单](.agents/verification.md)。

## 预览版限制

- 当前支持本地盘符目录。每次启动使用随机本机端口，工作区信任状态、偏好和标签页可能无法跨启动保留。服务数据位于 `%LOCALAPPDATA%\GlesCode\server`。
- 保留必要的内置组件，禁用用户扩展安装。未匹配的上游消息、部分安装错误提示和外部工具输出可能使用英文，扩展限制尚未覆盖全部加载途径。
- 安装包未签名。远程认证、推拉、冲突合并、多窗口、异常退出恢复、安装卸载流程尚未全面验证。

## 许可证

GlesCode 的原创代码采用 [MIT 许可证](LICENSE)。第三方组件遵循各自的许可条款，详见 [notices](notices/) 和运行时各依赖目录。
