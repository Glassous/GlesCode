# 验证清单

从仓库根目录运行命令。修改二进制产物前先关闭正在运行的 GlesCode 实例。

## 核心与工作台检查

```powershell
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

自动化测试覆盖：
- `gles-core`：设置持久化、工作区信任持久化与子目录继承、CLI 含空格文件参数解析、色板与窗口标题。
- `gles-editor`：Rope 文本编辑、CRLF/LF 保留、撤销/重做、页内查找与替换、LSP JSON-RPC 帧解析。
- `gles-search`：临时目录 `.gitignore` 过滤、全局正则/全词搜索、`nucleo` 模糊文件跳转。
- `gles-git`：临时 Git 仓库内验证状态读取、Diff 计算、暂存、提交与提交历史。
- `gles-terminal`：在临时目录拉起真实 Windows ConPTY PowerShell 会话，执行命令并验证输出落盘与进程回收。
- `gles-extensions`：构造本地 Zed 扩展（`extension.toml` + 主题 JSON + WASM 模块），验证 `wasmtime` 校验与主题解析加载。

## 窗口检查

```powershell
.\build.ps1
New-Item -ItemType Directory -Force .cache\demo | Out-Null
.\dist\GlesCode.exe .cache\demo --data-dir .cache\smoke-data --smoke-screenshot .cache\smoke-ready.txt
```

确认 `.cache\smoke-ready.txt` 生成且进程在退出后无残留子进程。手动打开样例仓库时检查：无文件夹欢迎页、未信任弹窗与受限横幅位置、左侧 4 图标活动栏、自绘目录选择器、未保存修改时切换深浅主题保内容、保存、Git Diff、终端命令、暂存与提交。

## 打包与安装检查

运行 `.\build.ps1 -Installer`。核对 `dist\GlesCode.exe`、`dist\Uninstall.exe` 与 `release\GlesCode-0.2.0-win-x64-setup.exe` 的 PE 图标资源已嵌入，且不再包含任何 `runtime/` 或 `node.exe`。

### 安装目录与卸载安全

`cargo test -p gles-installer-core` 在隔离注册表与临时目录中自动验证：空目录校验不残留目录、拒绝路径穿越与 Windows 别名、覆盖安装不破坏无关文件、取消 `AddToPath` 清理旧 PATH、卸载保留无关文件与个人数据、无清单或清单不匹配时拒绝卸载。不得使用真实用户目录做破坏性试验。
