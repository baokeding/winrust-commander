//! The left pane's "Frequent" folders and "Recent files".
//! Frequent: every folder this program opens is counted (visits.txt next to the other settings); the pane shows the
//! few with the best score, visits weighed by how recent they are, leaving out pinned ones and drive roots.
//! Recent files: Windows' own Recent folder (%APPDATA%\Microsoft\Windows\Recent), so files opened from any program
//! count, newest first, in kinds: all, PDF, pictures, Office, CAD, programs. Shown in the list like search hits.

use super::*;
use std::sync::Mutex;

pub const PREFIX: &str = "::recent:";
pub const FREQUENT_MAX: usize = 6;
const RECENT_MAX: usize = 400;

/// (key, label, glyph, extensions; empty = every file)
pub const KINDS: [(&str, &str, &str, &[&str]); 6] = [
    ("all", "全部", "\u{E81C}", &[]),
    ("pdf", "PDF", "\u{EA90}", &["pdf"]),
    ("pic", "图片", "\u{EB9F}", &["jpg", "jpeg", "png", "gif", "bmp", "webp", "tif", "tiff", "heic", "svg", "psd", "ico"]),
    ("office", "Office", "\u{E8A5}", &["doc", "docx", "xls", "xlsx", "xlsm", "csv", "ppt", "pptx", "rtf", "txt", "md", "odt", "ods", "wps", "et"]),
    ("cad", "CAD", "\u{E81E}", &["dwg", "dxf", "dwf", "rvt", "skp", "3dm", "max", "ifc", "plt"]),
    ("exe", "程序", "\u{ECAA}", &["exe", "msi", "bat", "cmd", "ps1", "lnk", "appref-ms"]),
];

pub fn kind_of(p: &Path) -> &'static str {
    let e = p.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    KINDS.iter().skip(1).find(|k| k.3.contains(&e.as_str())).map_or("other", |k| k.0)
}

fn visits_file() -> PathBuf { place_file().with_file_name("visits.txt") }
static LOCK: Mutex<()> = Mutex::new(()); // the two panes of rust-commander are two threads

fn now() -> u64 { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs()) }

/// "count\tlast\tpath" lines.
pub fn parse(s: &str) -> Vec<(u32, u64, PathBuf)> {
    s.lines().filter_map(|l| {
        let mut f = l.splitn(3, '\t');
        Some((f.next()?.parse().ok()?, f.next()?.parse().ok()?, PathBuf::from(f.next()?)))
    }).collect()
}

/// Visits weighed by age: a folder from today counts fully, one from a month ago about a fifth.
pub fn score(count: u32, last: u64, now: u64) -> f64 {
    let days = now.saturating_sub(last) as f64 / 86400.0;
    count as f64 / (1.0 + days / 7.0)
}

/// load() went to `dir`.
pub fn note_visit(dir: &Path) {
    if dir.parent().is_none() || this_pc(dir) || !dir.is_absolute() || dir.to_string_lossy().starts_with("::") { return; } // drive roots and virtual places: not "frequent"
    let _g = LOCK.lock();
    let f = visits_file();
    let mut v = parse(&fs::read_to_string(&f).unwrap_or_default());
    let t = now();
    match v.iter_mut().find(|e| pins::same_path(&e.2, dir)) {
        Some(e) => { e.0 = e.0.saturating_add(1); e.1 = t; }
        None => v.push((1, t, dir.to_path_buf())),
    }
    // keep the file small: the 300 best
    v.sort_by(|a, b| score(b.0, b.1, t).total_cmp(&score(a.0, a.1, t)));
    v.truncate(300);
    let text: String = v.iter().map(|(c, l, p)| format!("{c}\t{l}\t{}\n", p.display())).collect();
    let _ = fs::create_dir_all(f.parent().unwrap_or(&f));
    let _ = fs::write(f, text);
}

/// The folders for the pane, best first, leaving out `skip` (the pins and Home) and folders that are gone.
/// The network folders visited before (\\PC\share\...): the Network place lists their computers.
pub fn visited_unc() -> Vec<String> {
    let v = { let _g = LOCK.lock(); parse(&fs::read_to_string(visits_file()).unwrap_or_default()) };
    v.into_iter().map(|e| e.2.to_string_lossy().into_owned()).filter(|s| s.starts_with(r"\\")).collect()
}

pub fn frequent(skip: &[PathBuf]) -> Vec<PathBuf> {
    let v = { let _g = LOCK.lock(); parse(&fs::read_to_string(visits_file()).unwrap_or_default()) };
    let t = now();
    let mut v: Vec<_> = v.into_iter().filter(|e| e.0 >= 2 && !skip.iter().any(|s| pins::same_path(s, &e.2))).collect();
    v.sort_by(|a, b| score(b.0, b.1, t).total_cmp(&score(a.0, a.1, t)));
    v.into_iter().map(|e| e.2).filter(|p| p.to_string_lossy().starts_with(r"\\") || p.is_dir()).take(FREQUENT_MAX).collect()
}

/// The target of a .lnk in the Recent folder.
fn target(lnk: &Path) -> Option<PathBuf> {
    use windows::{core::{Interface, PCWSTR}, Win32::{System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER, IPersistFile, STGM_READ}, UI::Shell::{IShellLinkW, ShellLink}}};
    unsafe {
        let sl: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        let wl = w(&lnk.to_string_lossy());
        sl.cast::<IPersistFile>().ok()?.Load(PCWSTR(wl.as_ptr()), STGM_READ).ok()?;
        let mut buf = [0u16; 1024];
        sl.GetPath(&mut buf, std::ptr::null_mut(), 0x4).ok()?; // SLGP_RAWPATH
        let n = buf.iter().position(|&c| c == 0).unwrap_or(0);
        (n > 0).then(|| PathBuf::from(String::from_utf16_lossy(&buf[..n])))
    }
}

