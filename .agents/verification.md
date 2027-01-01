# 验证清单

从仓库根目录运行命令。只改文档时检查链接、命令和暂存内容即可。修改运行时前先关闭正在使用该输出目录的 GlesCode。

## 窗口检查

```powershell
go -C apps/gui vet ./...
.\build.ps1
New-Item -ItemType Directory -Force .cache/demo | Out-Null
go -C apps/gui build -ldflags '-X main.smoke=yes' -o ../../dist/check.exe .
.\dist\check.exe .cache/demo
```

检查 `.cache/window.png` 是否显示真实工作台和正确的目录。测试版约 11 秒后截图并退出。只使用不含敏感信息的样例目录。确认该实例的 Node.js 服务和终端子进程已经退出。

## 工作台检查

```powershell
python -m pip install playwright
python -X utf8 apps/gui/tests/smoke.py
```

[smoke.py](../apps/gui/tests/smoke.py) 使用本机 Edge、简体中文命令名和默认 PowerShell。它创建临时仓库并在仓库内配置测试身份。脚本会验证无文件夹欢迎模式、未信任目录启动弹窗与横幅位置、左侧四图标活动栏、扩展视图与搜索框、标题栏与空白工作区入口、未保存时模拟深浅主题切换、保存、Diff、终端、暂存、提交以及 `glesopen` 参数打开含空格文件，并检查进程退出码。此测试不经过 MyGo 窗口。

手动验证时，在样例仓库中保留一处未保存修改，切换左栏和系统主题，检查焦点、光标、内容及终端配色。确认扩展视图搜索可用、内置 Git 可展示提交历史，且 `Ctrl+,` / 命令面板可正常打开设置与管理工作区信任。

## 打包检查

运行 `.\build.ps1 -Installer`。核对安装包版本、`LICENSE`、`notices`、运行时目录以及 `GlesCode.exe`、`Uninstall.exe` 与 `release\GlesCode-*-setup.exe` 的 PE `.rsrc` 图标资源均已嵌入。在独立测试环境验证安装、启动、退出和卸载。记录实际执行的步骤，区分构建成功和安装测试通过。


### 安装目录与卸载安全

在隔离的 Windows 测试环境运行 `go -C apps/gui test ./... -count=1`。新安装只能选空目录，且目录校验阶段不得残留空目录；原安装目录的覆盖安装以安装清单为依据，不得覆盖未登记的文件，取消 `AddToPath` 或跨目录重装时应同步清理旧 PATH 条目。用临时目录验证 GUI 和 `/S`：安装后分别在根目录、runtime、notices 新建无关文件，卸载时不勾选删除个人数据，确认这些文件、目录与个人数据保留，程序文件及卸载器被清理。再用一个独立测试安装验证明确选择删除个人数据的情况。缺失或不匹配的安装清单必须拒绝卸载并在 UI 中明确显示错误原因；不得用实际用户目录试验。
