//! rust-commander: one window with two file panes side by side (Total Commander style).
//! Started as `rust-commander.exe` (a copy of rust-explorer.exe under that name) or with `--dual`. The main thread owns the
//! frame window; each pane is an ordinary rust-explorer window made a child of the frame and runs on its own thread, so
//! its state (ST and the other thread_locals) is its own: tabs, ZIP, menus and the copier work in each pane as before.
//! A splitter between the panes can be dragged (double-click: half and half); dragging the empty part of a pane's tab strip
//! onto the other pane swaps the two. The pane with the keyboard has an accent frame. Keys: Tab = the other pane, F5 = copy the selection into the other pane's folder, F6 = move it there, F7 = new
//! folder, F8 = delete to the Recycle Bin, Ctrl+U = swap the folders, Ctrl+R = reload (F5 copies here).

use super::*;
use std::cell::Cell;
use std::sync::atomic::{AtomicIsize, AtomicU32};
use windows_sys::Win32::Graphics::Gdi::ClientToScreen;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{DragDetect, VK_ESCAPE};
use windows_sys::Win32::Graphics::Gdi::{BeginPaint, CreateSolidBrush, DeleteObject, EndPaint, FillRect, GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTONEAREST, PAINTSTRUCT};

static ON: AtomicBool = AtomicBool::new(false);
static FRAME: AtomicIsize = AtomicIsize::new(0);
static PANES: [AtomicIsize; 2] = [AtomicIsize::new(0), AtomicIsize::new(0)];
static ACTIVE: AtomicU32 = AtomicU32::new(0); // 0 left, 1 right
static RATIO: AtomicU32 = AtomicU32::new(500); // splitter position, per mille of the width
static DRAG: AtomicBool = AtomicBool::new(false);
static TARGET: AtomicU32 = AtomicU32::new(0); // a pane is dragged over the other: 1 left, 2 right is the one under it
thread_local! { static SIDE: Cell<u8> = const { Cell::new(0) }; } // on a pane's thread: 1 left, 2 right

/// pane <- anyone: wp 1 = take the keyboard focus, 2 = reload (a copy or move landed here)
pub const WM_DUAL: u32 = WM_APP + 50;
/// wp = Box<String>: go to this folder (Ctrl+U from the other pane)
pub const WM_DUAL_GO: u32 = WM_APP + 51;
/// frame: lay the panes out again
const WM_RELAYOUT: u32 = WM_APP + 52;
/// WM_COPYDATA's dwData for "go to this folder" (no new tab, unlike TAB_MAGIC)
pub const GO_MAGIC: usize = 0x5258_4455;

/// Decides the mode from the exe name and the command line. Call first thing in main.
pub fn init() {
    let by_name = env::current_exe().ok().and_then(|p| p.file_stem().map(|s| s.to_string_lossy().eq_ignore_ascii_case("rust-commander"))).unwrap_or(false);
    if by_name || env::args().skip(1).any(|a| a == "--dual") { ON.store(true, Relaxed); }
}

pub fn on() -> bool { ON.load(Relaxed) }

/// Our own switches, which the folder parser must skip.
pub fn is_flag(arg: &str) -> bool { arg == "--dual" }

fn dir_file(side: u8) -> PathBuf { place_file().with_file_name(if side == 1 { "commander-left.txt" } else { "commander-right.txt" }) }
fn frame_file() -> PathBuf { place_file().with_file_name("commander-window.txt") }

fn saved_dir(side: u8) -> Option<PathBuf> {
    let s = fs::read_to_string(dir_file(side)).ok()?;
    let p = PathBuf::from(s.trim());
    (this_pc(&p) || p.is_dir()).then_some(p)
}

/// The start folder of a pane: the left one takes a folder from the command line, else each shows what it showed last time.
pub fn start_override() -> Option<PathBuf> {
    let side = SIDE.get();
    if side == 0 { return None; }
    let positional = env::args().skip(1).any(|a| !a.starts_with("--") && !a.starts_with('/'));
    if side == 1 && positional { None } else { saved_dir(side) }
}

/// The other pane of `me`.
pub fn partner(me: HWND) -> Option<HWND> {
    let (l, r) = (PANES[0].load(Relaxed) as HWND, PANES[1].load(Relaxed) as HWND);
    let p = if me == l { r } else if me == r { l } else { return None };
    (!p.is_null() && unsafe { IsWindow(p) } != 0).then_some(p)
}

