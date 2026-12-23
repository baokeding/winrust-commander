//! Setup of WinRust Commander: one exe with the programs inside, for the signed-in user, no administrator rights.
//!   WinRust-Commander-Setup.exe                                   the window
//!   WinRust-Commander-Setup.exe --install [--no-folders] [--toys] [--quiet]
//!   uninstall.exe --uninstall [--quiet]                           what Settings > Apps starts
#![windows_subsystem = "windows"]
#[macro_use]
extern crate winrust_common;

mod reg;
mod work;

use std::ptr::{null, null_mut};
use windows_sys::Win32::UI::{Controls::*, Shell::{SHCNE_ASSOCCHANGED, SHCNF_IDLIST, SHChangeNotify}, WindowsAndMessaging::{IDCANCEL, IDOK}};

pub const CONTACT: &str = "34431731@qq.com";
/// Said before anything is installed: the program stops after its 60 days unless it is unlocked (plugins\rust-explorer\src\trial.rs).
const LIMITED: bool = option_env!("COMMANDER_TRIAL").is_some();

const REPLACE: i32 = 100;
const BESIDE: i32 = 101;
const REMOVE: i32 = 102;

fn w(s: &str) -> Vec<u16> { s.encode_utf16().chain([0]).collect() }

/// A task dialog. Returns the button and the state of the check box.
fn ask(title: &str, text: &str, buttons: &[(i32, String)], check: Option<(&str, bool)>, common: i32, icon: windows_sys::core::PCWSTR) -> (i32, bool) {
    let (caption, title, text, tick) = (w("WinRust Commander"), w(title), w(text), w(check.map_or("", |c| c.0)));
    let labels: Vec<Vec<u16>> = buttons.iter().map(|b| w(&b.1)).collect();
    let btns: Vec<TASKDIALOG_BUTTON> = buttons.iter().zip(&labels).map(|(b, l)| TASKDIALOG_BUTTON { nButtonID: b.0, pszButtonText: l.as_ptr() }).collect();
    let mut c: TASKDIALOGCONFIG = unsafe { std::mem::zeroed() };
    c.cbSize = size_of::<TASKDIALOGCONFIG>() as u32;
    c.dwFlags = TDF_ALLOW_DIALOG_CANCELLATION | TDF_SIZE_TO_CONTENT | if btns.is_empty() { 0 } else { TDF_USE_COMMAND_LINKS } | if check.is_some_and(|c| c.1) { TDF_VERIFICATION_FLAG_CHECKED } else { 0 };
    c.dwCommonButtons = common;
    c.pszWindowTitle = caption.as_ptr();
    c.Anonymous1.pszMainIcon = icon;
    c.pszMainInstruction = title.as_ptr();
    c.pszContent = text.as_ptr();
    (c.cButtons, c.pButtons) = (btns.len() as u32, if btns.is_empty() { null() } else { btns.as_ptr() });
    if check.is_some() { c.pszVerificationText = tick.as_ptr(); }
    let (mut hit, mut ticked) = (IDCANCEL, 0);
    unsafe { TaskDialogIndirect(&c, &mut hit, null_mut(), &mut ticked) };
    (hit, ticked != 0)
}

fn failed(e: &str) {
    ask(t!("Не получилось", "That did not work", zh: "没有成功", tw: "沒有成功"),
        &tf!("{}\n\nЗакройте Commander и заметки и попробуйте ещё раз.", "{}\n\nClose Commander and the notes, then try again.", zh: "{}\n\n请关闭 Commander 和笔记后再试一次。", tw: "{}\n\n請關閉 Commander 和筆記後再試一次。", e),
        &[], None, TDCBF_CLOSE_BUTTON, TD_ERROR_ICON);
}

/// The desktop and open windows look the folder command up again.
fn tell_shell() { unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED as i32, SHCNF_IDLIST, null(), null()) }; }

/// Ends the colour picker of this copy (Commander starts one; it has no window to close). By folder: after an update a
/// running one is called rust-commander.0.old.
fn stop_toys() {
    use winrust_common::proc;
    let mut any = false;
    for pid in proc::pids("rust-commander.exe") {
        let ours = proc::exe_path(pid).is_some_and(|p| std::path::Path::new(&p).parent().is_some_and(|d| d.as_os_str().eq_ignore_ascii_case(work::dir())));
        if ours && proc::cmdline(pid).is_some_and(|c| c.trim_end().ends_with("--toys")) { proc::kill(pid); any = true; }
    }
    if any { std::thread::sleep(std::time::Duration::from_millis(400)); } // its file is free a moment later
}

fn install(folders: bool, toys: bool, quiet: bool) -> bool {
    stop_toys();
    let r = work::install(folders, toys);
    tell_shell();
    if let Err(e) = &r { if !quiet { failed(e); } return false; }
    if toys { let _ = std::process::Command::new(work::exe()).arg("--toys").spawn(); } // a second one leaves by itself
    if !quiet {
        let (hit, _) = ask(t!("Готово", "Installed", zh: "装好了", tw: "裝好了"),
            t!("WinRust Commander есть в меню «Пуск». Удалить: Параметры > Приложения.", "WinRust Commander is in the Start menu. To remove it: Settings > Apps.",
                zh: "开始菜单里可以找到 WinRust Commander。卸载：设置 > 应用。", tw: "開始功能表裡可以找到 WinRust Commander。解除安裝：設定 > 應用程式。"),
            &[(IDOK, t!("Открыть Commander", "Open Commander", zh: "打开 Commander", tw: "開啟 Commander").into())], None, TDCBF_CLOSE_BUTTON, null());
        if hit == IDOK { let _ = std::process::Command::new(work::exe()).spawn(); }
    }
    true
}

