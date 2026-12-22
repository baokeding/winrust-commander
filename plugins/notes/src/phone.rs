//! The "Phone" window: the switch, and the address as a QR code.

use crate::{clip, w, web};
use std::ptr;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::{HiDpi::GetDpiForWindow, Input::KeyboardAndMouse::EnableWindow, WindowsAndMessaging::*};

const SWITCH: i32 = 1;
const COPY: i32 = 3;

fn hint(on: bool) -> &'static str {
    if web::address().is_none() { return t!("Tailscale не запущен на этом компьютере. Включите его и откройте это окно снова.", "Tailscale is not running on this computer. Turn it on and open this window again.", zh: "这台电脑没有连上 Tailscale。先打开 Tailscale，再打开这个窗口。", tw: "這台電腦沒有連上 Tailscale。請先開啟 Tailscale，再開啟這個視窗。"); }
    if on { t!("Включите Tailscale на телефоне и отсканируйте код камерой. Затем добавьте страницу на главный экран. Код открывает все заметки: не показывайте его другим.",
        "Turn on Tailscale on the phone and scan the code with the camera. Then add the page to the home screen. The code opens all notes: do not show it to others.",
        zh: "手机先打开 Tailscale，再用相机扫码。打开后可以「添加到主屏幕」，以后像 App 一样点开。二维码能打开全部笔记，不要给别人看。",
        tw: "手機先開啟 Tailscale，再用相機掃碼。開啟後可以「加入主畫面」，以後像 App 一樣點開。QR 碼能開啟全部筆記，請勿給別人看。") }
    else { t!("Телефон увидит и сможет менять заметки, пока этот компьютер включён. Доступ только через вашу сеть Tailscale, в интернет ничего не выкладывается. Небольшая служба будет запускаться при входе в систему.",
        "The phone can read and change the notes while this computer is on. Only through your own Tailscale network; nothing is put on the internet. A small service will start at sign-in.",
        zh: "开启后，电脑开着时手机就能看和改笔记。只走你自己的 Tailscale 网络，不会放到公网。会有一个很小的服务随登录自动启动，关闭后就不再运行。",
        tw: "開啟後，電腦開著時手機就能看和改筆記。只走你自己的 Tailscale 網路，不會放到公網。會有一個很小的服務隨登入自動啟動，關閉後就不再執行。") }
}

unsafe extern "system" fn proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT { unsafe {
    let sc = |n: i32| n * GetDpiForWindow(h) as i32 / 96;
    match m {
        WM_COMMAND => {
            match wp as i32 & 0xFFFF {
                SWITCH => {
                    if let Err(e) = web::switch(web::key().is_none()) { MessageBoxW(h, w(&e.to_string()).as_ptr(), w("WinRust Notes").as_ptr(), MB_ICONWARNING); }
                    labels(h);
                    InvalidateRect(h, ptr::null(), 1);
                }
                COPY => if let Some(u) = web::url() { clip::put_text(h, &u) },
                2 => { DestroyWindow(h); } // Esc
                _ => {}
            }
            0
        }
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = std::mem::zeroed();
            let dc = BeginPaint(h, &mut ps);
            let mut rc: RECT = std::mem::zeroed();
            GetClientRect(h, &mut rc);
            let url = web::url();
            let mut top = sc(20);
            if let Some(q) = url.as_ref().and_then(|u| qrcodegen::QrCode::encode_text(u, qrcodegen::QrCodeEcc::Medium).ok()) {
                let cell = sc(260) / (q.size() + 8);
                let left = (rc.right - cell * q.size()) / 2;
                top += cell * 4;
                let black = GetStockObject(BLACK_BRUSH);
                for y in 0..q.size() { for x in 0..q.size() { if q.get_module(x, y) {
                    let r = RECT { left: left + x * cell, top: top + y * cell, right: left + (x + 1) * cell, bottom: top + (y + 1) * cell };
                    FillRect(dc, &r, black);
                } } }
                top += cell * (q.size() + 4);
            }
            let old = SelectObject(dc, SendMessageW(GetDlgItem(h, SWITCH), WM_GETFONT, 0, 0) as _);
            SetBkMode(dc, TRANSPARENT as i32);
            let mut r = RECT { left: sc(24), top, right: rc.right - sc(24), bottom: rc.bottom - sc(56) };
            DrawTextW(dc, w(hint(url.is_some())).as_ptr(), -1, &mut r, DT_WORDBREAK | DT_NOPREFIX);
            SelectObject(dc, old);
            EndPaint(h, &ps);
            0
        }
        WM_CLOSE => { DestroyWindow(h); 0 }
        WM_DESTROY => {
            let o = GetWindow(h, GW_OWNER);
            EnableWindow(o, 1);
            SetForegroundWindow(o);
            0
        }
        _ => DefWindowProcW(h, m, wp, lp),
    }
}}

unsafe fn labels(h: HWND) { unsafe {
    let on = web::key().is_some();
    SetWindowTextW(GetDlgItem(h, SWITCH), w(if on { t!("Выключить", "Turn off", zh: "关闭手机访问", tw: "關閉手機存取") } else { t!("Включить", "Turn on", zh: "开启手机访问", tw: "開啟手機存取") }).as_ptr());
    ShowWindow(GetDlgItem(h, COPY), if on { SW_SHOW } else { SW_HIDE });
}}

pub unsafe fn show(owner: HWND, font: HFONT) { unsafe {
    let inst = GetModuleHandleW(ptr::null());
    let cls = w("WinRustNotesPhone");
    let mut c: WNDCLASSW = std::mem::zeroed();
    c.lpfnWndProc = Some(proc);
    c.hInstance = inst;
    c.lpszClassName = cls.as_ptr();
    c.hbrBackground = GetStockObject(WHITE_BRUSH);
    c.hCursor = LoadCursorW(ptr::null_mut(), IDC_ARROW);
    RegisterClassW(&c);
    let sc = |n: i32| n * GetDpiForWindow(owner) as i32 / 96;
    let mut o: RECT = std::mem::zeroed();
    GetWindowRect(owner, &mut o);
    let (cw, ch) = (sc(400), sc(520));
    let h = CreateWindowExW(WS_EX_DLGMODALFRAME, cls.as_ptr(), w(t!("Заметки на телефоне", "Notes on the phone", zh: "手机访问", tw: "手機存取")).as_ptr(), WS_POPUP | WS_CAPTION | WS_SYSMENU | WS_CLIPCHILDREN,
        (o.left + o.right - cw) / 2, (o.top + o.bottom - ch) / 2, cw, ch, owner, ptr::null_mut(), inst, ptr::null());
    if h.is_null() { return; }
    let mut rc: RECT = std::mem::zeroed();
    GetClientRect(h, &mut rc);
    for (id, x) in [(SWITCH, sc(24)), (COPY, sc(200))] {
        let b = CreateWindowExW(0, w("BUTTON").as_ptr(), w(t!("Копировать адрес", "Copy the address", zh: "复制网址", tw: "複製網址")).as_ptr(), WS_CHILD | WS_VISIBLE | WS_TABSTOP, x, rc.bottom - sc(46), sc(160), sc(32), h, id as usize as _, inst, ptr::null());
        SendMessageW(b, WM_SETFONT, font as usize, 0);
    }
    labels(h);
    EnableWindow(owner, 0);
    ShowWindow(h, SW_SHOW);
}}
