//! rust-explorer: search, folder sizes and network drives.
//! (split out of main.rs; shares its items through `super::*`).

use super::*;

/// Opens `\\server\share`, asking for a login when needed. Blocks while the server answers.
pub(super) fn net_connect(h: HWND, unc: &std::path::Path) -> bool {
    use windows_sys::Win32::NetworkManagement::WNet::{CONNECT_INTERACTIVE, CONNECT_TEMPORARY, NETRESOURCEW, RESOURCETYPE_DISK, WNetAddConnection3W};
    let mut name = w(&unc.to_string_lossy());
    let mut rn: NETRESOURCEW = unsafe { std::mem::zeroed() };
    rn.dwType = RESOURCETYPE_DISK;
    rn.lpRemoteName = name.as_mut_ptr();
    unsafe { WNetAddConnection3W(h as _, &rn, ptr::null(), ptr::null(), CONNECT_INTERACTIVE | CONNECT_TEMPORARY) == 0 }
}

/// The system "Map network drive" dialog; the left pane lists the new drive afterwards.
pub(super) fn map_drive_dialog(h: HWND) {
    use windows_sys::Win32::NetworkManagement::WNet::{CONNECTDLGSTRUCTW, WNetConnectionDialog1W};
    let mut d: CONNECTDLGSTRUCTW = unsafe { std::mem::zeroed() };
    d.cbStructure = std::mem::size_of::<CONNECTDLGSTRUCTW>() as u32;
    d.hwndOwner = h as _;
    if unsafe { WNetConnectionDialog1W(&mut d) } == 0 { ui::nav_init(ui::nav_wnd()); ui::nav_dirty(); }
}

/// Absolute-path rows in the list as a flat result (search hits, recent files): `q` in the address pill, `title` as the window text.
pub(super) fn show_hits(h: HWND, rows: Vec<Row>, title: &str, q: &str) {
    let n = rows.len();
    ui::set_search(Some(q.to_string()));
    unsafe { SetWindowTextW(h, w(title).as_ptr()) };
    // search hits are a flat list on the virtual list, also when the folder behind them is grouped in the icon view
    if ST.with_borrow(|st| st.grouped_icons) {
        sync_group_state();
        let (main_list, glist) = ST.with_borrow(|st| (st.main_list, st.glist));
        unsafe {
            ShowWindow(glist, SW_HIDE);
            ShowWindow(main_list, SW_SHOW);
            if GetFocus() == glist { SetFocus(main_list); }
        }
    }
    let list = ST.with_borrow_mut(|st| {
        if st.grouped_icons { st.list = st.main_list; st.grouped_icons = false; st.hidden = std::array::from_fn(|_| Vec::new()); }
        st.rows = rows; st.list
    });
    list_view(list, false);
    reset_thumbs();
    put(list, LVM_DELETEALLITEMS, 0, 0);
    put(list, LVM_SETITEMCOUNT, n, 0);
}

/// The same keys typed in the other layout (QWERTY <-> ЙЦУКЕН): "сфкпщ" -> "cargo", "ljrevtyns" -> "документы".
pub(super) fn flip_layout(q: &str) -> String {
    let en: Vec<char> = "qwertyuiop[]asdfghjkl;'zxcvbnm,.`QWERTYUIOP{}ASDFGHJKL:\"ZXCVBNM<>~".chars().collect();
    let ru: Vec<char> = "йцукенгшщзхъфывапролджэячсмитьбюёЙЦУКЕНГШЩЗХЪФЫВАПРОЛДЖЭЯЧСМИТЬБЮЁ".chars().collect();
    q.chars().map(|c| en.iter().position(|&x| x == c).map(|i| ru[i]).or_else(|| ru.iter().position(|&x| x == c).map(|i| en[i])).unwrap_or(c)).collect()
}

/// Drops all thumbnails and invalidates in-flight ones; call whenever the rows are replaced.
pub(super) fn reset_thumbs() {
    GEN.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let (himl, ghiml) = ST.with_borrow(|st| (st.himl, st.ghiml));
    unsafe {
        ImageList_Remove(himl as _, -1);
        if ghiml != 0 { ImageList_Remove(ghiml as _, -1); }
    }
}

/// Keeps the folder sizes from eating a processor core: full speed for the first two seconds, enough for ordinary
/// folders, then one part work to two parts rest.
struct Pace { free: std::time::Duration, since: std::time::Instant }

