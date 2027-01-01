# GlesCode 开发约定

GlesCode 是独立的 Windows 轻量编辑器。保留代码编辑、文件搜索、内置 Git、Diff、终端以及 Open VSX 扩展商店与本地 VSIX 安装。首版使用 MyGo、WebView2、Code OSS Web 和随包 Node.js，不引入 Electron 或 Codex 集成。

- 按应用组织源码。Windows GUI 位于 `apps/gui/`，Go 命令从仓库根目录使用 `go -C apps/gui`。
- 开始前查看 `git status --short --branch`，保留已有改动。用户文档和项目说明使用简体中文。
- 先读 [.agents/README.md](.agents/README.md) 选择相关指引。只改仓库内的源文件，构建脚本会覆盖运行时目录。
- 修改启动、Git 或终端流程时，在临时仓库验证。不要对用户工作区自动确认信任、执行测试提交或重置文件。
- 提交前检查暂存差异。不要提交本地令牌、测试截图、下载缓存、可执行文件或用户路径。第三方声明保留原文。
