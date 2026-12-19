//! `--toys`: the small resident helper that replaces PowerToys' Color Picker. Started at sign-in (HKCU Run, set by
//! `--toys-install`), one per session. Win+Shift+C: a magnifier follows the pointer showing the pixels around it and the
//! colour under it; a click copies that colour as #RRGGBB (Shift+click: rgb(r, g, b)), Esc or a right click cancels,
//! the arrow keys move the pointer one pixel. The last colours are kept in colors.txt next to the explorer's settings.
//! While another program (PowerToys) holds the hotkey, registering is retried every 10 s.

use super::*;
use std::cell::Cell;
use windows_sys::Win32::Graphics::Gdi::{BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, CreateFontW, CreatePen, CreateSolidBrush, DeleteDC, DeleteObject, DrawTextW, FillRect, FrameRect, GetDC, GetPixel, LineTo, MoveToEx, ReleaseDC, SelectObject, SetBkMode, SetStretchBltMode, SetTextColor, StretchBlt, COLORONCOLOR, DT_LEFT, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER, PS_SOLID, SRCCOPY, TRANSPARENT, HDC};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{RegisterHotKey, MOD_NOREPEAT, MOD_SHIFT, MOD_WIN};

const HOTKEY: i32 = 1;
const GRID: i32 = 11;   // pixels shown across
const CELL: i32 = 12;   // each magnified
const BAR: i32 = 30;    // the colour line under the grid
const TOAST_MS: u32 = 1600;

thread_local! {
    static WIN: Cell<isize> = const { Cell::new(0) };   // the magnifier
    static TOAST: Cell<isize> = const { Cell::new(0) };
    static PICKING: Cell<bool> = const { Cell::new(false) };
    static MHOOK: Cell<isize> = const { Cell::new(0) };
    static KHOOK: Cell<isize> = const { Cell::new(0) };
    static HAVE_KEY: Cell<bool> = const { Cell::new(false) };
    static LAST: Cell<(u32, bool)> = const { Cell::new((0, false)) }; // the colour picked, as rgb() text?
}

pub fn hex(c: u32) -> String { format!("#{:02X}{:02X}{:02X}", c & 0xFF, (c >> 8) & 0xFF, (c >> 16) & 0xFF) }
pub fn rgb_text(c: u32) -> String { format!("rgb({}, {}, {})", c & 0xFF, (c >> 8) & 0xFF, (c >> 16) & 0xFF) }

fn history_file() -> PathBuf { place_file().with_file_name("colors.txt") }

/// Newest first, no repeats, at most 30.
fn remember(c: &str) {
    let f = history_file();
    let old = fs::read_to_string(&f).unwrap_or_default();
    let mut v: Vec<&str> = old.lines().filter(|l| !l.trim().is_empty() && *l != c).collect();
    v.insert(0, c);
    v.truncate(30);
    let _ = fs::create_dir_all(f.parent().unwrap_or(&f));
    let _ = fs::write(f, v.join("\n") + "\n");
}

fn magnifier_size() -> (i32, i32) { (ui::sc(GRID * CELL), ui::sc(GRID * CELL + BAR)) }

/// The magnifier sits below-right of the pointer, flipped where the screen ends.
fn magnifier_pos(pt: POINT) -> (i32, i32) {
    let (w, h) = magnifier_size();
    let gap = ui::sc(24);
    unsafe {
        let (vx, vy) = (GetSystemMetrics(SM_XVIRTUALSCREEN), GetSystemMetrics(SM_YVIRTUALSCREEN));
        let (vw, vh) = (GetSystemMetrics(SM_CXVIRTUALSCREEN), GetSystemMetrics(SM_CYVIRTUALSCREEN));
        let x = if pt.x + gap + w > vx + vw { pt.x - gap - w } else { pt.x + gap };
        let y = if pt.y + gap + h > vy + vh { pt.y - gap - h } else { pt.y + gap };
        (x, y)
    }
}

