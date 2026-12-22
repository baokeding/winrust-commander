//! Notes on disk: one `<title>.note.html` per note, in one folder (or any other folder a note was made in).

use crate::{html, model::*};
use std::{env, fs, io, io::Read, path::{Path, PathBuf}, time::UNIX_EPOCH};

pub const EXT: &str = ".note.html";

pub struct Meta { pub path: PathBuf, pub name: String, pub snippet: String, pub ver: u64 }

pub fn config(name: &str) -> PathBuf {
    let d = PathBuf::from(env::var_os("APPDATA").unwrap_or_default()).join("winrust-notes");
    let _ = fs::create_dir_all(&d);
    d.join(name)
}

/// The folder of the list: the chosen one, else "Notes" in Documents.
pub fn dir() -> PathBuf {
    let chosen = env::var_os("WINRUST_NOTES_DIR").map(PathBuf::from).or_else(|| fs::read_to_string(config("folder.txt")).ok().map(|s| PathBuf::from(s.trim())).filter(|p| p.is_absolute()));
    let d = chosen.unwrap_or_else(|| documents().join(t!("Заметки", "Notes", zh: "笔记", tw: "筆記", ja: "ノート", ko: "메모")));
    let _ = fs::create_dir_all(&d);
    d
}

fn documents() -> PathBuf {
    use windows_sys::Win32::UI::Shell::{CSIDL_PERSONAL, SHGetFolderPathW};
    let mut b = [0u16; 260];
    unsafe { SHGetFolderPathW(std::ptr::null_mut(), CSIDL_PERSONAL as i32, std::ptr::null_mut(), 0, b.as_mut_ptr()) };
    let n = b.iter().position(|&c| c == 0).unwrap_or(0);
    if n == 0 { PathBuf::from(env::var_os("USERPROFILE").unwrap_or_default()) } else { PathBuf::from(String::from_utf16_lossy(&b[..n])) }
}

pub fn is_note(p: &Path) -> bool { p.file_name().is_some_and(|n| n.to_string_lossy().to_lowercase().ends_with(EXT)) }

/// File name without `.note.html`.
pub fn stem(p: &Path) -> String {
    let n = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    if is_note(p) { n[..n.len() - EXT.len()].to_string() } else { n }
}

/// When the file was written, as a number: another value = somebody else wrote it. 0 = no file.
pub fn version(p: &Path) -> u64 { fs::metadata(p).and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_micros() as u64) }

fn head(p: &Path) -> Option<(String, String)> {
    let mut b = vec![0; 2048];
    let n = fs::File::open(p).ok()?.read(&mut b).ok()?;
    html::head(&String::from_utf8_lossy(&b[..n]))
}

/// The notes of a folder, last written first.
pub fn list(dir: &Path) -> Vec<Meta> {
    let mut v: Vec<Meta> = fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| is_note(p))
        .filter_map(|p| Some(Meta { snippet: head(&p)?.1, name: stem(&p), ver: version(&p), path: p })).collect();
    v.sort_by(|a, b| b.ver.cmp(&a.ver));
    v
}

pub fn load(p: &Path) -> io::Result<(Note, u64)> {
    let ver = version(p);
    let s = fs::read_to_string(p)?;
    if html::head(&s).is_none() { return Err(io::Error::other(t!("это не заметка", "not a note", zh: "不是笔记文件", tw: "不是筆記檔案"))); }
    Ok((html::read(&s, html::From::Note, &|_| None), ver))
}

/// The first line with words in it, as a file name.
pub fn title(n: &Note) -> String {
    let t = n.paras().map(Para::text).find(|t| t.chars().any(char::is_alphanumeric)).unwrap_or_default();
    let t = crate::tasks::parse(&t).map_or(t, |x| x.1); // a task's reminder is not part of the name
    let t: String = t.chars().map(|c| if "\\/:*?\"<>|\t\n".contains(c) || (c as u32) < 32 { ' ' } else { c }).collect();
    let t: String = t.split_whitespace().collect::<Vec<_>>().join(" ").trim_start_matches(['☐', '☑', ' ', '.']).chars().take(50).collect();
    let t = t.trim_end_matches(['.', ' ']);
    let dev = t.split('.').next().unwrap_or("").to_ascii_uppercase();
    let reserved = matches!(dev.as_str(), "CON" | "PRN" | "AUX" | "NUL") || (dev.len() == 4 && (dev.starts_with("COM") || dev.starts_with("LPT")) && dev.as_bytes()[3].is_ascii_digit());
    if t.is_empty() { t!("Новая заметка", "New note", zh: "新建笔记", tw: "新增筆記", ja: "新しいノート", ko: "새 메모").into() } else if reserved { format!("_{t}") } else { t.into() }
}

fn free(dir: &Path, title: &str) -> PathBuf {
    (1..).map(|n| dir.join(if n == 1 { format!("{title}{EXT}") } else { format!("{title} ({n}){EXT}") })).find(|p| !p.exists()).unwrap()
}

