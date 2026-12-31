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

[smoke.py](../apps/gui/tests/smoke.py) 使用本机 Edge、简体中文命令名和默认 PowerShell。它创建临时仓库并在仓库内配置测试身份。脚本会点击标题栏和空白工作区入口，在未保存时模拟深浅主题切换。检查 HOME、SAVE、DIFF、PTY、STAGE 和 COMMIT 六项结果以及进程退出码。此测试不经过 MyGo 窗口。

手动验证时，在样例仓库中保留一处未保存修改，切换左栏和系统主题，检查焦点、光标、内容及终端配色。确认用户扩展商店不可用，内置 Git 仍可展示提交历史。以下命令应返回非零退出码并提示已禁用安装。

```powershell
.\dist\runtime\node.exe dist/runtime/out/server-main.js --install-extension invalid.vsix
```

## 打包检查

运行 `.\build.ps1 -Installer`。核对安装包版本、`LICENSE`、`notices` 和运行时目录。在独立测试环境验证安装、启动、退出和卸载。记录实际执行的步骤，区分构建成功和安装测试通过。
