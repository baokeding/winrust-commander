//! Search: this PC, or the folder on screen with everything below it (the switch in the address pill). The index service of
//! rust-search answers at once where it can; the rest is walked by a thread that hands its hits over as it finds them.

use super::*;
use std::{collections::VecDeque, sync::atomic::AtomicUsize, time::{Duration, Instant}};
use winrust_common::search as index;

pub const WM_FOUND: u32 = WM_APP + 15; // walker -> window: wp = Box<Found>
const MAX: usize = 2000; // hits of one walk
const LONGEST: Duration = Duration::from_secs(180);

/// The search on screen; a walker whose number is no longer this one stops.
static RUN: AtomicUsize = AtomicUsize::new(0);

struct Now { q: String, pc: bool, walking: bool, cut: bool, more: usize, meant: Option<String> }
struct Found { run: usize, rows: Vec<Row>, end: Option<End> }
struct End { cut: bool, flipped: bool }

thread_local! { static NOW: RefCell<Option<Now>> = const { RefCell::new(None) }; }

/// The query whose hits are listed (None: a folder, or another flat list such as Recent).
pub fn query() -> Option<String> { NOW.with_borrow(|n| n.as_ref().map(|n| n.q.clone())) }
pub fn walking() -> bool { NOW.with_borrow(|n| n.as_ref().is_some_and(|n| n.walking)) }
/// The list shows something else now.
pub fn left() { RUN.fetch_add(1, Relaxed); NOW.set(None); }

fn pc_marker() -> PathBuf { mixed_marker().with_file_name("search-this-pc") }
/// A real folder with folders below it: the only place where "current folder" means something.
pub fn has_folder() -> bool {
    let d = cur_dir();
    d.is_absolute() && !virtual_place(&d) && !ftp::is(&d) && !in_zip() && !sh::is_portable(&d)
}
/// Search the whole PC? Remembered for the next search.
pub fn pc() -> bool { !has_folder() || pc_marker().exists() }

/// A click on the switch: hits on screen are looked for again in the other place.
pub fn set_scope(h: HWND, pc: bool) {
    if !has_folder() { return; }
    if pc_marker().exists() != pc { flip_marker(&pc_marker()); }
    if ui::asking() { return search_hint(); }
    if let Some(q) = query() { search(h, &q); }
}

fn where_(pc: bool) -> &'static str {
    if pc { t!("этот компьютер", "this PC", ja: "この PC", pt: "este computador", zh: "本机", es: "este equipo", de: "dieser PC", fr: "ce PC", tr: "bu bilgisayar", tw: "本機") }
    else { t!("эта папка и вложенные", "this folder and below", ja: "このフォルダー以下", pt: "esta pasta e subpastas", zh: "当前文件夹及子文件夹", es: "esta carpeta y subcarpetas", de: "dieser Ordner und Unterordner", fr: "ce dossier et ses sous-dossiers", tr: "bu klasör ve alt klasörler", tw: "目前資料夾及子資料夾") }
}

fn title(n: &Now, hits: usize) -> String {
    let tail = if n.walking { t!(", поиск продолжается…", ", still searching…", zh: "，正在搜索…", tw: "，正在搜尋…").to_string() }
        else if n.cut { t!(", показаны не все: уточните запрос", ", not all shown: narrow the search", zh: "，未显示全部，请缩小范围", tw: "，未顯示全部，請縮小範圍").to_string() }
        else if n.more > 0 { tf!(", ещё {} не показано", ", {} more not shown", zh: "，另有 {} 个未显示", tw: "，另有 {} 個未顯示", n.more) } else { String::new() };
    let q = n.meant.as_ref().unwrap_or(&n.q); // typed in the wrong layout: shown what was meant
    tf!("поиск: {} - найдено: {} ({}){}", "search: {} - {} hits ({}){}", zh: "搜索：{} - {} 个结果（{}）{}", tw: "搜尋：{} - {} 個結果（{}）{}", q, hits, where_(n.pc), tail)
}

fn words(q: &str) -> Vec<String> { q.to_lowercase().split_whitespace().map(str::to_string).collect() }

/// Several words, any order: each in the name or in a folder below the start, at least one in the name. All lowercase.
fn fits(name: &str, below: &str, terms: &[String]) -> bool {
    terms.iter().any(|t| name.contains(t)) && terms.iter().all(|t| name.contains(t) || below.contains(t))
}

