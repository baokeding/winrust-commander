//! The year of the setup that is handed out (scripts\build-commander-setup.ps1 sets COMMANDER_TRIAL; every other build has
//! no limit). The first day is kept in the registry by the first start. Afterwards folders are given back to what
//! opened them before, so nobody is left with folders that do not open. The notes program is not limited: they are the user's.

use super::*;
use winrust_common::reg::{get_dword, set_dword};

const DAYS: u32 = 365;
const LIMITED: bool = option_env!("COMMANDER_TRIAL").is_some();
const CONTACT: &str = "34431731@qq.com";
const KEY: &str = r"HKCU\Software\WinRust Commander";

fn today() -> u32 { (std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs()) / 86400) as u32 }

/// Days left; 0 = over. A first day in the future (the clock was wrong then) counts as today.
fn left(first: u32, now: u32) -> u32 { DAYS.saturating_sub(now.saturating_sub(first)) }

fn say(text: &str) { unsafe { MessageBoxW(ptr::null_mut(), w(text).as_ptr(), w("WinRust Commander").as_ptr(), MB_OK | MB_ICONINFORMATION | MB_SETFOREGROUND) }; }

/// May this start go on? `quiet` (the colour picker at sign-in): no messages.
pub fn go_on(quiet: bool) -> bool {
    if !LIMITED { return true; }
    let now = today();
    let n = left(get_dword(KEY, "FirstDay").unwrap_or_else(|| { set_dword(KEY, "FirstDay", now); now }), now);
    if n > 7 || quiet { return n > 0; }
    if n > 0 {
        if get_dword(KEY, "Told") != Some(now) { // once a day in the last week
            set_dword(KEY, "Told", now);
            say(&tf!("Осталось дней пробного срока: {}. Чтобы пользоваться дальше, напишите: {}", "{} days of the trial are left. To go on using it, write to {}",
                zh: "试用还剩 {} 天。想继续使用，请联系：{}", tw: "試用還剩 {} 天。想繼續使用，請聯絡：{}", n, CONTACT));
        }
        return true;
    }
    let exe = env::current_exe().unwrap_or_default().with_file_name("uninstall.exe");
    if exe.is_file() { let _ = std::process::Command::new(exe).arg("--give-back").status(); }
    say(&tf!("Пробный срок (1 год) закончился. Папки снова открываются как раньше, ваши файлы и заметки на месте.\n\nЧтобы пользоваться дальше, напишите: {}",
        "The trial (1 year) is over. Folders open the way they did before; your files and notes are untouched.\n\nTo go on using it, write to {}",
        zh: "1 年试用期已到。文件夹已恢复成原来的打开方式，你的文件和笔记都不受影响。\n\n想继续使用，请联系：{}",
        tw: "1 年試用期已到。資料夾已恢復成原來的開啟方式，你的檔案和筆記都不受影響。\n\n想繼續使用，請聯絡：{}", CONTACT));
    // the folder that was asked for still opens
    if let Some(d) = env::args().nth(1).filter(|d| !d.starts_with("--") && Path::new(d).is_dir()) { let _ = std::process::Command::new("explorer.exe").arg(d).spawn(); }
    false
}

#[test]
fn a_year_then_over() {
    assert_eq!([left(100, 100), left(100, 464), left(100, 465), left(100, 900), left(100, 90)], [365, 1, 0, 0, 365]);
}
