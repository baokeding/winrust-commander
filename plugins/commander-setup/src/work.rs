//! What installing and removing does. Everything belongs to the signed-in user (no administrator rights): the programs in
//! %LOCALAPPDATA%\Programs\WinRust Commander, a Start menu shortcut, an entry under Settings > Apps and, if wanted, the
//! command that opens folders. The original WinRust is not touched, so its updates and ours do not undo each other.
use crate::reg;
use std::{env, fs, path::{Path, PathBuf}};

const FILES: [(&str, &[u8]); 2] = [
    ("rust-commander.exe", include_bytes!(concat!(env!("OUT_DIR"), "/rust-commander.exe"))),
    ("winrust-notes.exe", include_bytes!(concat!(env!("OUT_DIR"), "/winrust-notes.exe"))),
];
const UNINSTALLER: &str = "uninstall.exe";
const APP: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\WinRust Commander";
const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const RUN_NAME: &str = "WinRust Toys";
/// What opened folders before us: a subkey per class with the values `command` and `delegate`, each only if it was there.
const BEFORE: &str = r"Software\WinRust Commander\Before";
const OURS: &str = r"Software\WinRust Commander";
const AFTER_TRIAL: &str = "FoldersAfterTrial";
const CLASSES: [&str; 3] = ["Directory", "Drive", "Folder"];

fn base(var: &str) -> PathBuf { PathBuf::from(env::var_os(var).unwrap_or_default()) }
pub fn dir() -> PathBuf { base("LOCALAPPDATA").join(r"Programs\WinRust Commander") }
pub fn exe() -> PathBuf { dir().join(FILES[0].0) }
fn shortcut() -> PathBuf { base("APPDATA").join(r"Microsoft\Windows\Start Menu\Programs\WinRust Commander.lnk") }
pub fn installed() -> bool { exe().is_file() }
pub fn complete() -> bool { FILES.iter().all(|f| !f.1.is_empty()) }

fn open_key(class: &str) -> String { format!(r"Software\Classes\{class}\shell\open") }
fn command_key(class: &str) -> String { format!(r"{}\command", open_key(class)) }
fn command() -> String { format!("\"{}\" \"%1\"", exe().display()) }
fn is_ours(class: &str) -> bool { reg::get(&command_key(class), "").is_some_and(|c| c.eq_ignore_ascii_case(&command())) }
pub fn toys_on() -> bool { reg::get(RUN, RUN_NAME).is_some() }
fn toys_command() -> String { format!("\"{}\" --toys", exe().display()) }

/// Puts `bytes` at `to`, also over a program that is running: Windows lets it be renamed, not overwritten.
fn put_file(to: &Path, bytes: &[u8]) -> Result<(), String> {
    let err = |e: std::io::Error| format!("{}: {e}", to.display());
    let new = to.with_extension("new");
    fs::write(&new, bytes).map_err(err)?;
    if to.exists() {
        let old = (0..100).map(|i| to.with_extension(format!("{i}.old"))).find(|p| !p.exists()).ok_or("*.old")?;
        fs::rename(to, &old).map_err(err)?;
        if let Err(e) = fs::rename(&new, to) { let _ = fs::rename(&old, to); return Err(err(e)); }
        let _ = fs::remove_file(old); // stays while it runs, the next setup takes it away
        return Ok(());
    }
    fs::rename(&new, to).map_err(err)
}

fn sweep(d: &Path) {
    for p in fs::read_dir(d).into_iter().flatten().flatten().map(|e| e.path()) {
        if p.extension().is_some_and(|x| x == "old" || x == "new") { let _ = fs::remove_file(p); }
    }
}

pub fn install(folders: bool, toys: bool) -> Result<(), String> {
    if !complete() { return Err("this setup was built without the programs (scripts\\build-commander-setup.ps1)".into()); }
    let d = dir();
    fs::create_dir_all(&d).map_err(|e| format!("{}: {e}", d.display()))?;
    sweep(&d);
    for (name, bytes) in FILES { put_file(&d.join(name), bytes)?; }
    let me = env::current_exe().map_err(|e| e.to_string())?;
    let un = d.join(UNINSTALLER);
    if me != un { put_file(&un, &fs::read(&me).map_err(|e| e.to_string())?)?; }
    link(&shortcut(), &exe())?;
    register(&un)?;
    if folders { take_folders()?; } else { give_folders_back(); }
    if toys { reg::set(RUN, RUN_NAME, &toys_command())?; } else { drop_toys(); }
    Ok(())
}

