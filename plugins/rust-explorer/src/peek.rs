//! Peek (the PowerToys tool of that name): Space or Ctrl+Space on a file shows it in a window of its own.
//! Pictures are drawn by us; anything with a Windows preview handler (PDF, Office, code, fonts, video...) is shown by
//! that handler inside the window; other text is shown read-only; everything else gets its big icon, size and date.
//! In the window: Left / Right = the previous / next item of the list, Enter = open it, Esc / Space = close.

use super::*;
use std::cell::Cell;
use windows_sys::Win32::Graphics::Gdi::{AlphaBlend, BeginPaint, BLENDFUNCTION, CreateCompatibleDC, CreateFontW, CreateSolidBrush, DeleteDC, DeleteObject, DrawTextW, EndPaint, FillRect, GetMonitorInfoW, GetObjectW, MonitorFromWindow, SelectObject, SetBkColor, SetBkMode, SetTextColor, BITMAP, DT_CENTER, DT_NOPREFIX, DT_WORDBREAK, MONITORINFO, MONITOR_DEFAULTTONEAREST, PAINTSTRUCT, TRANSPARENT, HDC};

const CLASS: &str = "RustPeek";
const PREVIEW_HANDLER_IID: &str = "{8895b1c6-b41f-4c1c-a562-0d564250836f}";

thread_local! {
    static WIN: Cell<isize> = const { Cell::new(0) };
    static PANE: Cell<isize> = const { Cell::new(0) };
    static BMP: Cell<isize> = const { Cell::new(0) };     // the picture (or the big icon) being shown
    static EDIT: Cell<isize> = const { Cell::new(0) };    // the text box of a text file
    static FONT: Cell<isize> = const { Cell::new(0) };
    static INFO: RefCell<String> = const { RefCell::new(String::new()) }; // the lines under an icon
    static PICTURE: Cell<bool> = const { Cell::new(false) }; // BMP is the file itself, not its icon
    static HANDLER: RefCell<Option<windows::Win32::UI::Shell::IPreviewHandler>> = const { RefCell::new(None) };
    static CUR: RefCell<PathBuf> = const { RefCell::new(PathBuf::new()) };
}

pub(crate) fn is_picture(p: &Path) -> bool {
    let e = p.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    matches!(e.as_str(), "jpg" | "jpeg" | "jpe" | "jfif" | "png" | "gif" | "bmp" | "dib" | "webp" | "tif" | "tiff" | "ico" | "heic" | "heif" | "avif" | "jxr" | "wdp" | "dds")
}

/// Text we can show ourselves: small enough and no NUL in its first 8 KB (UTF-16 with a BOM is fine too).
fn read_text(p: &Path) -> Option<String> {
    let len = fs::metadata(p).ok()?.len();
    if len > 8 << 20 { return None; }
    let mut b = fs::read(p).ok()?;
    b.truncate(1 << 20);
    if b.starts_with(&[0xFF, 0xFE]) {
        let u: Vec<u16> = b[2..].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        return Some(String::from_utf16_lossy(&u));
    }
    if b[..b.len().min(8192)].contains(&0) { return None; }
    let s = match std::str::from_utf8(b.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(&b)) {
        Ok(s) => s.to_string(),
        Err(_) => ansi(&b), // a GBK / ANSI file
    };
    Some(s)
}

fn ansi(b: &[u8]) -> String {
    use windows_sys::Win32::Globalization::{MultiByteToWideChar, CP_ACP};
    let n = unsafe { MultiByteToWideChar(CP_ACP, 0, b.as_ptr(), b.len() as i32, ptr::null_mut(), 0) };
    if n <= 0 { return String::from_utf8_lossy(b).into_owned(); }
    let mut w = vec![0u16; n as usize];
    unsafe { MultiByteToWideChar(CP_ACP, 0, b.as_ptr(), b.len() as i32, w.as_mut_ptr(), n) };
    String::from_utf16_lossy(&w)
}

/// "\n" -> "\r\n" for the EDIT control, without doubling existing CRs.
fn crlf(s: &str) -> String {
    let mut o = String::with_capacity(s.len() + s.len() / 20);
    let mut prev = '\0';
    for c in s.chars() {
        if c == '\n' && prev != '\r' { o.push('\r'); }
        o.push(c);
        prev = c;
    }
    o
}

