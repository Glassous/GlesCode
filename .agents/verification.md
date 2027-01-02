# 验证清单

从仓库根目录运行命令。修改二进制产物前先关闭正在运行的 GlesCode 实例。

## 核心与工作台检查

```powershell
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

自动化测试覆盖：
- `gles-core`：设置持久化与旧版配置向后兼容（含 `minimap_enabled`、`motion_preference`、`header_language`、`lsp_servers`）、墨灰雾蓝 WCAG 对比度校验、工作区信任持久化与子目录继承、CLI 参数解析与中文命令表。
- `gles-editor`：Rope 增量编辑与 2 万行大文件性能基线、零分配脏检测、保存失败保留修改与脏状态、CRLF/LF 保留、多语言识别与 `.h` C/C++ 覆盖、零依赖本地词语补全（含中文标识符）、Windows 空格/中文路径 URI 与 UTF-16（含 Emoji 代理对与 CRLF）换算、进程内 Mock LSP 覆盖 6 门重点语言全生命周期（握手、`didOpen`/`didChange`/`didSave`/`didClose`、补全、定义跳转、悬停、诊断、进度、`$/cancelRequest` 与异常断开恢复），以及本机安装 `rust-analyzer` 时的真实临时项目集成测试。
- `gles-search`：临时目录 `.gitignore` 过滤、全局正则/全词搜索、`nucleo` 模糊文件跳转。
- `gles-git`：临时 Git 仓库内状态读取、Diff 计算、行号区增删改标记计算、暂存、提交与提交历史。
- `gles-terminal`：在临时目录拉起真实 Windows ConPTY PowerShell 会话，执行命令并验证输出落盘与进程回收。
- `gles-extensions`：构造本地 Zed 扩展（`extension.toml` + 扩展主题 JSON 语义/语法字段 + WASM 模块），验证 `wasmparser` 规范校验与完整主题字段保留。
- `glescode-gui`：关闭保护状态机队列、墨灰雾蓝语法高亮表、7 档尺寸 Windows `.ico` 图标与全部 SVG 校验、动效引擎与减少动态效果、小地图大文件映射与采样、面包屑拆分、多标签重排与重名提示、查找命中验证、LSP 受限与未配置边界及本地补全兜底、内置 19 门 Tree-sitter 语法高亮及 SQL/C# 专用词法高亮与折叠。

## 窗口与视觉检查

```powershell
.\build.ps1
New-Item -ItemType Directory -Force .cache\demo | Out-Null
.\dist\GlesCode.exe .cache\demo --data-dir .cache\smoke-data --smoke-screenshot .cache\smoke-ready.txt
```

确认 `.cache\smoke-ready.txt` 生成且包含 `GPUI_WINDOW_READY`，进程退出后无残留子进程。

人工体验验证要点：
- **启动与外观**：首次默认跟随系统，切换浅色与「墨灰雾蓝」深色检查对比度、六角 `G` 图标及 960×600 窄窗不重叠。
- **关闭保护**：修改文件后测试标签关闭按钮、`Ctrl+W`、批量关闭、切项目与窗口关闭；确认「取消/`Esc`」恢复原标签光标，制造只读/目录保存失败确认修改保留。
- **动效与导航**：测试侧栏/终端面板展开收起、命令面板弹出/关闭、切换系统或设置「减少动态效果」；测试面包屑切兄弟文件、拖拽重排标签、`Ctrl+Shift+T` 恢复关闭标签。
- **编辑与小地图**：测试 `Ctrl+D`/`Ctrl+Shift+L`/`Alt+点击` 多光标与单次 `Ctrl+Z` 撤销、查找替换及折叠区搜索展开、右侧小地图点击/拖拽仅滚动视口、行号区 Git 标记实时刷新。
- **多语言与 LSP**：测试 `.h` 状态栏一键切换 C/C++；受限模式下确认不启动 LSP 且本地补全可用；信任工作区并在设置页配置本地 LSP 命令后验证诊断、补全、悬停与跨文件 `F12` 跳转，撤销信任或切项目后确认进程终止。

## 打包与安装检查

运行 `.\build.ps1 -Installer`。核对 `dist\GlesCode.exe`、`dist\Uninstall.exe` 与 `release\GlesCode-0.2.0-win-x64-setup.exe` 的 PE 图标资源已嵌入，且不再包含任何 `runtime/` 或 `node.exe`。

### 安装目录与卸载安全

`cargo test -p gles-installer-core` 在隔离注册表与临时目录中自动验证：空目录校验不残留目录、拒绝路径穿越与 Windows 别名、覆盖安装不破坏无关文件、取消 `AddToPath` 清理旧 PATH、卸载保留无关文件与个人数据、无清单或清单不匹配时拒绝卸载。不得使用真实用户目录做破坏性试验。
