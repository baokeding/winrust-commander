//! The small window for a task: its words and the time of its reminder.

use crate::{tasks::Due, w};
use std::{cell::RefCell, ptr};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, SYSTEMTIME, WPARAM};
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Controls::*;
use windows_sys::Win32::UI::{HiDpi::GetDpiForWindow, Input::KeyboardAndMouse::{EnableWindow, SetFocus}, WindowsAndMessaging::*};

const WORDS: i32 = 10;
const ON: i32 = 11;
const WHEN: i32 = 12;
const QUICK: i32 = 20; // and the next three

thread_local! { static DONE: RefCell<Option<Option<(String, Option<Due>)>>> = const { RefCell::new(None) }; } // None while open

fn quick(i: i32) -> Due {
    let n = Due::now();
    match i { 0 => Due(n.0 + 60), 1 => n.at((n.hm().0 >= 18) as i64, 18), 2 => n.at(1, 9), _ => n.at(7 - n.weekday(), 9) }
}
fn quick_name(i: i32) -> &'static str {
    match i {
        0 => t!("Через час", "In an hour", zh: "1 小时后", tw: "1 小時後"),
        1 => if Due::now().hm().0 >= 18 { t!("Завтра 18:00", "Tomorrow 18:00", zh: "明天 18:00", tw: "明天 18:00") } else { t!("Сегодня 18:00", "Today 18:00", zh: "今天 18:00", tw: "今天 18:00") },
        2 => t!("Завтра 9:00", "Tomorrow 9:00", zh: "明天 9:00", tw: "明天 9:00"),
        _ => t!("Понедельник 9:00", "Monday 9:00", zh: "下周一 9:00", tw: "下週一 9:00"),
    }
}

unsafe fn put_time(h: HWND, d: Due) { unsafe {
    let ((y, m, day), (hh, mm)) = (d.ymd(), d.hm());
    let s = SYSTEMTIME { wYear: y as u16, wMonth: m as u16, wDayOfWeek: 0, wDay: day as u16, wHour: hh as u16, wMinute: mm as u16, wSecond: 0, wMilliseconds: 0 };
    SendMessageW(GetDlgItem(h, WHEN), DTM_SETSYSTEMTIME, GDT_VALID as usize, &raw const s as isize);
    SendMessageW(GetDlgItem(h, ON), BM_SETCHECK, 1, 0);
}}

unsafe fn accept(h: HWND) { unsafe {
    let e = GetDlgItem(h, WORDS);
    let mut b = vec![0u16; GetWindowTextLengthW(e) as usize + 1];
    let n = GetWindowTextW(e, b.as_mut_ptr(), b.len() as i32) as usize;
    let words = String::from_utf16_lossy(&b[..n]).trim().to_string();
    if words.is_empty() { SetFocus(e); return; }
    let mut due = None;
    if SendMessageW(GetDlgItem(h, ON), BM_GETCHECK, 0, 0) == 1 {
        let mut s: SYSTEMTIME = std::mem::zeroed();
        SendMessageW(GetDlgItem(h, WHEN), DTM_GETSYSTEMTIME, 0, &raw mut s as isize);
        due = Due::new(s.wYear as i64, s.wMonth as i64, s.wDay as i64, s.wHour as i64, s.wMinute as i64);
        if due.is_none_or(|d| d <= Due::now()) {
            MessageBoxW(h, w(t!("Это время уже прошло.", "That time has already passed.", zh: "这个时间已经过了，请选一个以后的时间。", tw: "這個時間已經過了，請選一個之後的時間。")).as_ptr(), w("WinRust Notes").as_ptr(), MB_ICONINFORMATION);
            return;
        }
    }
    DONE.set(Some(Some((words, due))));
    DestroyWindow(h);
}}

unsafe extern "system" fn proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT { unsafe {
    match m {
        WM_COMMAND => {
            match wp as i32 & 0xFFFF {
                1 => accept(h),
                2 => { DestroyWindow(h); }
                i @ QUICK..=23 => put_time(h, quick(i - QUICK)),
                _ => {}
            }
            0
        }
        WM_NOTIFY if (*(lp as *const NMHDR)).code == DTN_DATETIMECHANGE => { SendMessageW(GetDlgItem(h, ON), BM_SETCHECK, 1, 0); 0 }
        WM_CTLCOLORSTATIC | WM_CTLCOLORBTN => GetStockObject(WHITE_BRUSH) as isize,
        WM_CLOSE => { DestroyWindow(h); 0 }
        WM_DESTROY => {
            let o = GetWindow(h, GW_OWNER);
            EnableWindow(o, 1);
            SetForegroundWindow(o);
            DONE.with_borrow_mut(|d| { d.get_or_insert(None); });
            0
        }
        _ => DefWindowProcW(h, m, wp, lp),
    }
}}

