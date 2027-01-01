# 开发导航

根目录 [AGENTS.md](../AGENTS.md) 是项目协作入口。[项目 README](../README.md) 说明安装、运行和当前限制。

| 修改目标 | 入口 | 如何验证 |
| --- | --- | --- |
| 窗口、目录选择、服务启停 | [main_windows.go](../apps/gui/main_windows.go)、[folderpicker/](../apps/gui/folderpicker/) | [窗口检查](verification.md#窗口检查) |
| Code OSS 版本、扩展商店适配、注入点 | [build.ps1](../build.ps1)、[adapt.mjs](../apps/gui/workbench/adapt.mjs) | [运行时升级](architecture.md#运行时升级) |
| 主题、左栏、快捷操作和默认设置 | [shell.js](../apps/gui/workbench/shell.js)、[workspace.js](../apps/gui/workbench/workspace.js)、[workspace.css](../apps/gui/workbench/workspace.css) | [工作台检查](verification.md#工作台检查) |
| 简体中文 | [localize.mjs](../apps/gui/workbench/localize.mjs)、[翻译数据](../apps/gui/workbench/zh-cn/) | [工作台检查](verification.md#工作台检查) |
| 安装/卸载程序、图标资源和许可 | [installer/](../apps/gui/installer/)、[tools/syso/](../apps/gui/tools/syso/)、[LICENSE](../LICENSE)、[notices](../notices/) | [打包检查](verification.md#打包检查) |

个人笔记放在已忽略的 `local/`。影响团队的约定、构建变化或验证步骤直接更新上述文档。
