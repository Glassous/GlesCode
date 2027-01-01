# 架构与维护

## 应用边界

[Windows GUI](../apps/gui/) 的 Go 依赖和安装脚本归该应用所有。`workbench/` 存放工作台适配，`tests/` 存放端到端测试。根目录的 `build.ps1` 保留 Windows 构建入口，缓存和输出继续使用根目录的 `.cache/`、`dist/` 和 `release/`。

后续客户端可在 `apps/` 下独立管理依赖和构建流程。不要让 Android 或 TUI 依赖 Windows 窗口、WebView2 或桌面安装器。

## 打开本地项目

1. MyGo 从启动参数或纯 MyGo 原生图形化文件夹选择器（`apps/gui/folderpicker/`，基于 `mygo/ui` GPU 渲染）获取项目目录。Go 将 Windows 路径转换为带前导斜杠的 URL 参数，避免工作台把盘符识别为协议。
2. Go 启动随包 Node.js，监听 `127.0.0.1` 的随机端口。服务输出实际端口后，WebView2 使用本次连接令牌加载工作台。不要记录完整连接 URL。
3. 工作台渲染文件树、编辑器和 Diff。Node.js 承载本地文件访问、内置扩展和终端。Git 使用系统安装的 Git 程序。
4. 窗口关闭后，Go 关闭 Windows Job Object，回收服务和其子进程。修改启动流程时保留失败清理、同源导航限制和工作区信任检查。

## 界面约定

文件、搜索、Git 与扩展共用左侧活动栏，左下角账户与设置图标保持隐藏精简（通过受限横幅、`Ctrl+,` 或命令面板进入设置与工作区信任管理）。编辑器和 Diff 使用中央标签页，终端在底部。主题默认跟随系统。切换面板和主题时应保留当前编辑内容与光标位置。

修改配置默认值用 `workspace.js`，调整视觉样式用 `workspace.css`。扩展商店沿用上游 Open VSX 配置并支持本地 VSIX 安装，同时在 `adapt.mjs` 中关闭服务端自动联网安装语言包，防止离线时阻塞扩展注册。保留内置 Git 及其依赖。

## 简体中文和自定义入口

`shell.js` 通过工作台命令服务执行首页与标题栏操作；`workspace.js` 将 `glesopen` 转为 Code OSS 原生 `payload openFile` 管线。修改后用真实点击验证，避免拖动层盖住控件。窗口图标复用 `apps/gui/installer/icon.png`；主程序、卸载程序和安装向导的 Windows PE 图标资源由 `apps/gui/tools/syso` 在构建期从 `apps/gui/icon.ico` 生成并嵌入。

`localize.mjs` 在构建时按模块和消息键生成简体中文资源。工作台和内置组件分别读取 `zh-cn/workbench.json` 和 `zh-cn/extensions.json`。工作台缺少译文或占位符不匹配时保留英文，匹配率低于 95% 会中止构建。更新上游时还要检查内置组件宿主入口、Git 命令和测试中的中文标签。

## 运行时升级

- 在独立的干净工作目录验证。更新 `build.ps1` 中的 VSCodium 版本和官方发布包 SHA-256，确认包内 Node.js 版本及许可变化。校验失败时停止构建。
- 检查 `adapt.mjs` 的匹配位置和数量。上游压缩后的标识符可能变化。不要跳过缺失注入点的报错，也不要对已注入的文件重复运行适配脚本。
- 检查浏览器与 Node.js 扩展宿主的分工。当前运行时的可执行内置扩展由 Node.js 加载。重复注册或找不到浏览器入口时，检查两端的扩展清单。
- 按[验证清单](verification.md)复测。升级依赖后同步更新第三方声明和 README 中的版本信息。