/// Waits for the answer. `words`: of a task that exists (shown, not changed here); None asks for new ones.
pub unsafe fn ask(owner: HWND, font: HFONT, words: Option<&str>, due: Option<Due>) -> Option<(String, Option<Due>)> { unsafe {
    let inst = GetModuleHandleW(ptr::null());
    let cls = w("WinRustNotesTask");
    let mut c: WNDCLASSW = std::mem::zeroed();
    c.lpfnWndProc = Some(proc);
    c.hInstance = inst;
    c.lpszClassName = cls.as_ptr();
    c.hbrBackground = GetStockObject(WHITE_BRUSH);
    c.hCursor = LoadCursorW(ptr::null_mut(), IDC_ARROW);
    RegisterClassW(&c);
    InitCommonControlsEx(&INITCOMMONCONTROLSEX { dwSize: 8, dwICC: ICC_DATE_CLASSES });
    let s = |n: i32| n * GetDpiForWindow(owner) as i32 / 96;
    let mut o: RECT = std::mem::zeroed();
    GetWindowRect(owner, &mut o);
    let (cw, ch) = (s(440), s(250));
    let title = if words.is_some() { t!("Напоминание", "Reminder", zh: "设置提醒", tw: "設定提醒") } else { t!("Новая задача", "New task", zh: "新任务", tw: "新任務") };
    let h = CreateWindowExW(WS_EX_DLGMODALFRAME, cls.as_ptr(), w(title).as_ptr(), WS_POPUP | WS_CAPTION | WS_SYSMENU | WS_CLIPCHILDREN, (o.left + o.right - cw) / 2, (o.top + o.bottom - ch) / 2, cw, ch, owner, ptr::null_mut(), inst, ptr::null());
    if h.is_null() { return None; }
    let mut rc: RECT = std::mem::zeroed();
    GetClientRect(h, &mut rc);
    let right = rc.right - s(20);
    let make = |cls: &str, text: &str, style: u32, id: i32, x: i32, y: i32, cx: i32, cy: i32| {
        let c = CreateWindowExW(0, w(cls).as_ptr(), w(text).as_ptr(), WS_CHILD | WS_VISIBLE | style, x, y, cx, cy, h, id as usize as _, inst, ptr::null());
        SendMessageW(c, WM_SETFONT, font as usize, 0);
        c
    };
    let e = make("EDIT", words.unwrap_or(""), WS_TABSTOP | WS_BORDER | ES_AUTOHSCROLL as u32 | if words.is_some() { ES_READONLY as u32 } else { 0 }, WORDS, s(20), s(18), right - s(20), s(28));
    SendMessageW(e, EM_SETCUEBANNER, 1, w(t!("Что сделать?", "What is to be done?", zh: "要做什么？", tw: "要做什麼？")).as_ptr() as isize);
    make("BUTTON", t!("Напомнить", "Remind me", zh: "提醒我", tw: "提醒我"), WS_TABSTOP | BS_AUTOCHECKBOX as u32, ON, s(20), s(62), s(110), s(26));
    let d = make("SysDateTimePick32", "", WS_TABSTOP, WHEN, s(134), s(61), s(200), s(28));
    SendMessageW(d, DTM_SETFORMATW, 0, w("yyyy-MM-dd  HH:mm").as_ptr() as isize);
    let q = (right - s(20) - s(18)) / 4;
    for i in 0..4 { make("BUTTON", quick_name(i), WS_TABSTOP, QUICK + i, s(20) + i * (q + s(6)), s(104), q, s(30)); }
    make("BUTTON", t!("Готово", "OK", zh: "确定", tw: "確定"), WS_TABSTOP | BS_DEFPUSHBUTTON as u32, 1, right - s(196), rc.bottom - s(48), s(94), s(32));
    make("BUTTON", t!("Отмена", "Cancel", zh: "取消", tw: "取消"), WS_TABSTOP, 2, right - s(94), rc.bottom - s(48), s(94), s(32));
    put_time(h, due.unwrap_or_else(|| quick(2)));
    if words.is_none() { SendMessageW(GetDlgItem(h, ON), BM_SETCHECK, 0, 0); }
    DONE.set(None);
    EnableWindow(owner, 0);
    ShowWindow(h, SW_SHOW);
    SetFocus(if words.is_some() { d } else { e });
    let mut m: MSG = std::mem::zeroed();
    while DONE.with_borrow(Option::is_none) {
        if GetMessageW(&mut m, ptr::null_mut(), 0, 0) <= 0 { PostQuitMessage(0); return None; }
        if IsDialogMessageW(h, &m) == 0 { TranslateMessage(&m); DispatchMessageW(&m); }
    }
    DONE.take().flatten()
}}