/// The item's picture (the file itself for a picture, else its thumbnail or icon), at most `size` on a side.
/// The pane's thread is an OLE apartment already: no CoInitialize here (sh::image would unbalance it).
fn picture(p: &Path, size: i32) -> isize {
    use windows::{core::PCWSTR, Win32::{Foundation::SIZE, UI::Shell::{IShellItemImageFactory, SHCreateItemFromParsingName, SIIGBF_BIGGERSIZEOK, SIIGBF_RESIZETOFIT}}};
    let wp = w(&p.to_string_lossy());
    unsafe {
        SHCreateItemFromParsingName::<_, _, IShellItemImageFactory>(PCWSTR(wp.as_ptr()), None)
            .and_then(|f| f.GetImage(SIZE { cx: size, cy: size }, SIIGBF_RESIZETOFIT | SIIGBF_BIGGERSIZEOK))
            .map(|b| b.0 as isize).unwrap_or(0)
    }
}

/// The registered preview handler of the file's type, set up on `win` and showing the file.
fn handler(p: &Path, win: HWND, rc: RECT) -> Option<windows::Win32::UI::Shell::IPreviewHandler> {
    use windows::{core::{Interface, PCWSTR, PWSTR}, Win32::{Foundation::{HWND as WH, RECT as WR}, System::Com::{CLSIDFromString, CoCreateInstance, CLSCTX_INPROC_SERVER, CLSCTX_LOCAL_SERVER, STGM_READ}, UI::Shell::{AssocQueryStringW, IInitializeWithItem, IPreviewHandler, IPreviewHandlerVisuals, IShellItem, SHCreateItemFromParsingName, SHCreateStreamOnFileEx, ASSOCF_INIT_DEFAULTTOSTAR, ASSOCSTR_SHELLEXTENSION, PropertiesSystem::{IInitializeWithFile, IInitializeWithStream}}}};
    let ext = format!(".{}", p.extension()?.to_string_lossy());
    let (we, wi) = (w(&ext), w(PREVIEW_HANDLER_IID));
    let mut buf = [0u16; 64];
    let mut n = buf.len() as u32;
    unsafe {
        AssocQueryStringW(ASSOCF_INIT_DEFAULTTOSTAR, ASSOCSTR_SHELLEXTENSION, PCWSTR(we.as_ptr()), PCWSTR(wi.as_ptr()), Some(PWSTR(buf.as_mut_ptr())), &mut n).ok().ok()?;
        let clsid = CLSIDFromString(PCWSTR(buf.as_ptr())).ok()?;
        let ph: IPreviewHandler = CoCreateInstance(&clsid, None, CLSCTX_INPROC_SERVER | CLSCTX_LOCAL_SERVER).ok()?;
        let wp = w(&p.to_string_lossy());
        let mut ready = false;
        if let Ok(i) = ph.cast::<IInitializeWithFile>() { ready = i.Initialize(PCWSTR(wp.as_ptr()), STGM_READ.0).is_ok(); }
        if !ready && let Ok(i) = ph.cast::<IInitializeWithStream>() && let Ok(s) = SHCreateStreamOnFileEx(PCWSTR(wp.as_ptr()), STGM_READ.0, 0, false, None) {
            ready = i.Initialize(&s, STGM_READ.0).is_ok();
        }
        if !ready && let Ok(i) = ph.cast::<IInitializeWithItem>() && let Ok(it) = SHCreateItemFromParsingName::<_, _, IShellItem>(PCWSTR(wp.as_ptr()), None) {
            ready = i.Initialize(&it, STGM_READ.0).is_ok();
        }
        if !ready { return None; }
        if let Ok(v) = ph.cast::<IPreviewHandlerVisuals>() {
            let pal = ui::pal();
            let _ = v.SetBackgroundColor(windows::Win32::Foundation::COLORREF(pal.bg));
            let _ = v.SetTextColor(windows::Win32::Foundation::COLORREF(pal.text));
        }
        let r = WR { left: rc.left, top: rc.top, right: rc.right, bottom: rc.bottom };
        ph.SetWindow(WH(win as _), &r).ok()?;
        if ph.DoPreview().is_err() { let _ = ph.Unload(); return None; }
        Some(ph)
    }
}

unsafe fn clear() { unsafe {
    if let Some(h) = HANDLER.with_borrow_mut(Option::take) { let _ = h.Unload(); }
    let b = BMP.replace(0);
    if b != 0 { DeleteObject(b as _); }
    let e = EDIT.replace(0);
    if e != 0 { DestroyWindow(e as HWND); }
    INFO.with_borrow_mut(String::clear);
    PICTURE.set(false);
}}

fn client(win: HWND) -> RECT {
    let mut rc: RECT = unsafe { std::mem::zeroed() };
    unsafe { GetClientRect(win, &mut rc) };
    rc
}