/// The folder the other pane shows: its window text is its address (address_text). None while it searches.
fn partner_dir(p: HWND) -> Option<PathBuf> {
    let mut buf = [0u16; 1024];
    let n = unsafe { GetWindowTextW(p, buf.as_mut_ptr(), buf.len() as i32) }.max(0) as usize;
    let s = String::from_utf16_lossy(&buf[..n]);
    if s == pc_label() { return Some(THIS_PC.into()); }
    if let Some((d, _)) = ftp::parse(&s) { return Some(d); }
    let d = PathBuf::from(&s);
    (d.is_absolute() && d.is_dir()).then_some(d)
}

fn send_go(p: HWND, dir: &Path) {
    use windows_sys::Win32::System::DataExchange::COPYDATASTRUCT;
    let text = w(&dir.to_string_lossy());
    let c = COPYDATASTRUCT { dwData: GO_MAGIC, cbData: (text.len() * 2) as u32, lpData: text.as_ptr() as *mut _ };
    let mut r = 0usize;
    unsafe { SendMessageTimeoutW(p, WM_COPYDATA, 0, &c as *const _ as isize, SMTO_ABORTIFHUNG, 3000, &mut r) };
}

fn ask(h: HWND, text: &str) -> bool {
    unsafe { MessageBoxW(h, w(text).as_ptr(), w("WinRust Commander").as_ptr(), MB_OKCANCEL | MB_ICONQUESTION) == IDOK }
}

/// A folder of this computer in the other pane.
pub fn other_folder(me: HWND) -> Option<PathBuf> { partner_dir(partner(me)?).filter(|d| !virtual_place(d) && !ftp::is(d) && zipx::split_zip(d).is_none()) }

/// Copying where one of the panes shows an FTP folder: the pane that shows it runs the job and lists the folder again afterwards.
fn between(h: HWND, other: HWND, paths: Vec<PathBuf>, to: &Path) {
    let paths = match real_paths(&paths) { Ok(p) => p, Err(e) => return warn(h, &e) };
    let what = if paths.len() == 1 { paths[0].file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default() } else { tf!("{} объектов", "{} items", zh: "{} 个项目", tw: "{} 個項目", paths.len()) };
    if !ask(h, &tf!("Копировать {}\nв {}?", "Copy {}\nto {}?", zh: "复制 {}\n到 {}？", tw: "複製 {}\n到 {}？", what, address_text(to))) { return; }
    if ftp::is(to) { ftp::upload(other, paths, to.to_path_buf()); } else { ftp::download(h, &paths, to.to_path_buf()); }
}

/// Rows of an FTP folder dragged with the mouse: dropped on the other pane they are copied into its folder. (Other programs
/// would need the files to be on this computer already.)
pub unsafe fn drag_out(h: HWND, list: HWND, paths: &[PathBuf]) { unsafe {
    let Some(other) = partner(h).filter(|_| !paths.is_empty()) else { return };
    SetCapture(list);
    let mut m: MSG = std::mem::zeroed();
    let mut drop = false;
    while GetCapture() == list && GetMessageW(&mut m, ptr::null_mut(), 0, 0) > 0 {
        let mut c = POINT { x: 0, y: 0 };
        GetCursorPos(&mut c);
        let over = pane_of(WindowFromPoint(c)) == other;
        match m.message {
            WM_LBUTTONUP => { drop = over; break; }
            WM_KEYDOWN if m.wParam == VK_ESCAPE as usize => break,
            WM_MOUSEMOVE => _ = SetCursor(LoadCursorW(ptr::null_mut(), if over { IDC_HAND } else { IDC_NO })),
            _ => { DispatchMessageW(&m); }
        }
    }
    if GetCapture() == list { ReleaseCapture(); }
    if drop && let Some(to) = other_folder(h) { ftp::download(h, paths, to); }
}}

