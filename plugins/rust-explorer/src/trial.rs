//! The 60 days of the setup that is handed out (scripts\build-commander-setup.ps1 sets COMMANDER_TRIAL; every other build has
//! no limit). The first day is kept in the registry by the first start. Afterwards folders are given back to what
//! opened them before, so nobody is left with folders that do not open. The notes program is not limited: they are the user's.
//!
//! An unlock code ends the limit for good. It is kept beside the first day, outside the program folder, so updates and a new
//! installation find it. Checked without network: codes.bin holds a hash of every code that was ever made
//! (scripts\make-unlock-codes.ps1 adds to it; hashes in there must stay, or their buyers are locked out by the next update).

use super::*;
use winrust_common::reg::{get_dword, set_dword};

pub const DAYS: u32 = 60;
const LIMITED: bool = option_env!("COMMANDER_TRIAL").is_some();
const CONTACT: &str = "34431731@qq.com";
const KEY: &str = r"HKCU\Software\WinRust Commander";

fn today() -> u32 { (std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs()) / 86400) as u32 }

/// Days left; 0 = over. A first day in the future (the clock was wrong then) counts as today.
fn left(first: u32, now: u32) -> u32 { DAYS.saturating_sub(now.saturating_sub(first)) }

/// Letters and digits of a code: no I, L, O and U (typed ones are read as 1, 1 and 0). 20 of them = 100 random bits.
const ALPHABET: &[u8] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
const CODE_LEN: usize = 20;
/// The first 12 bytes of SHA-256("WinRust Commander " + code), sorted.
static CODES: &[u8] = include_bytes!("codes.bin");

fn hash(code: &[u8]) -> Option<[u8; 12]> {
    use windows_sys::Win32::Security::Cryptography::{BCRYPT_SHA256_ALG_HANDLE, BCryptHash};
    let text = [b"WinRust Commander ", code].concat();
    let mut out = [0u8; 32];
    let ok = unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, ptr::null(), 0, text.as_ptr(), text.len() as u32, out.as_mut_ptr(), 32) } == 0;
    ok.then(|| out[..12].try_into().unwrap())
}

/// The code in `text`, which may be a whole pasted message ("your code: XXXXX-..."). Dashes, spaces and case do not matter.
fn find_code(text: &str, codes: &[u8]) -> Option<String> {
    let t: Vec<u8> = text.bytes().filter(u8::is_ascii_alphanumeric).map(|c| match c.to_ascii_uppercase() { b'O' => b'0', b'I' | b'L' => b'1', c => c }).take(500).collect();
    let known = codes.as_chunks::<12>().0;
    t.windows(CODE_LEN).filter(|c| c.iter().all(|x| ALPHABET.contains(x))).find(|c| hash(c).is_some_and(|h| known.binary_search(&h).is_ok()))
        .map(|c| String::from_utf8_lossy(c).into_owned())
}

fn unlocked() -> bool { winrust_common::reg::get_text(KEY, "Code").is_some_and(|c| find_code(&c, CODES).is_some()) }

fn keep(code: &str) -> bool {
    use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, REG_SZ, RegSetKeyValueW};
    let (v, sub) = (w(code), KEY.trim_start_matches("HKCU\\"));
    unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, w(sub).as_ptr(), w("Code").as_ptr(), REG_SZ, v.as_ptr().cast(), (v.len() * 2) as u32) == 0 }
}

fn days_left() -> u32 {
    let now = today();
    left(get_dword(KEY, "FirstDay").unwrap_or_else(|| { set_dword(KEY, "FirstDay", now); now }), now)
}

fn setup(arg: &str) {
    let exe = env::current_exe().unwrap_or_default().with_file_name("uninstall.exe");
    if exe.is_file() { let _ = std::process::Command::new(exe).arg(arg).status(); }
}