/// The service's reply: paths and how many more there are.
fn parse(reply: &str) -> (Vec<&str>, usize) {
    let (mut v, mut more) = (vec![], 0);
    for l in reply.lines() {
        match l.strip_prefix("... ") { Some(m) => more = m.split(' ').next().and_then(|n| n.parse().ok()).unwrap_or(1), None => v.push(l) }
    }
    (v, more)
}

/// Hits below `dir` from the index: it is asked for the folder's own names too, which leaves little else. None = no service
/// for that drive, or more hits than it lists (100, from the whole drive): then the folder has to be walked.
fn indexed(dir: &Path, q: &str) -> Option<Vec<String>> {
    let s = dir.to_string_lossy();
    let (d, rest) = s.split_once(':').filter(|(d, _)| d.len() == 1)?;
    let ask = format!("{q} {}", rest.replace('\\', " "));
    if ask.len() > index::REQUEST_MAX { return None; }
    let reply = index::ask(d.chars().next()?.to_ascii_uppercase(), &ask)?.ok()?;
    let (paths, more) = parse(&reply);
    (more == 0).then(|| below_only(&s, q, &paths))
}

fn below_only(dir: &str, q: &str, paths: &[&str]) -> Vec<String> {
    let (root, terms) = (format!("{}\\", dir.trim_end_matches('\\').to_lowercase()), words(q));
    paths.iter().filter(|p| {
        let l = p.to_lowercase();
        l.strip_prefix(&root).is_some_and(|b| { let (below, name) = b.rsplit_once('\\').unwrap_or(("", b)); fits(name, below, &terms) })
    }).map(|p| p.to_string()).collect()
}

/// Fills the list with the hits for `q`. Never call with ST borrowed.
pub(super) fn search(h: HWND, q: &str) {
    use windows_sys::Win32::Storage::FileSystem::GetDriveTypeW;
    let (pc, dir) = (pc(), cur_dir());
    let (mut paths, mut roots, mut more, mut meant) = (vec![], vec![], 0, None);
    if pc {
        for d in index::drive_letters() {
            let root = format!("{d}:\\");
            match index::ask(d, q) {
                Some(Ok(r)) => { let (v, m) = parse(&r); paths.extend(v.into_iter().map(str::to_string)); more += m; }
                _ if unsafe { GetDriveTypeW(w(&root).as_ptr()) } == 3 => roots.push(PathBuf::from(root)), // DRIVE_FIXED: no sticks, discs, network
                _ => {}
            }
        }
    } else {
        match indexed(&dir, q) {
            Some(v) if v.is_empty() => { // the other keyboard layout, as the walk does
                let alt = flip_layout(q);
                paths = if alt == q { v } else { indexed(&dir, &alt).unwrap_or_default() };
                if !paths.is_empty() { meant = Some(alt); }
            }
            Some(v) => paths = v,
            None => roots.push(dir),
        }
    }
    let rows: Vec<Row> = paths.into_iter().map(|p| { let m = fs::metadata(&p).ok(); row(p, m.as_ref()) }).collect();
    let now = Now { q: q.to_string(), pc, walking: !roots.is_empty(), cut: false, more, meant };
    let text = title(&now, rows.len());
    show_hits(h, rows, &text, q); // ends the search before
    NOW.set(Some(now));
    ui::chrome_dirty();
    if roots.is_empty() { return; }
    let (run, q, hwnd) = (RUN.load(Relaxed), q.to_string(), h as isize);
    std::thread::spawn(move || {
        let send = |rows: Vec<Row>, end: Option<End>| {
            let b = Box::into_raw(Box::new(Found { run, rows, end }));
            if unsafe { PostMessageW(hwnd as HWND, WM_FOUND, b as usize, 0) } == 0 { drop(unsafe { Box::from_raw(b) }); }
        };
        let (mut batch, mut sent, t0) = (vec![], Instant::now(), Instant::now());
        let (cut, other) = walk(&roots, &q, &|| RUN.load(Relaxed) == run && t0.elapsed() < LONGEST, &mut |r| {
            if let Some(r) = r { batch.push(r); }
            if !batch.is_empty() && sent.elapsed().as_millis() > 120 { send(std::mem::take(&mut batch), None); sent = Instant::now(); }
        });
        let flipped = !other.is_empty();
        batch.extend(other);
        send(batch, Some(End { cut, flipped }));
    });
}