fn register(un: &Path) -> Result<(), String> {
    let size: usize = FILES.iter().map(|f| f.1.len()).sum::<usize>() * 2; // the uninstaller carries them once more
    for (n, v) in [
        ("DisplayName", "WinRust Commander".to_string()), ("DisplayVersion", env!("CARGO_PKG_VERSION").to_string()), ("Publisher", "baokeding".to_string()),
        ("DisplayIcon", exe().display().to_string()), ("InstallLocation", dir().display().to_string()),
        ("Contact", crate::CONTACT.to_string()), ("URLInfoAbout", "https://github.com/baokeding/winrust-commander".to_string()),
        ("UninstallString", format!("\"{}\" --uninstall", un.display())), ("QuietUninstallString", format!("\"{}\" --uninstall --quiet", un.display())),
    ] { reg::set(APP, n, &v)?; }
    for (n, v) in [("NoModify", 1), ("NoRepair", 1), ("EstimatedSize", (size / 1024) as u32)] { reg::set_number(APP, n, v)?; }
    Ok(())
}

/// Folders opened from the desktop, other programs and Win+R go to Commander. What was there is kept for the way back.
fn take_folders() -> Result<(), String> {
    for c in CLASSES {
        let (key, kept) = (command_key(c), format!(r"{BEFORE}\{c}"));
        if !is_ours(c) {
            reg::delete_tree(&kept);
            if let Some(v) = reg::get(&key, "") { reg::set(&kept, "command", &v)?; }
            if let Some(v) = reg::get(&key, "DelegateExecute") { reg::set(&kept, "delegate", &v)?; }
        }
        reg::set(&key, "", &command())?;
        reg::set(&key, "DelegateExecute", "")?; // empty on purpose: a set one wins over the command
    }
    Ok(())
}

/// Folders open as before us. What another program took over since then stays its own.
pub fn give_folders_back() {
    reg::delete_value(OURS, AFTER_TRIAL);
    for c in CLASSES.into_iter().filter(|c| is_ours(c)) {
        let (key, kept) = (command_key(c), format!(r"{BEFORE}\{c}"));
        for (name, old) in [("", "command"), ("DelegateExecute", "delegate")] {
            // a program that is gone by now would leave folders that do not open at all
            let v = reg::get(&kept, old).filter(|_| reg::get(&kept, "command").is_none_or(|c| program_there(&c)));
            match v { Some(v) => { let _ = reg::set(&key, name, &v); } None => reg::delete_value(&key, name) }
        }
        if reg::get(&key, "").is_none() && reg::get(&key, "DelegateExecute").is_none() { // Windows' own way again
            reg::delete_key(&key);
            reg::delete_key(&open_key(c));
        }
    }
    reg::delete_tree(BEFORE);
    reg::delete_key(BEFORE);
}

/// The trial is over: folders go back, and whether they were ours is remembered for the day it is unlocked.
pub fn trial_over() {
    if !CLASSES.iter().any(|c| is_ours(c)) { return; } // every later start says it again
    give_folders_back();
    let _ = reg::set_number(OURS, AFTER_TRIAL, 1);
}

/// Unlocked: folders open with Commander again if they did until the trial ended.
pub fn unlocked() {
    if reg::get_number(OURS, AFTER_TRIAL) == Some(1) && take_folders().is_ok() { reg::delete_value(OURS, AFTER_TRIAL); }
}

/// A code was entered here once (rust-explorer checks it, this is only for the text of the window).
pub fn has_code() -> bool { reg::get(OURS, "Code").is_some() }

/// The program a command starts exists. A path we cannot tell apart (no quotes, variables) counts as there.
fn program_there(command: &str) -> bool {
    let Some(p) = command.trim_start().strip_prefix('"').and_then(|c| c.split('"').next()) else { return true };
    p.contains('%') || !Path::new(p).is_absolute() || Path::new(p).is_file()
}

fn drop_toys() { if reg::get(RUN, RUN_NAME).is_some_and(|c| c.eq_ignore_ascii_case(&toys_command())) { reg::delete_value(RUN, RUN_NAME); } }

/// Settings, notes, saved logins, the first day of the trial and the unlock code (HKCU\Software\WinRust Commander) stay.
pub fn uninstall() -> Result<(), String> {
    give_folders_back();
    drop_toys();
    let _ = fs::remove_file(shortcut());
    let d = dir();
    // this very program may be in there: a running one can be moved away, not deleted
    let un = d.join(UNINSTALLER);
    if env::current_exe().is_ok_and(|me| me == un) {
        let _ = fs::rename(&un, env::temp_dir().join(format!("winrust-commander-uninstall-{}.exe", std::process::id())));
    }
    sweep(&d);
    let mut left = vec![];
    for name in FILES.iter().map(|f| f.0).chain([UNINSTALLER]) {
        let p = d.join(name);
        if p.exists() && let Err(e) = fs::remove_file(&p) { left.push(format!("{}: {e}", p.display())); }
    }
    let _ = fs::remove_dir(&d); // only when empty
    if !left.is_empty() { return Err(left.join("\n")); }
    reg::delete_tree(APP);
    reg::delete_key(APP);
    Ok(())
}