/// F5 / F6: the selection of this pane into the other pane's folder.
unsafe fn transfer(h: HWND, mv: bool) { unsafe {
    let (_, dir, paths) = selected();
    if paths.is_empty() { return; }
    let Some(p) = partner(h) else { return };
    let Some(to) = partner_dir(p).filter(|d| !virtual_place(d) && zipx::split_zip(d).is_none()) else {
        warn(h, t!("Во второй панели нет папки для копирования", "The other pane shows no folder to copy into", zh: "另一栏当前不是可写入的文件夹", tw: "另一欄目前不是可寫入的資料夾"));
        return;
    };
    if pins::same_path(&dir, &to) { warn(h, t!("Обе панели показывают одну папку", "Both panes show the same folder", zh: "两栏是同一个文件夹", tw: "兩欄是同一個資料夾")); return; }
    if ftp::is(&dir) || ftp::is(&to) {
        if mv { return warn(h, t!("С FTP — только копирование (F5)", "With FTP: copying only (F5)", zh: "FTP 只能复制（F5），不能移动", tw: "FTP 只能複製（F5），不能移動")); }
        return between(h, p, paths, &to);
    }
    if mv && in_zip() { return; } // nothing can be moved out of an archive
    let paths = if in_zip() { match real_paths(&paths) { Ok(p) => p, Err(e) => { warn(h, &e); return; } } } else { paths };
    let what = if paths.len() == 1 { paths[0].file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default() } else { tf!("{} объектов", "{} items", zh: "{} 个项目", tw: "{} 個項目", paths.len()) };
    let q = if mv {
        tf!("Переместить {}\nв {}?", "Move {}\nto {}?", zh: "移动 {}\n到 {}？", tw: "移動 {}\n到 {}？", what, to.display())
    } else {
        tf!("Копировать {}\nв {}?", "Copy {}\nto {}?", zh: "复制 {}\n到 {}？", tw: "複製 {}\n到 {}？", what, to.display())
    };
    if !ask(h, &q) { return; }
    // the same choice as paste: our copier when it can, the shell when a name clashes or the move is a rename on one drive
    let fast = jobs::can_fast_copy(&paths, &to) && !(mv && paths.iter().all(|s| jobs::same_volume(s, &to))) && !jobs::clashes(&paths, &to) && jobs::writable(&to);
    if fast && !jobs::busy() { jobs::copy(h as isize, paths, to, mv); } else { shell_paste(h, mv, &paths, &to); }
    PostMessageW(p, WM_DUAL, 2, 0);
    reload(h);
}}

/// A pane's message loop looks here first: true = handled.
pub unsafe fn key(msg: &MSG, pane: HWND) -> bool { unsafe {
    if !on() || pane.is_null() || msg.message != WM_KEYDOWN { return false; }
    if pane_of(msg.hwnd) != pane || IsWindowEnabled(pane) == 0 || focus_is_text_input(pane) { return false; }
    if put(ST.with_borrow(|st| st.list), LVM_GETEDITCONTROL, 0, 0) != 0 { return false; } // a name box is open
    let ctrl = GetKeyState(VK_CONTROL as i32) < 0;
    let shift = GetKeyState(VK_SHIFT as i32) < 0;
    let alt = GetKeyState(VK_MENU as i32) < 0;
    let first = msg.lParam & (1 << 30) == 0;
    let plain = !ctrl && !shift && !alt;
    let h = pane;
    match msg.wParam as u32 {
        0x09 if plain => { if let Some(p) = partner(h) { PostMessageW(p, WM_DUAL, 1, 0); } true } // Tab: the other pane
        0x74 if plain => { if first { transfer(h, false); } true } // F5 copy
        0x75 if plain => { if first { transfer(h, true); } true }  // F6 move
        0x76 if plain => { // F7 new folder, its name box open
            let dir = cur_dir();
            if first && ftp::is(&dir) { ftp::new_folder(h, &dir); }
            else if first && !virtual_place(&dir) && !in_zip() {
                let made = new_entry(&dir, t!("Новая папка", "New folder", ja: "新しいフォルダー", pt: "Nova pasta", zh: "新建文件夹", es: "Nueva carpeta", de: "Neuer Ordner", fr: "Nouveau dossier", tr: "Yeni klasör", tw: "新增資料夾"), true);
                reload(h);
                rename_new(made);
            }
            true
        }
        0x77 if plain => { // F8 delete to the Recycle Bin
            let (_, dir, paths) = selected();
            if first && ftp::is(&dir) { if !paths.is_empty() { ftp::delete(h, &paths); } }
            else if first && !paths.is_empty() && !in_zip() { delete_to_bin(h, &paths, &dir); reload(h); }
            true
        }
        0x55 if ctrl && !shift && !alt => { // Ctrl+U: swap the folders
            if first && let Some(p) = partner(h) && let Some(other) = partner_dir(p) {
                let mine = cur_dir();
                send_go(p, &mine);
                load(h, other);
            }
            true
        }
        0x52 if ctrl && !shift && !alt => { if first { forget_sizes(&cur_dir()); reload(h); } true } // Ctrl+R reload (F5 copies here)
        _ => false,
    }
}}