/// Files Windows lists as recently opened, newest first, with the time each was opened (FILETIME).
pub fn recent_files() -> Vec<(PathBuf, u64)> {
    let dir = PathBuf::from(env::var_os("APPDATA").unwrap_or_default()).join(r"Microsoft\Windows\Recent");
    let mut links: Vec<(PathBuf, u64)> = fs::read_dir(&dir).into_iter().flatten().flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x.eq_ignore_ascii_case("lnk")))
        .filter_map(|e| Some((e.path(), e.metadata().ok()?.last_write_time()))).collect();
    links.sort_by(|a, b| b.1.cmp(&a.1));
    let mut out: Vec<(PathBuf, u64)> = vec![];
    for (l, t) in links.into_iter().take(RECENT_MAX) {
        let Some(p) = target(&l) else { continue };
        if out.iter().any(|o| pins::same_path(&o.0, &p)) { continue; }
        out.push((p, t));
    }
    out
}

/// A "Recent files" row of the pane was clicked: its files in the list, newest first.
pub fn show(h: HWND, key: &str) {
    if key == "notes" { // not a list: the notes window
        if notes_exe().is_none() { warn(h, t!("Рядом с программой нет winrust-notes.exe", "winrust-notes.exe is not beside this program", zh: "程序文件夹里缺少 winrust-notes.exe", tw: "程式資料夾裡缺少 winrust-notes.exe")); }
        return open_notes(&[]);
    }
    if key == "starred" { return show_starred(h); }
    let Some(kind) = KINDS.iter().find(|k| k.0 == key) else { return };
    let rows: Vec<Row> = recent_files().into_iter()
        .filter(|(p, _)| key == "all" || kind_of(p) == key)
        .filter_map(|(p, t)| {
            let m = fs::metadata(&p).ok()?; // gone or on a drive not there now: left out
            if m.is_dir() { return None; } // folders are what "Frequent" is for
            let mut r = row(p.to_string_lossy().into_owned(), Some(&m));
            r.time = t; // the date column shows when it was opened
            Some(r)
        })
        .collect();
    let q = format!("最近文件 · {}", kind.1);
    let title = format!("{q} - {} 个（按打开时间）", rows.len());
    show_hits(h, rows, &title, &q);
    SHOWING.set(false);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds_by_extension() {
        assert_eq!(kind_of(Path::new("a.PDF")), "pdf");
        assert_eq!(kind_of(Path::new("plan.dwg")), "cad");
        assert_eq!(kind_of(Path::new("x.xlsx")), "office");
        assert_eq!(kind_of(Path::new("setup.exe")), "exe");
        assert_eq!(kind_of(Path::new("photo.jpg")), "pic");
        assert_eq!(kind_of(Path::new("a.zip")), "other");
    }

    #[test]
    fn recent_visits_beat_old_ones() {
        let t = 100 * 86400;
        assert!(score(3, t, t) > score(10, t - 60 * 86400, t));
        let v = parse("3\t5\tC:\\a b\nbad line\n1\t9\tD:\\x");
        assert_eq!(v.len(), 2);
        assert_eq!(v[0].2, PathBuf::from("C:\\a b"));
    }
}

// ---------- "最近" in Quick access: files and folders the user pinned there from the right-click menu ----------

fn starred_file() -> PathBuf { place_file().with_file_name("starred.txt") }

thread_local! {
    static SHOWING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) }; // the list shows the pinned items now
}

/// The pinned paths, the latest pinned first.
pub fn starred() -> Vec<PathBuf> {
    fs::read_to_string(starred_file()).unwrap_or_default().lines().filter(|l| !l.trim().is_empty()).map(PathBuf::from).collect()
}

pub fn is_starred(p: &Path) -> bool { starred().iter().any(|s| pins::same_path(s, p)) }

/// Pins (`on`) or unpins every one of `paths`.
pub fn set_starred(paths: &[PathBuf], on: bool) -> std::io::Result<()> {
    let _g = LOCK.lock();
    let mut v: Vec<PathBuf> = starred().into_iter().filter(|s| !paths.iter().any(|p| pins::same_path(s, p))).collect();
    if on { v.splice(0..0, paths.iter().cloned()); }
    let f = starred_file();
    if let Some(d) = f.parent() { fs::create_dir_all(d)?; }
    fs::write(f, v.iter().map(|p| format!("{}\n", p.display())).collect::<String>())
}

/// The "最近" row of Quick access: the pinned items in the list (missing ones left out, still kept in the file).
pub fn show_starred(h: HWND) {
    let rows: Vec<Row> = starred().into_iter().filter_map(|p| {
        let m = fs::metadata(&p).ok()?;
        Some(row(p.to_string_lossy().into_owned(), Some(&m)))
    }).collect();
    let q = "最近".to_string();
    let title = format!("最近 - {} 个（右键可移除）", rows.len());
    show_hits(h, rows, &title, &q);
    SHOWING.set(true);
}

/// After pinning or unpinning: the list follows when it shows the pinned items.
pub fn starred_changed(h: HWND) {
    if SHOWING.get() && ui::searching() { show_starred(h); }
}

pub fn left_starred() { SHOWING.set(false); }
