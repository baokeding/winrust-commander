//! topbar: files in an app's right-click menu, like the jump lists of the Windows taskbar: the ones pinned to that app
//! (`%APPDATA%\topbar-jump-pins.txt`, "app.exe\tpath" lines) and its recent ones from Windows' Recent list.

use super::*;
use std::path::Path;

const FILE: &str = "topbar-jump-pins.txt";
pub(super) const RECENT_MAX: usize = 5;
pub(super) const PINNED_MAX: usize = 12;
const SCAN_MAX: usize = 400; // newest shortcuts of the Recent folder looked at

thread_local! {
    static ASSOC: RefCell<HashMap<String, String>> = RefCell::new(HashMap::new()); // ".txt" -> "notepad.exe"
    static ICONS: RefCell<HashMap<String, HICON>> = RefCell::new(HashMap::new()); // ".txt" -> its small icon, kept for good
}

/// The app a list belongs to: the exe's file name, lower case ("notepad.exe"), so a pin and a running window agree.
pub(super) fn app_key(exe: &str) -> String {
    Path::new(exe).file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default()
}

/// "app\tpath" lines.
pub(super) fn parse(s: &str) -> Vec<(String, String)> {
    s.lines().filter_map(|l| l.split_once('\t')).filter(|(a, p)| !a.is_empty() && !p.is_empty()).map(|(a, p)| (a.to_string(), p.to_string())).collect()
}

pub(super) fn same(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b) || a.to_lowercase() == b.to_lowercase()
}

/// The list with `path` pinned to `app` (at the top) or taken off it.
pub(super) fn with_pin(mut v: Vec<(String, String)>, app: &str, path: &str, on: bool) -> Vec<(String, String)> {
    v.retain(|(a, p)| !(a == app && same(p, path)));
    if on {
        v.insert(0, (app.to_string(), path.to_string()));
    }
    v
}

/// A recent file's name shows in one of the app's window titles ("plan.dwg - AutoCAD"): the app has it open, so it is
/// its file even when the file type opens with another program by default.
pub(super) fn in_titles(name: &str, titles: &[String]) -> bool {
    let n = name.to_lowercase();
    !n.is_empty() && titles.iter().any(|t| t.to_lowercase().contains(&n))
}

fn load() -> Vec<(String, String)> {
    parse(&std::fs::read_to_string(appdata_file(FILE)).unwrap_or_default())
}

/// Files pinned to the app, in the order they were pinned (newest first).
pub(super) fn pinned(app: &str) -> Vec<String> {
    load().into_iter().filter(|(a, _)| a == app).map(|(_, p)| p).take(PINNED_MAX).collect()
}

pub(super) fn set_pinned(app: &str, path: &str, on: bool) {
    let v = with_pin(load(), app, path, on);
    let s: String = v.iter().map(|(a, p)| format!("{a}\t{p}\n")).collect();
    let _ = std::fs::write(appdata_file(FILE), s);
}

/// The exe that opens files of type `ext` ("txt") by default, as an app key; "" when none is registered.
fn handler(ext: &str) -> String {
    let ext = format!(".{}", ext.to_lowercase());
    if let Some(k) = ASSOC.with_borrow(|m| m.get(&ext).cloned()) {
        return k;
    }
    let (mut b, mut n) = ([0u16; 520], 520u32);
    let ok = unsafe { AssocQueryStringW(0, ASSOCSTR_EXECUTABLE, wide(&ext).as_ptr(), null(), b.as_mut_ptr(), &mut n) } == 0;
    let k = if ok { app_key(&wstr_of(&b)) } else { String::new() };
    ASSOC.with_borrow_mut(|m| m.insert(ext, k.clone()));
    k
}

/// Whether to look on disk for the file: a network drive that went away would hold the menu up.
fn local(p: &str) -> bool {
    let root: String = p.chars().take(3).collect();
    !p.starts_with(r"\\") && root.ends_with(":\\") && unsafe { windows_sys::Win32::Storage::FileSystem::GetDriveTypeW(wide(&root).as_ptr()) } == 3 // DRIVE_FIXED
}