pub unsafe fn on_msg(h: HWND, wp: WPARAM, lp: LPARAM) { unsafe {
    match wp {
        1 => { let l = ST.with_borrow(|st| st.list); if !l.is_null() { SetFocus(l); } frame_activate(h); }
        2 => reload(h),
        3 => SIDE.set(lp as u8), // the panes changed places: this one now keeps its folder as that side's
        _ => {}
    }
}}

/// WM_DESTROY of a pane: keep its folder for next time.
pub fn on_destroy() {
    let side = SIDE.get();
    if side == 0 { return; }
    let dir = cur_dir();
    if !dir.as_os_str().is_empty() && !ftp::is(&dir) { // a server may be off next time: the last ordinary folder stays
        let f = dir_file(side);
        let _ = fs::create_dir_all(f.parent().unwrap_or(&f));
        let _ = fs::write(f, dir.to_string_lossy().as_bytes());
    }
}

/// A press on the empty part of a pane's tab strip: dragged onto the other pane, the two panes change places (folders,
/// tabs and widths go with them). true = it was a drag, handled here.
pub unsafe fn drag_pane(chrome: HWND, x: i32, y: i32) -> bool { unsafe {
    if !on() { return false; }
    let me = pane_of(chrome);
    let Some(other) = partner(me) else { return false };
    let mut pt = POINT { x, y };
    ClientToScreen(chrome, &mut pt);
    if DragDetect(chrome, pt) == 0 { return false; }
    let f = FRAME.load(Relaxed) as HWND;
    SetCapture(chrome);
    SetCursor(LoadCursorW(ptr::null_mut(), IDC_SIZEALL));
    let mut m: MSG = std::mem::zeroed();
    let mut drop = false;
    while GetCapture() == chrome && GetMessageW(&mut m, ptr::null_mut(), 0, 0) > 0 {
        match m.message {
            WM_LBUTTONUP => { drop = true; break; }
            WM_KEYDOWN if m.wParam == VK_ESCAPE as usize => break,
            WM_MOUSEMOVE => {
                SetCursor(LoadCursorW(ptr::null_mut(), IDC_SIZEALL));
                let mut c = POINT { x: 0, y: 0 };
                GetCursorPos(&mut c);
                let t = if pane_of(WindowFromPoint(c)) != other { 0 } else if PANES[0].load(Relaxed) as HWND == other { 1 } else { 2 };
                if TARGET.swap(t, Relaxed) != t { InvalidateRect(f, ptr::null(), 1); }
            }
            _ => { DispatchMessageW(&m); }
        }
    }
    if GetCapture() == chrome { ReleaseCapture(); }
    let hit = TARGET.swap(0, Relaxed) != 0;
    InvalidateRect(f, ptr::null(), 1);
    if drop && hit { swap_panes(); }
    true
}}

/// The panes change sides: the window handles, which side saves which folder, the width and the accent.
fn swap_panes() {
    let (l, r) = (PANES[0].load(Relaxed), PANES[1].load(Relaxed));
    if l == 0 || r == 0 { return; }
    PANES[0].store(r, Relaxed);
    PANES[1].store(l, Relaxed);
    RATIO.store(1000 - RATIO.load(Relaxed), Relaxed);
    ACTIVE.store(1 - ACTIVE.load(Relaxed), Relaxed);
    unsafe {
        PostMessageW(r as HWND, WM_DUAL, 3, 1);
        PostMessageW(l as HWND, WM_DUAL, 3, 2);
        PostMessageW(FRAME.load(Relaxed) as HWND, WM_RELAYOUT, 0, 0);
    }
}

/// The pane `h` now has the keyboard: the frame moves its accent there.
fn frame_activate(h: HWND) {
    let side = if PANES[1].load(Relaxed) as HWND == h { 1 } else { 0 };
    if ACTIVE.swap(side, Relaxed) != side { unsafe { InvalidateRect(FRAME.load(Relaxed) as HWND, ptr::null(), 1) }; }
}