/// May this start go on? `quiet` (the colour picker at sign-in): no messages.
pub fn go_on(quiet: bool) -> bool {
    if !LIMITED || unlocked() { return true; }
    let (now, n) = (today(), days_left());
    if n > 7 || quiet { return n > 0; }
    if n > 0 {
        if get_dword(KEY, "Told") != Some(now) { // once a day in the last week
            set_dword(KEY, "Told", now);
            dialog(ptr::null_mut(), n);
        }
        return true;
    }
    setup("--give-back");
    if dialog(ptr::null_mut(), 0) { return true; }
    // the folder that was asked for still opens
    if let Some(d) = env::args().nth(1).filter(|d| !d.starts_with("--") && Path::new(d).is_dir()) { let _ = std::process::Command::new("explorer.exe").arg(d).spawn(); }
    false
}

/// The row of the "..." menu while the trial runs; None: nothing to unlock.
pub fn menu_label() -> Option<String> {
    (LIMITED && !unlocked()).then(|| tf!("Пробная версия, осталось дней: {}. Ввести код…", "Trial, {} days left. Enter unlock code…", zh: "试用还剩 {} 天，输入解锁码…", tw: "試用還剩 {} 天，輸入解鎖碼…", days_left()))
}

pub fn from_menu(h: HWND) { dialog(h, days_left()); }

const DIALOG: usize = 200; // app.rc
const TEXT: i32 = 10;
const EDIT: i32 = 11;
const NOTE: i32 = 12;
const COPY: i32 = 13;

/// Asks for a code; true once one is accepted. `n`: days left, 0 = over.
fn dialog(owner: HWND, n: u32) -> bool {
    let inst = unsafe { GetModuleHandleW(ptr::null()) };
    if unsafe { DialogBoxParamW(inst, DIALOG as _, owner, Some(on_dialog), n as isize) } != 1 { return false; }
    setup("--take-back"); // folders open here again, if they did until the trial ended
    let text = t!("Готово, спасибо! Ограничения больше нет, после обновлений код вводить не нужно.", "Unlocked, thank you! There is no limit any more, and updates will not ask again.",
        zh: "已解锁，谢谢！以后不再限期，更新也不用再输入。", tw: "已解鎖，謝謝！以後不再限期，更新也不用再輸入。");
    unsafe { MessageBoxW(owner, w(text).as_ptr(), w("WinRust Commander").as_ptr(), MB_OK | MB_ICONINFORMATION | MB_SETFOREGROUND) };
    true
}