/// Shows `p` in the window (made if needed).
unsafe fn show(p: PathBuf) { unsafe {
    let win = WIN.get() as HWND;
    clear();
    let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| p.to_string_lossy().into_owned());
    SetWindowTextW(win, w(&format!("{name} — {}", t!("Просмотр", "Peek", zh: "速览", tw: "速覽"))).as_ptr());
    CUR.with_borrow_mut(|c| *c = p.clone());
    let rc = client(win);
    let big = (rc.right - rc.left).max(rc.bottom - rc.top).max(256);
    if p.is_file() && is_picture(&p) {
        let b = picture(&p, big);
        if b != 0 { BMP.set(b); PICTURE.set(true); InvalidateRect(win, ptr::null(), 1); return; }
    }
    if p.is_file() && let Some(h) = handler(&p, win, rc) {
        HANDLER.with_borrow_mut(|x| *x = Some(h));
        InvalidateRect(win, ptr::null(), 1);
        return;
    }
    if p.is_file() && let Some(text) = read_text(&p) {
        let e = CreateWindowExW(0, w("EDIT").as_ptr(), w(&crlf(&text)).as_ptr(),
            WS_CHILD | WS_VISIBLE | WS_VSCROLL | WS_HSCROLL | ES_MULTILINE as u32 | ES_READONLY as u32 | ES_AUTOVSCROLL as u32 | ES_AUTOHSCROLL as u32,
            0, 0, rc.right, rc.bottom, win, ptr::null_mut(), GetModuleHandleW(ptr::null()), ptr::null());
        SendMessageW(e, WM_SETFONT, FONT.get() as usize, 1);
        SendMessageW(e, EM_SETLIMITTEXT, 0, 0);
        EDIT.set(e as isize);
        SetFocus(win); // keys stay ours: Esc / Space / arrows
        return;
    }
    // anything else: the big icon (or thumbnail), and what it is
    BMP.set(picture(&p, 256));
    let md = fs::metadata(&p).ok();
    let mut lines = vec![name];
    if let Some(m) = &md {
        if m.is_dir() {
            let n = fs::read_dir(&p).map(|d| d.count()).unwrap_or(0);
            lines.push(tf!("Папка, {} объектов", "Folder, {} items", zh: "文件夹，{} 个项目", tw: "資料夾，{} 個項目", n));
        } else {
            lines.push(size_text(m.len()));
        }
        lines.push(date_text(m.last_write_time()));
    }
    INFO.with_borrow_mut(|s| *s = lines.join("\n"));
    InvalidateRect(win, ptr::null(), 1);
}}

unsafe fn paint(win: HWND) { unsafe {
    let mut ps: PAINTSTRUCT = std::mem::zeroed();
    let dc = BeginPaint(win, &mut ps);
    let rc = client(win);
    let pal = ui::pal();
    let bg = CreateSolidBrush(pal.bg);
    FillRect(dc, &rc, bg);
    DeleteObject(bg as _);
    let b = BMP.get();
    if b != 0 {
        let mut bm: BITMAP = std::mem::zeroed();
        GetObjectW(b as _, size_of::<BITMAP>() as i32, &mut bm as *mut _ as _);
        let (cw, ch) = (rc.right, rc.bottom);
        let room_h = if PICTURE.get() { ch } else { ch * 2 / 3 };
        // fit, never enlarge a small picture past its size
        let k = (cw as f64 / bm.bmWidth.max(1) as f64).min(room_h as f64 / bm.bmHeight.max(1) as f64).min(1.0);
        let (dw, dh) = ((bm.bmWidth as f64 * k) as i32, (bm.bmHeight as f64 * k) as i32);
        let (x, y) = ((cw - dw) / 2, if PICTURE.get() { (ch - dh) / 2 } else { (room_h - dh) / 2 + ui::sc(20) });
        let mdc = CreateCompatibleDC(dc);
        let o = SelectObject(mdc, b as _);
        let bf = BLENDFUNCTION { BlendOp: 0, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: 1 }; // AC_SRC_ALPHA
        AlphaBlend(dc, x, y, dw, dh, mdc, 0, 0, bm.bmWidth, bm.bmHeight, bf);
        SelectObject(mdc, o);
        DeleteDC(mdc);
        let info = INFO.with_borrow(Clone::clone);
        if !info.is_empty() { text(dc, &info, RECT { left: ui::sc(20), top: y + dh + ui::sc(16), right: cw - ui::sc(20), bottom: ch }); }
    }
    EndPaint(win, &ps);
}}