/// `stem` is the name we gave a note with this title ("title" or "title (2)"), not one a person chose.
fn ours(stem: &str, title: &str) -> bool {
    stem == title || stem.strip_prefix(title).and_then(|r| r.strip_prefix(" (")).and_then(|r| r.strip_suffix(')')).is_some_and(|n| n.parse::<u32>().is_ok())
}

pub struct Saved { pub path: PathBuf, pub ver: u64, pub clash: bool }

/// Writes a note: into `path`, whose version was `ver` when it was read, or into a new file in `dir`. The file follows the
/// note's first line, unless a person renamed it. If somebody else (the phone, another window) wrote the file meanwhile, theirs stays
/// and this text becomes a note of its own: nothing is ever written over unseen.
pub fn save(note: &Note, dir: &Path, path: Option<&Path>, ver: u64) -> io::Result<Saved> {
    let title = title(note);
    let now = path.map_or(0, version);
    let clash = path.is_some() && now != 0 && now != ver;
    let to = match path {
        Some(p) if !clash => {
            let old = if now != 0 { head(p).map(|h| h.0) } else { None };
            if old.is_some_and(|o| o != title && ours(&stem(p), &o)) {
                let new = free(p.parent().unwrap_or(dir), &title);
                fs::rename(p, &new)?;
                new
            } else { p.to_path_buf() }
        }
        Some(p) => free(p.parent().unwrap_or(dir), &format!("{title}{}", t!(" (конфликт)", " (conflict)", zh: "（冲突副本）", tw: "（衝突複本）"))),
        None => { fs::create_dir_all(dir)?; free(dir, &title) }
    };
    // beside the file, then over it: a crash or a full disk leaves the old text whole
    let tmp = to.with_extension("html.tmp");
    let done = fs::write(&tmp, html::page(note, &title)).and_then(|()| fs::rename(&tmp, &to));
    if done.is_err() { let _ = fs::remove_file(&tmp); }
    done?;
    Ok(Saved { ver: version(&to), path: to, clash })
}

pub fn recycle(p: &Path) -> bool {
    use windows_sys::Win32::UI::Shell::{FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_SILENT, FO_DELETE, SHFILEOPSTRUCTW, SHFileOperationW};
    let from: Vec<u16> = p.to_string_lossy().encode_utf16().chain([0, 0]).collect();
    let mut op: SHFILEOPSTRUCTW = unsafe { std::mem::zeroed() };
    op.wFunc = FO_DELETE;
    op.pFrom = from.as_ptr();
    op.fFlags = (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_SILENT) as u16;
    unsafe { SHFileOperationW(&mut op) == 0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(s: &str) -> Note { html::read(&format!("<p>{s}</p>"), html::From::Note, &|_| None) }
    fn temp(n: &str) -> PathBuf { let d = env::temp_dir().join(format!("winrust-notes-{n}-{}", std::process::id())); let _ = fs::remove_dir_all(&d); fs::create_dir_all(&d).unwrap(); d }

    #[test]
    fn titles_are_file_names() {
        assert_eq!(title(&text("显热 = 1.08 × CFM × ΔT(°F)")), "显热 = 1.08 × CFM × ΔT(°F)");
        assert_eq!(title(&text("☐ a/b: c?.")), "a b c");
        assert_eq!(title(&text("☐ 打电话 ⏰2026-12-23 09:00")), "打电话");
        assert_eq!(title(&text("nul.txt")), "_nul.txt");
        assert_eq!(title(&text("")), "Новая заметка");
    }

    #[test]
    fn the_file_follows_the_first_line_until_renamed_by_hand() {
        let d = temp("name");
        let a = save(&text("one"), &d, None, 0).unwrap();
        assert_eq!(stem(&a.path), "one");
        let b = save(&text("two"), &d, Some(&a.path), a.ver).unwrap();
        assert_eq!(stem(&b.path), "two");
        assert!(!a.path.exists() && !b.clash);
        let mine = d.join(format!("mine{EXT}"));
        fs::rename(&b.path, &mine).unwrap();
        let c = save(&text("three"), &d, Some(&mine), version(&mine)).unwrap();
        assert_eq!(c.path, mine);
        assert_eq!(list(&d).len(), 1);
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn a_write_by_somebody_else_is_kept() {
        let d = temp("clash");
        let a = save(&text("note"), &d, None, 0).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        let phone = save(&text("note phone"), &d, Some(&a.path), a.ver).unwrap();
        fs::rename(&phone.path, &a.path).unwrap();
        let pc = save(&text("note pc"), &d, Some(&a.path), a.ver).unwrap();
        assert!(pc.clash);
        assert_eq!(load(&a.path).unwrap().0.text(), "note phone\n");
        assert_eq!(load(&pc.path).unwrap().0.text(), "note pc\n");
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn other_pages_are_not_opened() {
        let d = temp("other");
        let p = d.join(format!("x{EXT}"));
        fs::write(&p, "<html><title>x</title>hello").unwrap();
        assert!(load(&p).is_err() && list(&d).is_empty());
        fs::remove_dir_all(d).unwrap();
    }
}