unsafe extern "system" fn on_dialog(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> isize { unsafe {
    let set = |id: i32, s: &str| { SetDlgItemTextW(h, id, w(s).as_ptr()); };
    match msg {
        WM_INITDIALOG => {
            let first = if lp > 0 { tf!("Осталось дней пробного срока: {}.", "{} days of the trial are left.", zh: "试用还剩 {} 天。", tw: "試用還剩 {} 天。", lp) } else {
                tf!("Пробный срок ({} дней) закончился. Папки снова открываются как раньше, ваши файлы и заметки на месте.",
                    "The trial ({} days) is over. Folders open the way they did before; your files and notes are untouched.",
                    zh: "2 个月（{} 天）试用期已到。文件夹已恢复成原来的打开方式，你的文件和笔记都不受影响。",
                    tw: "2 個月（{} 天）試用期已到。資料夾已恢復成原來的開啟方式，你的檔案和筆記都不受影響。", DAYS)
            };
            set(TEXT, &(first + "\n\n" + &tf!("5 юаней (CNY), один раз и навсегда: после обновлений код вводить не нужно. Чтобы получить код, напишите: {}",
                "5 CNY, once and for good: updates will not ask again. For a code, write to {}",
                zh: "付 5 元永久解锁，以后更新不用再付费，也不用再输入。购买解锁码请联系：{}",
                tw: "付 5 元永久解鎖，以後更新不用再付費，也不用再輸入。購買解鎖碼請聯絡：{}", CONTACT)));
            set(IDOK, t!("Разблокировать", "Unlock", zh: "解锁", tw: "解鎖"));
            set(COPY, t!("Копировать адрес", "Copy address", zh: "复制邮箱", tw: "複製信箱"));
            set(IDCANCEL, if lp > 0 { t!("Позже", "Later", zh: "以后再说", tw: "以後再說") } else { t!("Закрыть", "Close", zh: "关闭", tw: "關閉") });
            let cue = w(t!("Вставьте код сюда", "Paste the unlock code here", zh: "把解锁码粘贴到这里", tw: "把解鎖碼貼到這裡"));
            SendDlgItemMessageW(h, EDIT, EM_SETCUEBANNER, 1, cue.as_ptr() as isize);
            SendDlgItemMessageW(h, EDIT, EM_LIMITTEXT, 500, 0);
            let icon = LoadIconW(GetModuleHandleW(ptr::null()), 1 as _);
            SendMessageW(h, WM_SETICON, ICON_SMALL as usize, icon as isize);
            SetForegroundWindow(h);
            1 // the focus goes to the first field
        }
        WM_COMMAND => {
            match (wp & 0xFFFF) as i32 {
                IDOK => {
                    let mut b = [0u16; 512];
                    let n = GetDlgItemTextW(h, EDIT, b.as_mut_ptr(), b.len() as i32) as usize;
                    match find_code(&String::from_utf16_lossy(&b[..n]), CODES) {
                        Some(c) if keep(&c) => { EndDialog(h, 1); }
                        Some(_) => set(NOTE, t!("Не удалось сохранить код.", "The code could not be saved.", zh: "解锁码没能保存，请再试一次。", tw: "解鎖碼沒能儲存，請再試一次。")),
                        None => {
                            set(NOTE, t!("Код не подходит. Проверьте, что он скопирован целиком.", "That code does not fit. Check that all of it was copied.",
                                zh: "解锁码不对，请检查是否复制完整（共 20 位）。", tw: "解鎖碼不對，請檢查是否複製完整（共 20 位）。"));
                            SetFocus(GetDlgItem(h, EDIT));
                        }
                    }
                }
                COPY => if sh::clip_text(h, CONTACT).is_ok() { set(NOTE, t!("Адрес скопирован.", "Address copied.", zh: "邮箱已复制。", tw: "信箱已複製。")) },
                IDCANCEL => { EndDialog(h, 0); }
                _ => return 0,
            }
            1
        }
        _ => 0,
    }
} }

#[test]
fn sixty_days_then_over() {
    assert_eq!([left(100, 100), left(100, 159), left(100, 160), left(100, 900), left(100, 90)], [60, 1, 0, 0, 60]);
}

#[test]
fn codes_are_found_in_what_people_paste() {
    let code = "7K3QM9XTA0B1C2D4E5FG";
    let mut list: Vec<[u8; 12]> = [code, "00000000000000000000", "ZZZZZZZZZZZZZZZZZZZZ"].iter().map(|c| hash(c.as_bytes()).unwrap()).collect();
    list.sort();
    let list = list.concat();
    for t in [code, "7k3qm-9xtao-bic2d-4e5fg", "WinRust Commander 解锁码：7K3QM-9XTA0-B1C2D-4E5FG，谢谢", " 7K3QM 9XTA0\r\nB1C2D 4E5FG "] { assert_eq!(find_code(t, &list).as_deref(), Some(code), "{t}"); }
    for t in ["", "7K3QM-9XTA0-B1C2D-4E5F", "7K3QM-9XTA0-B1C2D-4E5FH", "解锁码"] { assert_eq!(find_code(t, &list), None, "{t}"); }
    // known value: the PowerShell script that makes the codes must hash the same way
    assert_eq!(hash(code.as_bytes()).unwrap().map(|b| format!("{b:02x}")).concat(), "6a7eca2b648a6a0733fcf3a0");
    let real = CODES.as_chunks::<12>();
    assert!(real.1.is_empty() && !real.0.is_empty() && real.0.is_sorted());
}