// ---- the frame ----

fn gap() -> i32 { ui::sc(6) }
fn edge() -> i32 { ui::sc(2) }

fn split_x(cw: i32) -> i32 { cw * RATIO.load(Relaxed) as i32 / 1000 }

fn pane_rects(cw: i32, ch: i32) -> [RECT; 2] {
    let (g, e, x) = (gap(), edge(), split_x(cw));
    [
        RECT { left: e, top: e, right: x - g / 2 - e, bottom: ch - e },
        RECT { left: x + g / 2 + e, top: e, right: cw - e, bottom: ch - e },
    ]
}

unsafe fn layout(f: HWND) { unsafe {
    let mut rc: RECT = std::mem::zeroed();
    GetClientRect(f, &mut rc);
    for (i, r) in pane_rects(rc.right, rc.bottom).iter().enumerate() {
        let p = PANES[i].load(Relaxed) as HWND;
        if !p.is_null() { SetWindowPos(p, ptr::null_mut(), r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS); }
    }
    InvalidateRect(f, ptr::null(), 1);
}}

fn in_gap(f: HWND, x: i32) -> bool {
    let mut rc: RECT = unsafe { std::mem::zeroed() };
    unsafe { GetClientRect(f, &mut rc) };
    (x - split_x(rc.right)).abs() <= gap() / 2 + edge() + ui::sc(4)
}

unsafe extern "system" fn frame_proc(f: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT { unsafe {
    let x = (lp & 0xffff) as i16 as i32;
    match m {
        WM_SIZE | WM_RELAYOUT => { layout(f); 0 }
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = std::mem::zeroed();
            let dc = BeginPaint(f, &mut ps);
            let mut rc: RECT = std::mem::zeroed();
            GetClientRect(f, &mut rc);
            let pal = ui::pal();
            let bg = CreateSolidBrush(pal.bg);
            FillRect(dc, &rc, bg);
            DeleteObject(bg as _);
            let rs = pane_rects(rc.right, rc.bottom);
            let a = &rs[ACTIVE.load(Relaxed) as usize];
            let e = edge();
            let ring = RECT { left: a.left - e, top: a.top - e, right: a.right + e, bottom: a.bottom + e };
            let br = CreateSolidBrush(pal.accent);
            FillRect(dc, &ring, br);
            if let t @ 1..=2 = TARGET.load(Relaxed) { // a pane dragged over the other: that one is framed too
                let o = &rs[t as usize - 1];
                FillRect(dc, &RECT { left: o.left - e, top: o.top - e, right: o.right + e, bottom: o.bottom + e }, br);
            }
            DeleteObject(br as _);
            // the splitter: a thin line in the middle of the gap
            let sx = split_x(rc.right);
            let line = CreateSolidBrush(pal.line);
            FillRect(dc, &RECT { left: sx - 1, top: rc.top + ui::sc(40), right: sx + 1, bottom: rc.bottom - ui::sc(40) }, line);
            DeleteObject(line as _);
            EndPaint(f, &ps);
            0
        }
        WM_SETCURSOR if (lp & 0xffff) as u32 == HTCLIENT => {
            let mut pt = POINT { x: 0, y: 0 };
            GetCursorPos(&mut pt);
            ScreenToClient(f, &mut pt);
            if in_gap(f, pt.x) { SetCursor(LoadCursorW(ptr::null_mut(), IDC_SIZEWE)); return 1; }
            DefWindowProcW(f, m, wp, lp)
        }
        WM_LBUTTONDOWN if in_gap(f, x) => { DRAG.store(true, Relaxed); SetCapture(f); 0 }
        WM_MOUSEMOVE if DRAG.load(Relaxed) => {
            let mut rc: RECT = std::mem::zeroed();
            GetClientRect(f, &mut rc);
            if rc.right > 0 { RATIO.store(((x.max(0) as i64 * 1000 / rc.right as i64) as u32).clamp(150, 850), Relaxed); layout(f); }
            0
        }
        WM_LBUTTONUP if DRAG.load(Relaxed) => { DRAG.store(false, Relaxed); ReleaseCapture(); 0 }
        WM_LBUTTONDBLCLK if in_gap(f, x) => { RATIO.store(500, Relaxed); layout(f); 0 }
        WM_SETFOCUS => {
            let p = PANES[ACTIVE.load(Relaxed) as usize].load(Relaxed) as HWND;
            if !p.is_null() { PostMessageW(p, WM_DUAL, 1, 0); }
            0
        }
        WM_TIMER => { // the accent follows the keyboard (a click into a pane moves it too); the title follows that pane's folder
            let fo = windows_sys::Win32::UI::Input::KeyboardAndMouse::GetFocus();
            if !fo.is_null() {
                let p = pane_of(fo);
                if PANES.iter().any(|x| x.load(Relaxed) as HWND == p) { frame_activate(p); }
            }
            let p = PANES[ACTIVE.load(Relaxed) as usize].load(Relaxed) as HWND;
            if !p.is_null() {
                let mut buf = [0u16; 1024];
                let n = GetWindowTextW(p, buf.as_mut_ptr(), buf.len() as i32).max(0) as usize;
                let t = format!("{} — WinRust Commander", String::from_utf16_lossy(&buf[..n]));
                let mut cur = [0u16; 1100];
                let k = GetWindowTextW(f, cur.as_mut_ptr(), cur.len() as i32).max(0) as usize;
                if String::from_utf16_lossy(&cur[..k]) != t { SetWindowTextW(f, w(&t).as_ptr()); }
            }
            0
        }
        WM_GETMINMAXINFO => {
            let mm = &mut *(lp as *mut MINMAXINFO);
            mm.ptMinTrackSize = POINT { x: ui::sc(700), y: ui::sc(400) };
            0
        }
        WM_CLOSE => {
            // each pane closes on its own thread (keeps its folder), then the frame
            for p in &PANES {
                let h = p.swap(0, Relaxed) as HWND;
                if !h.is_null() { SendMessageW(h, WM_CLOSE, 0, 0); }
            }
            save_frame(f);
            DestroyWindow(f);
            0
        }
        WM_DESTROY => { PostQuitMessage(0); 0 }
        m if m == winrust_common::style::msg() => { ui::dark_title(f); InvalidateRect(f, ptr::null(), 1); 0 }
        _ => DefWindowProcW(f, m, wp, lp),
    }
}}