unsafe fn text(dc: HDC, s: &str, mut r: RECT) { unsafe {
    let o = SelectObject(dc, FONT.get() as _);
    SetBkMode(dc, TRANSPARENT as _);
    SetTextColor(dc, ui::pal().text);
    let ws: Vec<u16> = s.encode_utf16().collect();
    DrawTextW(dc, ws.as_ptr() as _, ws.len() as i32, &mut r, DT_CENTER | DT_WORDBREAK | DT_NOPREFIX);
    SelectObject(dc, o);
}}

unsafe fn layout(win: HWND) { unsafe {
    let rc = client(win);
    let e = EDIT.get() as HWND;
    if !e.is_null() { MoveWindow(e, 0, 0, rc.right, rc.bottom, 1); }
    HANDLER.with_borrow(|h| if let Some(h) = h {
        let _ = h.SetRect(&windows::Win32::Foundation::RECT { left: 0, top: 0, right: rc.right, bottom: rc.bottom });
    });
    if PICTURE.get() { // a bigger window deserves a sharper picture
        let p = CUR.with_borrow(Clone::clone);
        let big = rc.right.max(rc.bottom);
        let b = picture(&p, big);
        if b != 0 { let old = BMP.replace(b); if old != 0 { DeleteObject(old as _); } }
    }
    InvalidateRect(win, ptr::null(), 1);
}}

unsafe extern "system" fn proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT { unsafe {
    match m {
        WM_ERASEBKGND => 1,
        WM_PAINT => { paint(h); 0 }
        WM_EXITSIZEMOVE => { layout(h); 0 }
        WM_SIZE => {
            // live while dragging: cheap moves only; the picture is decoded again at the end of the drag
            let rc = client(h);
            let e = EDIT.get() as HWND;
            if !e.is_null() { MoveWindow(e, 0, 0, rc.right, rc.bottom, 1); }
            HANDLER.with_borrow(|x| if let Some(x) = x { let _ = x.SetRect(&windows::Win32::Foundation::RECT { left: 0, top: 0, right: rc.right, bottom: rc.bottom }); });
            if wp == SIZE_MAXIMIZED as usize || wp == SIZE_RESTORED as usize && GetCapture().is_null() && PICTURE.get() { layout(h); }
            InvalidateRect(h, ptr::null(), 1);
            0
        }
        WM_CTLCOLORSTATIC | WM_CTLCOLOREDIT => {
            let dc = wp as HDC;
            SetTextColor(dc, ui::pal().text);
            SetBkColor(dc, ui::pal().bg);
            thread_local!(static BR: Cell<isize> = const { Cell::new(0) });
            if BR.get() == 0 { BR.set(CreateSolidBrush(ui::pal().bg) as isize); }
            BR.get()
        }
        WM_CLOSE => { close(); 0 }
        _ => DefWindowProcW(h, m, wp, lp),
    }
}}

/// Hides the window and lets the handler go (it may keep the file open).
pub fn close() {
    let win = WIN.get() as HWND;
    if win.is_null() { return; }
    unsafe {
        clear();
        ShowWindow(win, SW_HIDE);
        let pane = PANE.get() as HWND;
        if !pane.is_null() { PostMessageW(pane, dual::WM_DUAL, 1, 0); } // the list gets the keys back
    }
}

/// WM_DESTROY of the pane: the window goes too (only its own thread may destroy it).
pub fn destroy() {
    let win = WIN.replace(0) as HWND;
    if win.is_null() { return; }
    unsafe { clear(); DestroyWindow(win); }
    let f = FONT.replace(0);
    if f != 0 { unsafe { DeleteObject(f as _) }; }
}

pub fn visible() -> bool {
    let win = WIN.get() as HWND;
    !win.is_null() && unsafe { IsWindowVisible(win) } != 0
}