fn link(at: &Path, target: &Path) -> Result<(), String> {
    use windows::{Win32::{System::Com::*, UI::Shell::{IShellLinkW, ShellLink}}, core::{HSTRING, Interface}};
    if let Some(p) = at.parent() { let _ = fs::create_dir_all(p); }
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let make = || -> windows::core::Result<()> {
            let l: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
            l.SetPath(&HSTRING::from(target))?;
            l.SetWorkingDirectory(&HSTRING::from(target.parent().unwrap_or(target)))?;
            l.cast::<IPersistFile>()?.Save(&HSTRING::from(at), true)
        };
        make().map_err(|e| format!("{}: {e}", at.display()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::System::Registry::*;

    /// This test's process sees an empty key as HKEY_CURRENT_USER and its own folders: nothing real is touched.
    #[test]
    fn folders_come_back_as_they_were() {
        let name: Vec<u16> = format!("Software\\WinRust-setup-test-{}", std::process::id()).encode_utf16().chain([0]).collect();
        let tmp = env::temp_dir().join(format!("winrust-setup-{}", std::process::id()));
        fs::create_dir_all(dir_under(&tmp)).unwrap();
        let old = tmp.join("old.exe");
        fs::write(&old, b"x").unwrap();
        unsafe {
            env::set_var("LOCALAPPDATA", &tmp);
            env::set_var("APPDATA", &tmp);
            let mut h = std::ptr::null_mut();
            assert_eq!(RegCreateKeyExW(HKEY_CURRENT_USER, name.as_ptr(), 0, std::ptr::null(), 0, KEY_ALL_ACCESS, std::ptr::null(), &mut h, std::ptr::null_mut()), 0);
            assert_eq!(RegOverridePredefKey(HKEY_CURRENT_USER, h), 0);
            RegCloseKey(h);
        }
        let r = std::panic::catch_unwind(|| {
            let before = format!("\"{}\" \"%1\"", old.display());
            reg::set(&command_key("Directory"), "", &before).unwrap();
            reg::set(&command_key("Directory"), "DelegateExecute", "").unwrap();
            take_folders().unwrap();
            take_folders().unwrap(); // an update keeps the first copy
            assert!(CLASSES.iter().all(|c| is_ours(c)));
            reg::set(&command_key("Drive"), "", "other.exe").unwrap(); // taken by somebody else meanwhile
            give_folders_back();
            assert_eq!(reg::get(&command_key("Directory"), ""), Some(before));
            assert_eq!(reg::get(&command_key("Directory"), "DelegateExecute"), Some(String::new()));
            assert_eq!(reg::get(&command_key("Drive"), ""), Some("other.exe".into()));
            let exists = |k: &str| { let mut h = std::ptr::null_mut(); let k: Vec<u16> = k.encode_utf16().chain([0]).collect(); let ok = unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, k.as_ptr(), 0, KEY_READ, &mut h) } == 0; if ok { unsafe { RegCloseKey(h) }; } ok };
            assert!(!exists(&open_key("Folder")), "Windows' own handler again");
            // the program from before is gone: Windows' own handler, not a dead command
            take_folders().unwrap();
            fs::remove_file(&old).unwrap();
            give_folders_back();
            assert!(!exists(&open_key("Directory")));

            // the trial ends, starts once more, and is unlocked
            reg::set(&command_key("Drive"), "", "").unwrap();
            take_folders().unwrap();
            trial_over();
            trial_over();
            assert!(!CLASSES.iter().any(|c| is_ours(c)));
            unlocked();
            assert!(CLASSES.iter().all(|c| is_ours(c)) && reg::get_number(OURS, AFTER_TRIAL).is_none());
            // folders were never ours: unlocking does not take them
            give_folders_back();
            trial_over();
            unlocked();
            assert!(!CLASSES.iter().any(|c| is_ours(c)));

            reg::set(RUN, RUN_NAME, "\"C:\\elsewhere\\winrust-toys.exe\" --toys").unwrap();
            drop_toys();
            assert!(toys_on(), "another copy's entry stays");

            fs::write(exe(), b"one").unwrap();
            put_file(&exe(), b"two").unwrap();
            assert_eq!(fs::read(exe()).unwrap(), b"two");
            register(&dir().join(UNINSTALLER)).unwrap();
            link(&shortcut(), &exe()).unwrap();
            assert!(shortcut().is_file());
            uninstall().unwrap();
            assert!(!dir().exists() && !shortcut().exists() && !exists(APP));
        });
        unsafe {
            RegOverridePredefKey(HKEY_CURRENT_USER, std::ptr::null_mut());
            RegDeleteTreeW(HKEY_CURRENT_USER, name.as_ptr());
        }
        let _ = fs::remove_dir_all(&tmp);
        r.unwrap();
    }

    fn dir_under(tmp: &Path) -> PathBuf { tmp.join(r"Programs\WinRust Commander") }
}