fn save_frame(f: HWND) {
    let mut wp: WINDOWPLACEMENT = unsafe { std::mem::zeroed() };
    wp.length = size_of::<WINDOWPLACEMENT>() as u32;
    if unsafe { GetWindowPlacement(f, &mut wp) } == 0 { return; }
    let r = wp.rcNormalPosition;
    let file = frame_file();
    let _ = fs::create_dir_all(file.parent().unwrap_or(&file));
    let max = if wp.showCmd == SW_SHOWMAXIMIZED as u32 { "max" } else { "normal" };
    let _ = fs::write(file, format!("{max} {} {} {} {} {}", r.left, r.top, r.right, r.bottom, RATIO.load(Relaxed)));
}

/// "max|normal l t r b ratio"
fn parse_frame(s: &str) -> Option<(bool, RECT, u32)> {
    let mut it = s.split_whitespace();
    let max = match it.next()? { "max" => true, "normal" => false, _ => return None };
    let n: Vec<i32> = it.map(str::parse).collect::<Result<_, _>>().ok()?;
    let [left, top, right, bottom, ratio] = n[..] else { return None };
    (right - left >= 400 && bottom - top >= 300).then_some((max, RECT { left, top, right, bottom }, (ratio as u32).clamp(150, 850)))
}

/// A pane's thread: its own window, child of the frame, and its own message loop.
fn pane_thread(side: u8, frame: isize) {
    SIDE.set(side);
    sh::init();
    unsafe {
        ui::init_scale();
        let inst = GetModuleHandleW(ptr::null());
        let p = CreateWindowExW(0, w("RustExplorer").as_ptr(), ptr::null(), WS_CHILD | WS_CLIPCHILDREN | WS_CLIPSIBLINGS | WS_VISIBLE, 0, 0, 10, 10, frame as HWND, ptr::null_mut(), inst, ptr::null());
        PANES[side as usize - 1].store(p as isize, Relaxed);
        PostMessageW(frame as HWND, WM_RELAYOUT, 0, 0);
        if side == 1 { PostMessageW(p, WM_DUAL, 1, 0); }
        pump(p);
    }
}

