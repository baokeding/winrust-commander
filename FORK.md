# WinRust Commander（WinRust 改版）

本仓库基于 [Lemxy/WinRust](https://github.com/Lemxy/WinRust) v0.8.6，保留原项目全部代码、提交历史和许可证（MIT OR Apache-2.0）。
以下是在原版之上增加的功能，代码都在 `plugins/rust-explorer` 和 `plugins/rust-search` 里。

## 新增功能

| 功能 | 用法 | 代码 |
|---|---|---|
| 单窗口左右双栏（类似 Total Commander） | 把 `rust-explorer.exe` 复制为 `rust-commander.exe` 运行，或加 `--dual` | `dual.rs` |
| 双栏快捷键 | Tab 切栏，F5 复制到另一栏，F6 移动，F7 新建文件夹，F8 删除到回收站，Ctrl+U 两栏互换，Ctrl+R 刷新 | `dual.rs` |
| 谁在占用（替代 PowerToys File Locksmith） | 右键 →「谁在占用」，列出占用文件的进程，可结束 | `locksmith.rs` |
| 速览（替代 PowerToys Peek） | 空格或 Ctrl+Space；←→ 切换，Enter 打开，Esc 关闭。图片、系统预览处理器（PDF、Office 等）、文本、图标信息 | `peek.rs` |
| 颜色选取器（替代 PowerToys Color Picker） | 常驻 `--toys`，Win+Shift+C 取色，单击复制 `#RRGGBB`，Shift+单击复制 `rgb()`；`--toys-install` 设为开机启动 | `toys.rs` |
| 调整图片大小（替代 PowerToys Image Resizer） | 右键图片 →「调整图片大小」，7 个预设，另存为「名 (1920x1080).ext」 | `resize.rs` |
| 批量改名（替代 PowerToys PowerRename） | 右键 →「批量改名」，查找替换、正则、实时预览、冲突检查 | `bulkrename.rs` |
| 右键菜单管理 | 右键 →「管理右键菜单…」，列出所有右键扩展（第三方在前），取消勾选即禁用（写入当前用户的 Shell Extensions\\Blocked，资源管理器同样生效），可一键禁用全部第三方 | `menumgr.rs` |
| 侧栏「常去」与「最近文件」 | 常去：按访问次数和时间自动列出最多 6 个文件夹（至少去过 2 次）；最近文件：读 Windows 的最近使用记录，按 全部 / PDF / 图片 / Office / CAD / 程序 分类，按打开时间排序 | `recent.rs` |
| 快速访问「最近」 | 主页上方一行，列出右键「固定到快速访问的『最近』」收进来的文件和文件夹（可一次多选、可移除，存在 starred.txt） | `recent.rs`、`menus.rs` |
| 两栏对调 | 按住一栏标签栏右侧空白处拖到另一栏，两栏连同标签页、文件夹和宽度一起换位；分隔条可拖范围加宽 | `dual.rs` |
| 图标修复与明暗切换 | 两栏同时启动时右栏拿不到系统图标列表，现在先在主线程建好并重试；文件夹名加粗；工具栏太阳/月亮按钮只切换本程序的浅色/深色，记在 commander-theme.txt | `theme.rs`、`ui.rs`、`style.rs` 的 `set_local` |
| 网络（网上邻居） | 侧栏「映射网络驱动器」下面的「网络」：列出局域网电脑（网络发现 + 映射盘所在电脑 + 去过的 `\\电脑\共享`），点电脑列共享（不含 `$` 隐藏共享），点共享进真实路径 | `net.rs` |
| 新建 Word 文档 | 右键「新建」里在「新建文本文件」下面，建空的 .docx，和资源管理器一样 | `desktop.rs` |
| 工具栏新建按钮 | 「删除」右边的「+」：新建文件夹 / 文本文件 / Word 文档，和右键「新建」同一套 | `desktop.rs` 的 `new_menu`、`ui.rs` |
| 打开所在文件夹 | 搜索结果和最近文件列表里，右键「打开所在文件夹」：本栏跳到文件所在文件夹并选中它 | `menus.rs` 的 `MENU_FOLDER` |
| 粘贴文字不再报错 | 剪贴板里只有文字或图片时 Ctrl+V 不做任何事，不再弹「无效的 FORMATETC 结构」 | `actions.rs` 的 `paste` |
| 任务栏右键固定文件（类似跳转列表） | 任务栏程序右键菜单上方列出「已固定」和「最近」文件（按默认打开程序或窗口标题匹配），悬停点图钉固定/取消，点文件直接打开；固定记录在 %APPDATA%\topbar-jump-pins.txt。Commander 打开文件时写入 Windows 最近记录 | `topbar/src/jump.rs`、`appmenu.rs`；`actions.rs` 的 `note_recent` |
| 多词搜索（类似 File+ / Everything） | 输入多个词、不分顺序；词可以出现在上级文件夹名里，但至少一个在文件名里 | `rust-search/src/main.rs`、`finding.rs` |

## 构建

```powershell
cargo build --release -p rust-explorer          # target\release\rust-explorer.exe
cd plugins\rust-search; cargo build --release   # 索引服务 rs.exe
```

注意：WinRust 的自动更新在原项目发新版本时会把已安装的 `rs.exe` 换回原版，需要重新替换；任务栏 `topbar.exe` 同理（`cargo build --release -p topbar`）。
