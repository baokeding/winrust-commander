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
| 网络（网上邻居） | 侧栏「映射网络驱动器」下面的「网络」：秒开：先显示上次的结果，后台直接问遍整个网段（445 端口 + NetBIOS/mDNS 名字 + 网卡地址，约 1 秒出第一批、5 秒核对完），电脑在前、其他设备在后，关机的电脑保留 30 天；加上映射盘所在电脑和去过的 `\\电脑\共享`。点电脑列共享（不含 `$` 隐藏共享），点共享进真实路径；电脑不在线时直接提示，不卡窗口 | `net.rs` `lan.rs` |
| FTP | 地址栏输入 `ftp://地址:端口` 直接在本栏打开：浏览、打开（下载成临时副本）、双向复制（F5、Ctrl+C / Ctrl+V、拖到另一栏）、改名、新建文件夹、永久删除；全部在后台线程，同名自动加「(2)」不覆盖；用过的 FTP 列在「网络」里，密码只存 Windows 凭据管理器。只支持普通 FTP，不支持 FTPS | `ftp.rs` |
| 新建 Word 文档 | 右键「新建」里在「新建文本文件」下面，建空的 .docx，和资源管理器一样 | `desktop.rs` |
| 工具栏新建按钮 | 「删除」右边的「+」：新建文件夹 / 文本文件 / Word 文档，和右键「新建」同一套 | `desktop.rs` 的 `new_menu`、`ui.rs` |
| 打开所在文件夹 | 搜索结果和最近文件列表里，右键「打开所在文件夹」：本栏跳到文件所在文件夹并选中它 | `menus.rs` 的 `MENU_FOLDER` |
| 粘贴文字不再报错 | 剪贴板里只有文字或图片时 Ctrl+V 不做任何事，不再弹「无效的 FORMATETC 结构」 | `actions.rs` 的 `paste` |
| 任务栏右键固定文件（类似跳转列表） | 任务栏程序右键菜单上方列出「已固定」和「最近」文件（按默认打开程序或窗口标题匹配），悬停点图钉固定/取消，点文件直接打开；固定记录在 %APPDATA%\topbar-jump-pins.txt。Commander 打开文件时写入 Windows 最近记录 | `topbar/src/jump.rs`、`appmenu.rs`；`actions.rs` 的 `note_recent` |
| 笔记（`winrust-notes.exe`） | 侧栏「笔记」、右键新建「笔记」、双击 `.note.html` 打开。原生 RichEdit 小窗口，不用浏览器内核，关窗即退出；可贴图片、网址、表格、勾选清单，自动保存。⚡ 一键整理排版（列表、编号、标题、空行、Tab 分隔的行变表格），表格可增删行列；「任务」页汇总所有笔记里的 ☐ 行，行内 `⏰2026-12-23 09:00` 就是提醒，由系统计划任务到点启动 `--remind` 弹窗，平时没有常驻进程。每条笔记是一个自带图片的 `.note.html`，任何浏览器都能看。手机访问默认关闭，打开后只在本机 Tailscale 地址上监听，凭二维码里的密钥进入 | `plugins/notes`；`actions.rs`、`desktop.rs`、`recent.rs`、`ui.rs` |
| 多词搜索（类似 File+ / Everything） | 输入多个词、不分顺序；词可以出现在上级文件夹名里，但至少一个在文件名里 | `rust-search/src/main.rs`、`finding.rs` |

## 构建

```powershell
cargo build --release -p rust-explorer          # target\release\rust-explorer.exe
cargo build --release -p winrust-notes          # 笔记，和 rust-explorer.exe 放同一文件夹
cd plugins\rust-search; cargo build --release   # 索引服务 rs.exe
```

注意：WinRust 的自动更新在原项目发新版本时会把已安装的 `rs.exe` 换回原版，需要重新替换；任务栏 `topbar.exe` 同理（`cargo build --release -p topbar`）。
