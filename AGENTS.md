# GlesCode 开发约定

GlesCode 是独立的 Windows 轻量编辑器，采用 **100% 纯 Rust + GPUI** 原生 GPU 渲染实现，彻底剔除 Code OSS、WebView2、Electron、Node.js 与 Go 运行时。保留代码编辑、文件搜索、内置 Git、并排/内联 Diff、ConPTY 集成终端、工作区安全信任、纯 Rust 自绘目录选择器、纯 Rust 图形安装/卸载程序以及纯 Zed WASM 扩展生态。

- 按应用与核心库组织源码：跨前端核心库位于 `crates/`，Windows 原生 GUI 及安装/卸载程序位于 `apps/gui/`。Cargo 命令从仓库根目录执行（如 `cargo test --workspace`）。
- 开始前查看 `git status --short --branch`，保留已有改动。用户文档和项目说明使用简体中文。
- 先读 [.agents/README.md](.agents/README.md) 选择相关指引。只改仓库内的源文件。
- 修改启动、Git、终端或安装/卸载流程时，在临时仓库与隔离注册表验证。不要对用户工作区自动确认信任、执行测试提交或重置文件。
- 提交前检查暂存差异。不要提交本地令牌、测试截图、临时分析目录（`.tmp/`）、下载缓存、可执行文件或用户路径。第三方声明保留原文。