impl Pace {
    fn new() -> Pace { Pace { free: std::time::Duration::from_secs(2), since: std::time::Instant::now() } }

    fn step(&mut self) {
        let worked = self.since.elapsed();
        if worked.as_millis() < 10 { return; }
        if self.free > worked { self.free -= worked; } else { std::thread::sleep((worked * 2).min(std::time::Duration::from_millis(250))); }
        self.since = std::time::Instant::now();
    }
}

/// Folder -> (its own write time, size, when it was counted). A reload or a way back need not walk everything again.
type Sizes = std::collections::HashMap<PathBuf, (u64, u64, std::time::Instant)>;
static SIZES: std::sync::Mutex<Option<Sizes>> = std::sync::Mutex::new(None);

fn sizes<T>(f: impl FnOnce(&mut Sizes) -> T) -> T { f(SIZES.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_default()) }

/// A size counted in the last ten minutes, while nothing appeared or vanished directly in the folder.
fn known_size(p: &Path, time: u64) -> Option<u64> { sizes(|m| m.get(p).filter(|s| s.0 == time && s.2.elapsed().as_secs() < 600).map(|s| s.1)) }

/// Before sorting by size: what was counted a moment ago is there at once.
pub(super) fn fill_known_sizes(dir: &Path, rows: &mut [Row]) {
    for r in rows.iter_mut().filter(|r| r.dir && !r.hdr) { if let Some(n) = known_size(&dir.join(&r.name), r.time) { r.size = n; } }
}

/// The user asked for a refresh: the folders in `dir` are counted again.
pub(super) fn forget_sizes(dir: &Path) { sizes(|m| m.retain(|p, _| p.parent() != Some(dir))); }

/// The size of everything under `p`; `pace` is called before each folder.
fn tree_size(p: &Path, stale: impl Fn() -> bool, pace: &mut impl FnMut()) -> Option<u64> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::{Foundation::{HANDLE, INVALID_HANDLE_VALUE}, Storage::FileSystem::*};
    struct Search(HANDLE);
    impl Drop for Search {
        fn drop(&mut self) { unsafe { FindClose(self.0) }; }
    }
    if stale() || fs::symlink_metadata(p).ok()?.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 { return None; }
    // These are local, absolute paths. Use the extended form for deep subfolders.
    const SEP: u16 = b'\\' as u16;
    const DOT: u16 = b'.' as u16;
    let mut root = Vec::new();
    if matches!(p.components().next(), Some(std::path::Component::Prefix(k)) if matches!(k.kind(), std::path::Prefix::Disk(_))) {
        root.extend(r"\\?\".encode_utf16());
    }
    root.extend(p.as_os_str().encode_wide().map(|c| if c == b'/' as u16 { SEP } else { c }));
    let mut dirs = vec![root];
    let mut n = 0u64;
    let mut data: WIN32_FIND_DATAW = unsafe { std::mem::zeroed() };
    while let Some(mut path) = dirs.pop() {
        pace();
        if stale() { return None; }
        path.extend([SEP, b'*' as u16, 0]); // \*
        let h = unsafe { FindFirstFileExW(path.as_ptr(), FindExInfoBasic, &mut data as *mut _ as _, FindExSearchNameMatch, std::ptr::null(), FIND_FIRST_EX_LARGE_FETCH) };
        if h == INVALID_HANDLE_VALUE { continue; }
        let search = Search(h); // drop the search handle even on cancellation
        path.truncate(path.len() - 2);
        loop {
            if stale() { return None; }
            if data.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT == 0 {
                if data.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY == 0 {
                    n = n.saturating_add((u64::from(data.nFileSizeHigh) << 32) | u64::from(data.nFileSizeLow));
                } else {
                    let name = data.cFileName.split(|&c| c == 0).next()?;
                    if name != [DOT] && name != [DOT, DOT] {
                        let mut child = Vec::with_capacity(path.len() + name.len() + 3);
                        child.extend_from_slice(&path);
                        child.extend_from_slice(name);
                        dirs.push(child);
                    }
                }
            }
            if unsafe { FindNextFileW(search.0, &mut data) } == 0 { break; }
        }
    }
    Some(n)
}

/// All sizes are in: the list in their order, unless something is selected (it would sit on another row then).
pub(super) fn sizes_done() {
    let list = ST.with_borrow(|st| st.list);
    if SORT_COL.load(Relaxed) != 3 || ui::searching() || put(list, LVM_GETNEXTITEM, usize::MAX, LVNI_SELECTED as isize) >= 0 { return; }
    let n = ST.with_borrow_mut(|st| sort_and_regroup(st, 3, SORT_ASC.load(Relaxed)));
    reset_thumbs();
    put(list, LVM_REDRAWITEMS, 0, n as isize - 1);
}