/// The app's recent files, newest first: Windows' Recent list (what Explorer, our file manager and the apps' own Open
/// dialogs add to), the files of a type the app opens by default or that one of its windows has open. Leaves out `skip`.
pub(super) unsafe fn recent(app: &str, titles: &[String], skip: &[String]) -> Vec<String> {
    let dir = PathBuf::from(std::env::var_os("APPDATA").unwrap_or_default()).join(r"Microsoft\Windows\Recent");
    let mut links: Vec<(std::time::SystemTime, PathBuf)> = std::fs::read_dir(&dir).into_iter().flatten().flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x.eq_ignore_ascii_case("lnk")))
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path()))).collect();
    links.sort_by(|a, b| b.0.cmp(&a.0));
    let mut out: Vec<String> = vec![];
    for (_, l) in links.iter().take(SCAN_MAX) {
        // the shortcut is named after its target ("plan.txt.lnk"): only the likely ones are opened
        let name = l.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        let Some(ext) = Path::new(&name).extension().map(|e| e.to_string_lossy().into_owned()) else { continue }; // a folder
        if handler(&ext) != app && !in_titles(&name, titles) {
            continue;
        }
        let t = lnk_path(&wide(&l.to_string_lossy()));
        if t.is_empty() || skip.iter().chain(&out).any(|s| same(s, &t)) || (local(&t) && !Path::new(&t).is_file()) {
            continue;
        }
        out.push(t);
        if out.len() == RECENT_MAX {
            break;
        }
    }
    out
}

/// The small icon of the file's type (shared by all files of that type, so it is loaded once).
pub(super) unsafe fn file_icon(path: &str) -> HICON {
    let ext = Path::new(path).extension().map(|e| format!(".{}", e.to_string_lossy().to_lowercase())).unwrap_or_default();
    if let Some(i) = ICONS.with_borrow(|m| m.get(&ext).copied()) {
        return i;
    }
    let mut sfi: SHFILEINFOW = zeroed();
    let q = if ext.is_empty() { ".".to_string() } else { ext.clone() };
    SHGetFileInfoW(wide(&q).as_ptr(), 0x80, &mut sfi, size_of::<SHFILEINFOW>() as u32, SHGFI_ICON | SHGFI_SMALLICON | SHGFI_USEFILEATTRIBUTES); // FILE_ATTRIBUTE_NORMAL
    ICONS.with_borrow_mut(|m| m.insert(ext, sfi.hIcon));
    sfi.hIcon
}

/// Opens the file with its usual program, and moves it up the Recent list.
pub(super) unsafe fn open_file(path: &str) {
    let w = wide(path);
    SHAddToRecentDocs(SHARD_PATHW as u32, w.as_ptr() as *const _);
    open(&w);
}

/// The name shown in the menu.
pub(super) fn label(path: &str) -> String {
    Path::new(path).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| path.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pins_by_app_newest_first() {
        let v = parse("notepad.exe\tC:\\a.txt\nwinword.exe\tC:\\b.docx\nbroken line\n");
        assert_eq!(v.len(), 2);
        let v = with_pin(v, "notepad.exe", "C:\\c.txt", true);
        assert_eq!(v[0], ("notepad.exe".to_string(), "C:\\c.txt".to_string()));
        let v = with_pin(v, "notepad.exe", "c:\\A.TXT", false);
        assert!(!v.iter().any(|(_, p)| p == "C:\\a.txt"), "unpinning ignores case");
        assert!(v.iter().any(|(a, _)| a == "winword.exe"), "other apps' pins stay");
        let v = with_pin(v, "notepad.exe", "C:\\c.txt", true);
        assert_eq!(v.iter().filter(|(_, p)| p == "C:\\c.txt").count(), 1, "pinning twice keeps one");
    }

    #[test]
    fn app_key_and_titles() {
        assert_eq!(app_key(r"C:\Windows\System32\NOTEPAD.EXE"), "notepad.exe");
        assert_eq!(app_key(""), "");
        let titles = vec!["别墅报价.txt - 记事本".to_string(), "Untitled - Notepad".to_string()];
        assert!(in_titles("别墅报价.txt", &titles));
        assert!(!in_titles("cad 笔记.txt", &titles));
        assert!(!in_titles("", &titles));
        assert_eq!(label(r"D:\x\如何画图，必看.txt"), "如何画图，必看.txt");
    }
}