/// Space / Ctrl+Space in the list: peek at `p`, or close the window when it already shows it.
pub unsafe fn toggle(pane: HWND, p: PathBuf) { unsafe {
    if visible() && CUR.with_borrow(|c| *c == p) { close(); return; }
    PANE.set(pane as isize);
    if WIN.get() == 0 {
        let inst = GetModuleHandleW(ptr::null());
        let cls = w(CLASS);
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(proc), hInstance: inst, lpszClassName: cls.as_ptr(), hCursor: LoadCursorW(ptr::null_mut(), IDC_ARROW), hIcon: LoadIconW(inst, 1 as _), ..std::mem::zeroed() });
        let root = GetAncestor(pane, GA_ROOT);
        let mut mi: MONITORINFO = std::mem::zeroed();
        mi.cbSize = size_of::<MONITORINFO>() as u32;
        GetMonitorInfoW(MonitorFromWindow(root, MONITOR_DEFAULTTONEAREST), &mut mi);
        let r = mi.rcWork;
        let (ww, wh) = ((r.right - r.left) * 3 / 5, (r.bottom - r.top) * 3 / 4);
        let win = CreateWindowExW(0, cls.as_ptr(), ptr::null(), (WS_OVERLAPPEDWINDOW & !WS_MINIMIZEBOX) | WS_CLIPCHILDREN, // minimized, an owned window is a lost strip
            r.left + (r.right - r.left - ww) / 2, r.top + (r.bottom - r.top - wh) / 2, ww, wh, root, ptr::null_mut(), inst, ptr::null());
        ui::dark_title(win);
        let font = CreateFontW(-ui::sc(15), 0, 0, 0, 400, 0, 0, 0, 1, 0, 0, 5, 0, w("Consolas").as_ptr());
        FONT.set(font as isize);
        WIN.set(win as isize);
    }
    let win = WIN.get() as HWND;
    ShowWindow(win, SW_SHOWNORMAL);
    show(p);
    if EDIT.get() == 0 && HANDLER.with_borrow(Option::is_none) { SetFocus(win); }
    SetForegroundWindow(win);
}}

/// Left / Right in the window: the previous / next row of the pane's list, selected there too.
unsafe fn step(by: isize) { unsafe {
    let pane = PANE.get() as HWND;
    let next = ST.with_borrow(|st| {
        let n = st.rows.len() as isize;
        let mut i = put(st.list, LVM_GETNEXTITEM, usize::MAX, LVNI_FOCUSED as isize);
        loop {
            i += by;
            if i < 0 || i >= n { return None; }
            let r = &st.rows[i as usize];
            if !r.hdr && r.name != BIN { return Some((st.list, i, st.dir.join(&r.name))); }
        }
    });
    let Some((list, i, p)) = next else { return };
    let mut none: LVITEMW = std::mem::zeroed();
    none.stateMask = LVIS_SELECTED | LVIS_FOCUSED;
    put(list, LVM_SETITEMSTATE, usize::MAX, &none as *const _ as isize);
    let mut it: LVITEMW = std::mem::zeroed();
    it.stateMask = LVIS_SELECTED | LVIS_FOCUSED;
    it.state = LVIS_SELECTED | LVIS_FOCUSED;
    put(list, LVM_SETITEMSTATE, i as usize, &it as *const _ as isize);
    put(list, LVM_ENSUREVISIBLE, i as usize, 0);
    let _ = pane;
    show(p);
}}

/// The pane's message loop looks here first: keys meant for the peek window. True = handled.
pub unsafe fn key(msg: &MSG) -> bool { unsafe {
    let win = WIN.get() as HWND;
    if win.is_null() || msg.message != WM_KEYDOWN || !visible() { return false; }
    if msg.hwnd != win && IsChild(win, msg.hwnd) == 0 { return false; }
    let ctrl = GetKeyState(VK_CONTROL as i32) < 0;
    match msg.wParam as u32 {
        0x1B | 0x20 => { close(); true }                  // Esc, Space
        0x25 | 0x26 if !ctrl && EDIT.get() == 0 || msg.wParam == 0x25 => { step(-1); true } // Left (Up too when no text box)
        0x27 | 0x28 if !ctrl && EDIT.get() == 0 || msg.wParam == 0x27 => { step(1); true }  // Right (Down too)
        0x0D => { // Enter: open it in its own app
            let p = CUR.with_borrow(Clone::clone);
            let pane = PANE.get() as HWND;
            close();
            activate(pane, p, false);
            true
        }
        _ => false,
    }
}}

#[cfg(test)]
mod tests {
    #[test]
    fn crlf_does_not_double_returns() {
        assert_eq!(super::crlf("a\nb\r\nc"), "a\r\nb\r\nc");
    }

    #[test]
    fn text_detection() {
        let d = std::env::temp_dir().join(format!("peek-test-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let t = d.join("a.txt");
        std::fs::write(&t, "你好\nworld").unwrap();
        assert_eq!(super::read_text(&t).as_deref(), Some("你好\nworld"));
        let b = d.join("b.bin");
        std::fs::write(&b, [1u8, 0, 2, 3]).unwrap();
        assert!(super::read_text(&b).is_none());
        let _ = std::fs::remove_dir_all(&d);
        assert!(super::is_picture(std::path::Path::new("x.JPG")));
    }
}