/// Files and folders below `roots`, nearest first, that match `q`; `found` gets each one, and None after every folder.
/// Returns whether it stopped early, and, when `q` found nothing, the hits for `q` typed in the other keyboard layout.
fn walk(roots: &[PathBuf], q: &str, going: &dyn Fn() -> bool, found: &mut dyn FnMut(Option<Row>)) -> (bool, Vec<Row>) {
    let (terms, alt) = (words(q), words(&flip_layout(q)));
    let mut queue: VecDeque<(PathBuf, String)> = roots.iter().map(|r| (r.clone(), String::new())).collect();
    let (mut n, mut other) = (0, vec![]);
    while let Some((d, below)) = queue.pop_front() {
        for e in fs::read_dir(&d).into_iter().flatten().flatten() {
            if n >= MAX || !going() { return (true, vec![]); }
            let Ok(ft) = e.file_type() else { continue };
            let name = e.file_name().to_string_lossy().to_lowercase();
            let hit = || row(e.path().to_string_lossy().into_owned(), e.metadata().ok().as_ref());
            if fits(&name, &below, &terms) { n += 1; found(Some(hit())); }
            else if n == 0 && alt != terms && other.len() < MAX && fits(&name, &below, &alt) { other.push(hit()); }
            if ft.is_dir() && !ft.is_symlink() { queue.push_back((e.path(), format!("{below}\\{name}"))); } // no junction loops
        }
        found(None);
    }
    if n > 0 { other.clear(); }
    (false, other)
}

pub(super) fn on_found(h: HWND, wp: WPARAM) {
    let f = *unsafe { Box::from_raw(wp as *mut Found) };
    if f.run != RUN.load(Relaxed) { return; }
    let (list, n) = ST.with_borrow_mut(|st| { st.rows.extend(f.rows); (st.list, st.rows.len()) });
    let text = NOW.with_borrow_mut(|now| now.as_mut().map(|now| {
        if let Some(e) = f.end { (now.walking, now.cut) = (false, e.cut); if e.flipped { now.meant = Some(flip_layout(&now.q)); } }
        title(now, n)
    }));
    let Some(text) = text else { return };
    put(list, LVM_SETITEMCOUNT, n, 2); // LVSICF_NOSCROLL
    unsafe { SetWindowTextW(h, w(&text).as_ptr()); InvalidateRect(list, ptr::null(), 0); ui::status_dirty(h); }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(d: &Path, q: &str) -> (Vec<String>, bool, bool) {
        let mut rows = vec![];
        let (cut, other) = walk(&[d.to_path_buf()], q, &|| true, &mut |r| rows.extend(r));
        let flipped = !other.is_empty();
        rows.extend(other);
        let mut v: Vec<String> = rows.iter().map(|r| Path::new(&r.name).strip_prefix(d).unwrap().to_string_lossy().into_owned()).collect();
        v.sort();
        (v, cut, flipped)
    }

    #[test]
    fn walk_finds_names_below_the_folder() {
        let d = env::temp_dir().join(format!("rx-search-test-{}", std::process::id()));
        fs::create_dir_all(d.join(r"sub\deep")).unwrap();
        for f in [r"Report.txt", r"sub\notes.md", r"sub\deep\REPORT-2.pdf"] { fs::write(d.join(f), "x").unwrap(); }
        let one = names(&d, "report"); // any case, any depth
        let wrong = names(&d, "кузщке"); // "report" typed in the Russian layout
        let two = names(&d, "report sub"); // a word may be in a folder's name
        let parent = names(&d, "report rx-search"); // but not in a folder above the start
        let stopped = walk(std::slice::from_ref(&d), "report", &|| false, &mut |_| ());
        let _ = fs::remove_dir_all(&d);
        assert_eq!(one, (vec!["Report.txt".into(), r"sub\deep\REPORT-2.pdf".into()], false, false));
        assert_eq!((wrong.0.len(), wrong.2), (2, true));
        assert_eq!(two.0, [r"sub\deep\REPORT-2.pdf"]);
        assert!(parent.0.is_empty() && stopped.0);
    }

    #[test]
    fn index_hits_are_kept_only_below_the_folder() {
        let hits = [r"D:\Work\a.pdf", r"D:\work\pdf\b.txt", r"D:\workshop\c.pdf", r"D:\work\Sub\d.PDF"];
        assert_eq!(below_only(r"D:\Work", "pdf", &hits), [hits[0], hits[3]]);
        assert_eq!(below_only("D:\\", "pdf work", &hits), [hits[0], hits[2], hits[3]]);
        assert_eq!(parse("a\nb\n... 7112 more\n"), (vec!["a", "b"], 7112));
    }
}