unsafe fn paint_magnifier(win: HWND) { unsafe {
    let mut pt = POINT { x: 0, y: 0 };
    GetCursorPos(&mut pt);
    let (w, h) = magnifier_size();
    let dc = GetDC(win);
    let mem = CreateCompatibleDC(dc);
    let bmp = CreateCompatibleBitmap(dc, w, h);
    let ob = SelectObject(mem, bmp as _);
    let scr = GetDC(ptr::null_mut());
    let half = GRID / 2;
    let gw = ui::sc(GRID * CELL);
    SetStretchBltMode(mem, COLORONCOLOR as _);
    StretchBlt(mem, 0, 0, gw, gw, scr, pt.x - half, pt.y - half, GRID, GRID, SRCCOPY);
    let c = GetPixel(scr, pt.x, pt.y);
    ReleaseDC(ptr::null_mut(), scr);
    // the centre pixel framed
    let cell = gw / GRID;
    let r = RECT { left: half * cell, top: half * cell, right: (half + 1) * cell, bottom: (half + 1) * cell };
    let lum = (c & 0xFF) * 3 + ((c >> 8) & 0xFF) * 6 + ((c >> 16) & 0xFF);
    let fr = CreateSolidBrush(if lum > 1280 { 0 } else { 0xFFFFFF });
    FrameRect(mem, &r, fr);
    DeleteObject(fr as _);
    // the bar: swatch and text
    let pal = ui::pal();
    let bg = CreateSolidBrush(pal.bg);
    FillRect(mem, &RECT { left: 0, top: gw, right: w, bottom: h }, bg);
    DeleteObject(bg as _);
    let sw = CreateSolidBrush(c);
    let pad = ui::sc(5);
    FillRect(mem, &RECT { left: pad, top: gw + pad, right: pad + ui::sc(BAR) - 2 * pad, bottom: h - pad }, sw);
    DeleteObject(sw as _);
    let font = CreateFontW(-ui::sc(13), 0, 0, 0, 600, 0, 0, 0, 1, 0, 0, 5, 0, crate::w("Consolas").as_ptr());
    let of = SelectObject(mem, font as _);
    SetBkMode(mem, TRANSPARENT as _);
    SetTextColor(mem, pal.text);
    let s: Vec<u16> = hex(c).encode_utf16().collect();
    let mut tr = RECT { left: ui::sc(BAR) + pad, top: gw, right: w, bottom: h };
    DrawTextW(mem, s.as_ptr() as _, s.len() as i32, &mut tr, DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX);
    SelectObject(mem, of);
    DeleteObject(font as _);
    let edge = CreatePen(PS_SOLID, 1, pal.line);
    let op = SelectObject(mem, edge as _);
    MoveToEx(mem, 0, gw, ptr::null_mut());
    LineTo(mem, w, gw);
    SelectObject(mem, op);
    DeleteObject(edge as _);
    BitBlt(dc, 0, 0, w, h, mem, 0, 0, SRCCOPY);
    SelectObject(mem, ob);
    DeleteObject(bmp as _);
    DeleteDC(mem);
    ReleaseDC(win, dc);
}}

unsafe fn follow() { unsafe {
    let win = WIN.get() as HWND;
    if win.is_null() { return; }
    let mut pt = POINT { x: 0, y: 0 };
    GetCursorPos(&mut pt);
    let (x, y) = magnifier_pos(pt);
    let (w, h) = magnifier_size();
    SetWindowPos(win, HWND_TOPMOST, x, y, w, h, SWP_NOACTIVATE | SWP_SHOWWINDOW);
    paint_magnifier(win);
}}

unsafe extern "system" fn mouse_hook(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT { unsafe {
    if code >= 0 && PICKING.get() {
        match wp as u32 {
            WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN => return 1, // swallowed: nothing under the pointer is clicked
            WM_LBUTTONUP => { let shift = GetKeyState(VK_SHIFT as i32) < 0; finish(true, shift); return 1; }
            WM_RBUTTONUP | WM_MBUTTONUP => { finish(false, false); return 1; }
            WM_MOUSEMOVE => { follow(); }
            _ => {}
        }
    }
    CallNextHookEx(ptr::null_mut(), code, wp, lp)
}}

unsafe extern "system" fn key_hook(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT { unsafe {
    if code >= 0 && PICKING.get() && (wp as u32 == WM_KEYDOWN || wp as u32 == WM_SYSKEYDOWN) {
        let k = &*(lp as *const KBDLLHOOKSTRUCT);
        let mut pt = POINT { x: 0, y: 0 };
        GetCursorPos(&mut pt);
        match k.vkCode {
            0x1B => { finish(false, false); return 1; }                   // Esc
            0x0D => { finish(true, GetKeyState(VK_SHIFT as i32) < 0); return 1; } // Enter picks too
            0x25 => { SetCursorPos(pt.x - 1, pt.y); follow(); return 1; }
            0x27 => { SetCursorPos(pt.x + 1, pt.y); follow(); return 1; }
            0x26 => { SetCursorPos(pt.x, pt.y - 1); follow(); return 1; }
            0x28 => { SetCursorPos(pt.x, pt.y + 1); follow(); return 1; }
            _ => {}
        }
    }
    CallNextHookEx(ptr::null_mut(), code, wp, lp)
}}

unsafe fn start(host: HWND) { unsafe {
    if PICKING.replace(true) { return; }
    let inst = GetModuleHandleW(ptr::null());
    if WIN.get() == 0 {
        let win = CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT | WS_EX_LAYERED, w("RustToysMag").as_ptr(), ptr::null(), WS_POPUP, 0, 0, 10, 10, ptr::null_mut(), ptr::null_mut(), inst, ptr::null());
        SetLayeredWindowAttributes(win, 0, 255, LWA_ALPHA);
        WIN.set(win as isize);
    }
    MHOOK.set(SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_hook), inst, 0) as isize);
    KHOOK.set(SetWindowsHookExW(WH_KEYBOARD_LL, Some(key_hook), inst, 0) as isize);
    SetTimer(host, 2, 30, None); // repaints while the pointer rests (the screen under it may change)
    follow();
}}