/// main() of rust-commander: the frame, two pane threads, and the frame's message loop.
pub unsafe fn run(inst: HINSTANCE) { unsafe {
    let cls = w("RustCommander");
    let bg = CreateSolidBrush(ui::pal().bg);
    RegisterClassW(&WNDCLASSW { style: CS_DBLCLKS, lpfnWndProc: Some(frame_proc), hInstance: inst, lpszClassName: cls.as_ptr(), hCursor: LoadCursorW(ptr::null_mut(), IDC_ARROW), hIcon: LoadIconW(inst, 1 as _), hbrBackground: bg, ..std::mem::zeroed() });
    let saved = fs::read_to_string(frame_file()).ok().as_deref().and_then(parse_frame);
    let f = CreateWindowExW(0, cls.as_ptr(), w("WinRust Commander").as_ptr(), WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN, CW_USEDEFAULT, CW_USEDEFAULT, CW_USEDEFAULT, CW_USEDEFAULT, ptr::null_mut(), ptr::null_mut(), inst, ptr::null());
    FRAME.store(f as isize, Relaxed);
    winrust_common::icons::apply(f, 1);
    ui::dark_title(f);
    let mut wpl: WINDOWPLACEMENT = std::mem::zeroed();
    wpl.length = size_of::<WINDOWPLACEMENT>() as u32;
    match saved {
        Some((max, r, ratio)) => {
            RATIO.store(ratio, Relaxed);
            wpl.showCmd = if max { SW_SHOWMAXIMIZED } else { SW_SHOWNORMAL } as u32;
            wpl.rcNormalPosition = r;
        }
        None => { // a first start: most of the monitor under the pointer
            let mut pt = POINT { x: 0, y: 0 };
            GetCursorPos(&mut pt);
            let mut mi: MONITORINFO = std::mem::zeroed();
            mi.cbSize = size_of::<MONITORINFO>() as u32;
            GetMonitorInfoW(MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST), &mut mi);
            let r = mi.rcWork;
            let (dw, dh) = ((r.right - r.left) / 20, (r.bottom - r.top) / 20);
            wpl.showCmd = SW_SHOWNORMAL as u32;
            wpl.rcNormalPosition = RECT { left: r.left + dw, top: r.top + dh, right: r.right - dw, bottom: r.bottom - dh };
        }
    }
    SetWindowPlacement(f, &wpl);
    SetTimer(f, 1, 150, None);
    // the system image list is made once per process: made here, the two panes never race for it (a pane without one
    // showed no icons at all)
    let mut fi: windows_sys::Win32::UI::Shell::SHFILEINFOW = std::mem::zeroed();
    windows_sys::Win32::UI::Shell::SHGetFileInfoW(w("C:\\").as_ptr(), 0, &mut fi, size_of::<windows_sys::Win32::UI::Shell::SHFILEINFOW>() as u32, windows_sys::Win32::UI::Shell::SHGFI_SYSICONINDEX | windows_sys::Win32::UI::Shell::SHGFI_SMALLICON);
    for side in [1u8, 2] { let fr = f as isize; std::thread::spawn(move || pane_thread(side, fr)); }
    // the colour picker (Win+Shift+C) lives in a resident `--toys` process: make sure one runs
    if FindWindowW(w("RustToys").as_ptr(), ptr::null()).is_null() && let Ok(exe) = env::current_exe() {
        let _ = std::process::Command::new(exe).arg("--toys").spawn();
    }
    winrust_common::fg::force(f);
    let mut msg = std::mem::zeroed();
    while GetMessageW(&mut msg, ptr::null_mut(), 0, 0) > 0 {
        TranslateMessage(&msg);
        DispatchMessageW(&msg);
    }
}}

#[cfg(test)]
mod tests {
    #[test]
    fn frame_place_round_trips_and_rejects_junk() {
        let (max, r, ratio) = super::parse_frame("normal 10 20 1210 920 420").unwrap();
        assert!(!max);
        assert_eq!((r.left, r.top, r.right, r.bottom, ratio), (10, 20, 1210, 920, 420));
        assert!(super::parse_frame("max 0 0 50 50 500").is_none());
        assert_eq!(super::parse_frame("max 0 0 1000 800 990").unwrap().2, 850);
    }

    #[test]
    fn panes_leave_a_gap_at_the_splitter() {
        let [l, r] = super::pane_rects(1000, 600);
        assert!(l.right < r.left);
        assert!(l.left >= 0 && r.right <= 1000);
    }
}