/// Fills the Size column of the folders in `dir` in the background, one folder at a time; a new listing stops it.
/// shortcut: walks the folders (no MFT); a drive root or spinning HDD is skipped so navigating folders
/// does not saturate mechanical disks with recursive seeks.
pub(super) fn folder_sizes(h: HWND, dir: PathBuf) {
    if SORT_COL.load(Relaxed) != 3 { return; } // only for a list sorted by size: nobody else looks at them
    if desk() || dir.parent().is_none() || virtual_place(&dir) || ftp::is(&dir) || sh::is_portable(&dir)
        || dir.to_string_lossy().starts_with(r"\\") { return; }
    let names: Vec<(String, u64)> = ST.with_borrow(|st| st.rows.iter().chain(st.hidden.iter().flatten())
        .filter(|r| r.dir && !r.hdr && known_size(&dir.join(&r.name), r.time).is_none()).map(|r| (r.name.clone(), r.time)).collect());
    if names.is_empty() { return; }
    type Ask = (u32, usize, PathBuf, Vec<(String, u64)>);
    static DIRSIZE_TX: std::sync::OnceLock<std::sync::mpsc::Sender<Ask>> = std::sync::OnceLock::new();
    let tx = DIRSIZE_TX.get_or_init(|| {
        let (tx, rx) = std::sync::mpsc::channel::<Ask>();
        std::thread::spawn(move || {
            use windows_sys::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_MODE_BACKGROUND_BEGIN};
            unsafe { SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_BEGIN) };
            for (era, hw, dir, names) in rx {
                let stale = || GEN.load(Relaxed) != era;
                if stale() { continue; }
                // Probing the volume can block. Keep it off the UI thread.
                if jobs::seek_penalty(&dir) { continue; }
                // only passing through: nothing to count
                std::thread::sleep(std::time::Duration::from_millis(250));
                let mut pace = Pace::new();
                for (name, time) in names {
                    if stale() { break; }
                    let Some(n) = tree_size(&dir.join(&name), stale, &mut || pace.step()) else { continue };
                    sizes(|m| { if m.len() > 5000 { m.clear(); } m.insert(dir.join(&name), (time, n, std::time::Instant::now())); });
                    if stale() { break; }
                    let reply = Box::into_raw(Box::new((era, name, n)));
                    if unsafe { PostMessageW(hw as HWND, WM_DIRSIZE, reply as usize, 0) } == 0 {
                        unsafe { drop(Box::from_raw(reply)) };
                        break;
                    }
                }
                if stale() { continue; }
                let end = Box::into_raw(Box::new((era, String::new(), 0u64))); // no name: all are in
                if unsafe { PostMessageW(hw as HWND, WM_DIRSIZE, end as usize, 0) } == 0 { unsafe { drop(Box::from_raw(end)) }; }
            }
        });
        tx
    });
    let _ = tx.send((GEN.load(Relaxed), h as usize, dir, names));
}

#[test]
fn folder_sizes_pause_at_each_folder_and_drop_cancelled_totals() {
    let root = env::temp_dir().join(format!("rx-totals-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let nested = root.join("音楽".repeat(100));
    fs::create_dir(&nested).unwrap();
    fs::write(root.join("a"), b"abc").unwrap();
    fs::write(nested.join("b"), b"de").unwrap();
    let mut steps = 0;
    let total = tree_size(&root, || false, &mut || steps += 1);
    let calls = std::cell::Cell::new(0);
    let cancelled = tree_size(&root, || calls.replace(calls.get() + 1) > 2, &mut || ());
    fs::remove_file(nested.join("b")).unwrap();
    fs::remove_file(root.join("a")).unwrap();
    fs::remove_dir(nested).unwrap();
    fs::remove_dir(&root).unwrap();
    assert_eq!(total, Some(5));
    assert_eq!(steps, 2);
    sizes(|m| m.insert(root.clone(), (7, 5, std::time::Instant::now())));
    assert_eq!((known_size(&root, 7), known_size(&root, 8)), (Some(5), None), "a folder that changed is counted again");
    forget_sizes(root.parent().unwrap());
    assert_eq!(known_size(&root, 7), None);
    assert_eq!(cancelled, None);
}