fn uninstall(quiet: bool) -> bool {
    if !quiet {
        let (hit, _) = ask(t!("Удалить WinRust Commander?", "Remove WinRust Commander?", zh: "卸载 WinRust Commander？", tw: "解除安裝 WinRust Commander？"),
            t!("Папки снова будут открываться как раньше. Настройки и заметки останутся.", "Folders open the way they did before. Settings and notes stay.",
                zh: "文件夹恢复成原来的打开方式。设置和笔记会保留。", tw: "資料夾恢復成原來的開啟方式。設定和筆記會保留。"),
            &[], None, TDCBF_YES_BUTTON | TDCBF_NO_BUTTON, null());
        if hit != windows_sys::Win32::UI::WindowsAndMessaging::IDYES { return true; }
    }
    stop_toys();
    let r = work::uninstall();
    tell_shell();
    match &r {
        Err(e) if !quiet => failed(e),
        Ok(()) if !quiet => { ask(t!("Удалено", "Removed", zh: "已卸载", tw: "已解除安裝"), "", &[], None, TDCBF_CLOSE_BUTTON, null()); }
        _ => {}
    }
    r.is_ok()
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let has = |s: &str| a.iter().any(|x| x == s);
    let quiet = has("--quiet");
    if has("--give-back") { work::trial_over(); tell_shell(); return; } // the trial is over
    if has("--take-back") { work::unlocked(); tell_shell(); return; }
    let ok = if has("--uninstall") { uninstall(quiet) } else if has("--install") { install(!has("--no-folders"), has("--toys"), quiet) } else { window() };
    std::process::exit(!ok as i32);
}

fn window() -> bool {
    let there = work::installed();
    let mut b = vec![
        (REPLACE, t!("Установить и открывать папки в Commander\nДвойной щелчок по папке, диску и «Открыть папку» в других программах ведут сюда вместо Проводника.",
            "Install and open folders with Commander\nFolders and drives you double-click, and those other programs open, come here instead of File Explorer.",
            zh: "安装，并用它打开文件夹（推荐）\n双击文件夹、磁盘，或其他程序打开文件夹时，都用 Commander，不再用原来的资源管理器。",
            tw: "安裝，並用它開啟資料夾（建議）\n按兩下資料夾、磁碟，或其他程式開啟資料夾時，都用 Commander，不再用原來的檔案總管。").to_string()),
        (BESIDE, t!("Только установить\nЗапуск из меню «Пуск», папки открываются как раньше.", "Install only\nStart it from the Start menu; folders open the way they do now.",
            zh: "只安装，不替换\n从开始菜单打开，文件夹的打开方式不变。", tw: "只安裝，不取代\n從開始功能表開啟，資料夾的開啟方式不變。").to_string()),
    ];
    if there { b.push((REMOVE, t!("Удалить", "Remove", zh: "卸载", tw: "解除安裝").to_string())); }
    let limit = if LIMITED && work::has_code() { t!("\nРазблокировано.", "\nUnlocked.", zh: "\n已解锁，不限期。", tw: "\n已解鎖，不限期。").to_string() } else if LIMITED {
        tf!("\nПробная версия на 2 месяца (60 дней), затем 5 юаней один раз. Связь: {}", "\nTrial version, 2 months (60 days), then 5 CNY once. Contact: {}", zh: "\n试用版，可用 2 个月（60 天），之后付 5 元永久解锁。联系方式：{}", tw: "\n試用版，可用 2 個月（60 天），之後付 5 元永久解鎖。聯絡方式：{}", CONTACT)
    } else { tf!("\nСвязь: {}", "\nContact: {}", zh: "\n联系方式：{}", tw: "\n聯絡方式：{}", CONTACT) };
    let (hit, toys) = ask(
        &tf!("WinRust Commander {}", "WinRust Commander {}", env!("CARGO_PKG_VERSION")),
        &(t!("Файловый менеджер с двумя панелями и заметки. Права администратора не нужны. Сам WinRust не обязателен и не меняется.\nНеофициальная версия на основе Lemxy/WinRust.",
            "A file manager with two panes, and notes. No administrator rights needed. WinRust itself is not required and is not changed.\nAn unofficial version based on Lemxy/WinRust.",
            zh: "左右双栏文件管理器，附带笔记。不需要管理员权限。没装 WinRust 也能用，装了也不会改动它。\n非官方版本，基于 Lemxy/WinRust。",
            tw: "左右雙欄檔案管理員，附帶筆記。不需要系統管理員權限。沒裝 WinRust 也能用，裝了也不會更動它。\n非官方版本，基於 Lemxy/WinRust。").to_string() + &limit),
        &b,
        Some((t!("Пипетка по Win+Shift+C, запускать вместе с Windows", "Colour picker on Win+Shift+C, start with Windows", zh: "开机启动取色器（Win+Shift+C）", tw: "開機啟動取色器（Win+Shift+C）"), there && work::toys_on())),
        TDCBF_CANCEL_BUTTON, null());
    match hit { REPLACE => install(true, toys, false), BESIDE => install(false, toys, false), REMOVE => uninstall(false), _ => true }
}