unsafe fn finish(pick: bool, as_rgb: bool) { unsafe {
    if !PICKING.replace(false) { return; }
    for h in [MHOOK.replace(0), KHOOK.replace(0)] { if h != 0 { UnhookWindowsHookEx(h as _); } }
    let win = WIN.get() as HWND;
    ShowWindow(win, SW_HIDE);
    let host = FindWindowW(w("RustToys").as_ptr(), ptr::null());
    KillTimer(host, 2);
    if !pick { return; }
    let mut pt = POINT { x: 0, y: 0 };
    GetCursorPos(&mut pt);
    let scr = GetDC(ptr::null_mut());
    let c = GetPixel(scr, pt.x, pt.y);
    ReleaseDC(ptr::null_mut(), scr);
    let text = if as_rgb { rgb_text(c) } else { hex(c) };
    let _ = sh::clip_text(host, &text);
    remember(&hex(c));
    LAST.set((c, as_rgb));
    toast(pt);
}}

/// A small note by the pointer: the colour and that it was copied. Goes by itself.
unsafe fn toast(pt: POINT) { unsafe {
    let (w, h) = (ui::sc(230), ui::sc(44));
    if TOAST.get() == 0 {
        let t = CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, crate::w("RustToysToast").as_ptr(), ptr::null(), WS_POPUP, 0, 0, w, h, ptr::null_mut(), ptr::null_mut(), GetModuleHandleW(ptr::null()), ptr::null());
        TOAST.set(t as isize);
    }
    let t = TOAST.get() as HWND;
    let (x, y) = magnifier_pos(pt);
    SetWindowPos(t, HWND_TOPMOST, x, y, w, h, SWP_NOACTIVATE | SWP_SHOWWINDOW);
    InvalidateRect(t, ptr::null(), 1);
    SetTimer(t, 1, TOAST_MS, None);
}}

unsafe fn paint_toast(t: HWND, dc: HDC) { unsafe {
    let mut rc: RECT = std::mem::zeroed();
    GetClientRect(t, &mut rc);
    let pal = ui::pal();
    let bg = CreateSolidBrush(pal.bg);
    FillRect(dc, &rc, bg);
    DeleteObject(bg as _);
    let line = CreateSolidBrush(pal.accent);
    FrameRect(dc, &rc, line);
    DeleteObject(line as _);
    let (c, as_rgb) = LAST.get();
    let pad = ui::sc(8);
    let sw = CreateSolidBrush(c);
    FillRect(dc, &RECT { left: pad, top: pad, right: rc.bottom - pad + pad, bottom: rc.bottom - pad }, sw);
    DeleteObject(sw as _);
    let font = CreateFontW(-ui::sc(14), 0, 0, 0, 500, 0, 0, 0, 1, 0, 0, 5, 0, w("Microsoft YaHei UI").as_ptr());
    let of = SelectObject(dc, font as _);
    SetBkMode(dc, TRANSPARENT as _);
    SetTextColor(dc, pal.text);
    let s = format!("{}  {}", if as_rgb { rgb_text(c) } else { hex(c) }, t!("скопирован", "copied", zh: "已复制", tw: "已複製"));
    let ws: Vec<u16> = s.encode_utf16().collect();
    let mut tr = RECT { left: rc.bottom + pad, top: 0, right: rc.right, bottom: rc.bottom };
    DrawTextW(dc, ws.as_ptr() as _, ws.len() as i32, &mut tr, DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX);
    SelectObject(dc, of);
    DeleteObject(font as _);
}}

