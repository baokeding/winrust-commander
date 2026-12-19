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
| 多词搜索（类似 File+ / Everything） | 输入多个词、不分顺序；词可以出现在上级文件夹名里，但至少一个在文件名里 | `rust-search/src/main.rs`、`finding.rs` |

## 构建

```powershell
cargo build --release -p rust-explorer          # target\release\rust-explorer.exe
cd plugins\rust-search; cargo build --release   # 索引服务 rs.exe
```

注意：WinRust 的自动更新在原项目发新版本时会把已安装的 `rs.exe` 换回原版，需要重新替换。