unsafe extern "system" fn toast_proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT { unsafe {
    match m {
        WM_PAINT => {
            let mut ps: windows_sys::Win32::Graphics::Gdi::PAINTSTRUCT = std::mem::zeroed();
            let dc = windows_sys::Win32::Graphics::Gdi::BeginPaint(h, &mut ps);
            paint_toast(h, dc);
            windows_sys::Win32::Graphics::Gdi::EndPaint(h, &ps);
            0
        }
        WM_TIMER => { KillTimer(h, 1); ShowWindow(h, SW_HIDE); 0 }
        WM_MOUSEACTIVATE => MA_NOACTIVATE as isize,
        _ => DefWindowProcW(h, m, wp, lp),
    }
}}

fn grab_hotkey(host: HWND) -> bool {
    let ok = unsafe { RegisterHotKey(host, HOTKEY, MOD_WIN | MOD_SHIFT | MOD_NOREPEAT, b'C' as u32) } != 0;
    HAVE_KEY.set(ok);
    ok
}

unsafe extern "system" fn host_proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT { unsafe {
    match m {
        WM_HOTKEY if wp == HOTKEY as usize => { start(h); 0 }
        WM_TIMER if wp == 1 => { if !HAVE_KEY.get() && grab_hotkey(h) { KillTimer(h, 1); } 0 } // PowerToys let go of it
        WM_TIMER if wp == 2 => { if PICKING.get() { paint_magnifier(WIN.get() as HWND); } 0 }
        // a second `--toys` (or rust-commander --pick-color) asks this one to pick now
        WM_APP => { start(h); 0 }
        WM_DESTROY => { PostQuitMessage(0); 0 }
        _ => DefWindowProcW(h, m, wp, lp),
    }
}}

unsafe extern "system" fn mag_proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT { unsafe {
    match m {
        WM_PAINT => {
            let mut ps: windows_sys::Win32::Graphics::Gdi::PAINTSTRUCT = std::mem::zeroed();
            windows_sys::Win32::Graphics::Gdi::BeginPaint(h, &mut ps);
            windows_sys::Win32::Graphics::Gdi::EndPaint(h, &ps);
            paint_magnifier(h);
            0
        }
        WM_MOUSEACTIVATE => MA_NOACTIVATE as isize,
        _ => DefWindowProcW(h, m, wp, lp),
    }
}}

/// `--toys`: runs until sign-out. `--pick-color`: asks the running one to pick now (or starts one that picks).
pub fn run(pick_now: bool) {
    unsafe {
        let existing = FindWindowW(w("RustToys").as_ptr(), ptr::null());
        if !existing.is_null() {
            if pick_now { PostMessageW(existing, WM_APP, 0, 0); }
            return;
        }
        let inst = GetModuleHandleW(ptr::null());
        for (name, p) in [("RustToys", host_proc as unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT), ("RustToysMag", mag_proc), ("RustToysToast", toast_proc)] {
            let cls = w(name);
            RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(p), hInstance: inst, lpszClassName: cls.as_ptr(), hCursor: LoadCursorW(ptr::null_mut(), IDC_ARROW), ..std::mem::zeroed() });
        }
        // a message-only window cannot get WM_HOTKEY reliably on every build: a hidden top-level one instead
        let host = CreateWindowExW(WS_EX_TOOLWINDOW, w("RustToys").as_ptr(), w("WinRust Toys").as_ptr(), WS_POPUP, 0, 0, 0, 0, ptr::null_mut(), ptr::null_mut(), inst, ptr::null());
        if !grab_hotkey(host) { SetTimer(host, 1, 10_000, None); }
        if pick_now { PostMessageW(host, WM_APP, 0, 0); }
        let mut msg = std::mem::zeroed();
        while GetMessageW(&mut msg, ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const RUN_NAME: &str = "WinRust Toys";

/// `--toys-install` / `--toys-uninstall`: start with Windows (this user only), or not.
pub fn install(on: bool) -> Result<(), String> {
    use windows_sys::Win32::System::Registry::{RegDeleteKeyValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ};
    let (key, name) = (w(RUN_KEY), w(RUN_NAME));
    let r = if on {
        let exe = env::current_exe().map_err(|e| e.to_string())?;
        let cmd = w(&format!("\"{}\" --toys", exe.display()));
        unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr(), REG_SZ, cmd.as_ptr() as _, (cmd.len() * 2) as u32) }
    } else {
        unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr()) }
    };
    if r == 0 || !on && r == 2 { Ok(()) } else { Err(format!("registry error {r}")) }
}

#[cfg(test)]
mod tests {
    #[test]
    fn colour_text_is_rgb_order() {
        let c = 0x00_33_22_11; // COLORREF: 0x00BBGGRR
        assert_eq!(super::hex(c), "#112233");
        assert_eq!(super::rgb_text(c), "rgb(17, 34, 51)");
    }
}
