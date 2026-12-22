//! `--remind`, started by the Task Scheduler: a small window in the corner with the tasks whose time has come. It takes no
//! focus from what the user types, stays until it is answered, and the process ends with it.

use crate::{tasks::{self, Due, Op, Task}, w};
use std::{cell::RefCell, ptr};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::{Diagnostics::Debug::MessageBeep, LibraryLoader::GetModuleHandleW};
use windows_sys::Win32::UI::{HiDpi::{GetDpiForSystem, GetDpiForWindow}, WindowsAndMessaging::*};

const CLASS: &str = "WinRustNotesRemind";
const MOST: usize = 6;
const ROW: i32 = 92;

thread_local! { static ROWS: RefCell<(Vec<Option<Task>>, HFONT, HFONT)> = const { RefCell::new((vec![], ptr::null_mut(), ptr::null_mut())) }; }

pub fn run() { unsafe {
    let v = tasks::due_now();
    tasks::mark_shown(&v); // before the window: a crash must not ring again and again
    let _ = tasks::schedule();
    if v.is_empty() { return; }
    let inst = GetModuleHandleW(ptr::null());
    let cls = w(CLASS);
    let mut c: WNDCLASSW = std::mem::zeroed();
    c.lpfnWndProc = Some(proc);
    c.hInstance = inst;
    c.lpszClassName = cls.as_ptr();
    c.hbrBackground = GetStockObject(WHITE_BRUSH);
    c.hCursor = LoadCursorW(ptr::null_mut(), IDC_ARROW);
    c.hIcon = LoadIconW(inst, 1 as _);
    RegisterClassW(&c);
    let s = |n: i32| n * GetDpiForSystem() as i32 / 96;
    let mut area: RECT = std::mem::zeroed();
    SystemParametersInfoW(SPI_GETWORKAREA, 0, &raw mut area as _, 0);
    // above a reminder that still waits
    let (mut bottom, mut other) = (area.bottom - s(12), ptr::null_mut());
    loop {
        other = FindWindowExW(ptr::null_mut(), other, cls.as_ptr(), ptr::null());
        if other.is_null() { break; }
        let mut r: RECT = std::mem::zeroed();
        GetWindowRect(other, &mut r);
        if r.top - s(12) > area.top + s(200) { bottom = bottom.min(r.top - s(8)); }
    }
    let rows = v.len().min(MOST);
    let title = if v.len() > MOST { tf!("Напоминания: {}", "Reminders: {}", zh: "任务提醒（共 {} 条，其余在任务列表里）", tw: "任務提醒（共 {} 條，其餘在任務清單裡）", v.len()) } else { t!("Напоминание", "Reminder", zh: "任务提醒", tw: "任務提醒").to_string() };
    let mut r = RECT { left: 0, top: 0, right: s(400), bottom: s(ROW) * rows as i32 + s(6) };
    let (style, ex) = (WS_POPUP | WS_CAPTION | WS_SYSMENU | WS_CLIPCHILDREN, WS_EX_TOPMOST);
    AdjustWindowRectEx(&mut r, style, 0, ex);
    let (cx, cy) = (r.right - r.left, r.bottom - r.top);
    let f = |px: i32, weight| CreateFontW(-s(px), 0, 0, 0, weight, 0, 0, 0, DEFAULT_CHARSET as u32, 0, 0, CLEARTYPE_QUALITY as u32, 0, w("Microsoft YaHei UI").as_ptr());
    let (small, bold) = (f(13, 400), f(15, 600));
    ROWS.set((v.into_iter().take(MOST).map(Some).collect(), small, bold));
    let h = CreateWindowExW(ex, cls.as_ptr(), w(&title).as_ptr(), style, area.right - cx - s(12), (bottom - cy).max(area.top), cx, cy, ptr::null_mut(), ptr::null_mut(), inst, ptr::null());
    if h.is_null() { return; }
    for i in 0..rows as i32 {
        for (k, t) in [t!("Готово", "Done", zh: "完成", tw: "完成"), t!("Позже", "Later", zh: "稍后提醒", tw: "稍後提醒"), t!("Открыть", "Open", zh: "打开笔记", tw: "開啟筆記")].iter().enumerate() {
            let b = CreateWindowExW(0, w("BUTTON").as_ptr(), w(t).as_ptr(), WS_CHILD | WS_VISIBLE | WS_TABSTOP, s(16) + k as i32 * s(124), s(ROW) * i + s(56), s(118), s(28), h, (i * 10 + k as i32 + 100) as usize as _, inst, ptr::null());
            SendMessageW(b, WM_SETFONT, small as usize, 0);
        }
    }
    ShowWindow(h, SW_SHOWNOACTIVATE);
    MessageBeep(MB_ICONINFORMATION);
    let mut m: MSG = std::mem::zeroed();
    while GetMessageW(&mut m, ptr::null_mut(), 0, 0) > 0 {
        if IsDialogMessageW(h, &m) == 0 { TranslateMessage(&m); DispatchMessageW(&m); }
    }
}}

fn later(h: HWND, at: POINT) -> Option<Due> { unsafe {
    let n = Due::now();
    let v = [(Due(n.0 + 10), t!("Через 10 минут", "In 10 minutes", zh: "10 分钟后", tw: "10 分鐘後")), (Due(n.0 + 60), t!("Через час", "In an hour", zh: "1 小时后", tw: "1 小時後")), (n.at(1, 9), t!("Завтра 9:00", "Tomorrow 9:00", zh: "明天 9:00", tw: "明天 9:00"))];
    let m = CreatePopupMenu();
    for (i, x) in v.iter().enumerate() { AppendMenuW(m, MF_STRING, i + 1, w(x.1).as_ptr()); }
    let i = TrackPopupMenu(m, TPM_RETURNCMD, at.x, at.y, 0, h, ptr::null());
    DestroyMenu(m);
    v.get((i as usize).wrapping_sub(1)).map(|x| x.0)
}}

unsafe extern "system" fn proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT { unsafe {
    let s = |n: i32| n * GetDpiForWindow(h) as i32 / 96;
    match m {
        WM_COMMAND => {
            let id = wp as i32 & 0xFFFF;
            if id == 2 { DestroyWindow(h); return 0; } // Esc
            if id < 100 { return 0; }
            let (i, k) = ((id as usize - 100) / 10, id % 10);
            let Some(t) = ROWS.with_borrow(|r| r.0.get(i).cloned().flatten()) else { return 0 };
            let done = match k {
                0 => tasks::act(&t, Op::Done(true)),
                1 => {
                    let mut r: RECT = std::mem::zeroed();
                    GetWindowRect(lp as HWND, &mut r);
                    let Some(d) = later(h, POINT { x: r.left, y: r.bottom }) else { return 0 };
                    tasks::act(&t, Op::Due(Some(d)))
                }
                _ => std::env::current_exe().and_then(|e| std::process::Command::new(e).arg(&t.path).spawn()).map(|_| ()),
            };
            if let Err(e) = done { MessageBoxW(h, w(&e.to_string()).as_ptr(), w("WinRust Notes").as_ptr(), MB_ICONWARNING); return 0; }
            let _ = tasks::schedule();
            if k == 2 { return 0; }
            for b in 0..3 { ShowWindow(GetDlgItem(h, 100 + i as i32 * 10 + b), SW_HIDE); }
            let left = ROWS.with_borrow_mut(|r| { r.0[i] = None; r.0.iter().flatten().count() });
            if left == 0 { DestroyWindow(h); } else { InvalidateRect(h, ptr::null(), 1); }
            0
        }
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = std::mem::zeroed();
            let dc = BeginPaint(h, &mut ps);
            let mut rc: RECT = std::mem::zeroed();
            GetClientRect(h, &mut rc);
            SetBkMode(dc, TRANSPARENT as i32);
            ROWS.with_borrow(|(rows, small, bold)| {
                for (i, t) in rows.iter().enumerate() {
                    let y = s(ROW) * i as i32;
                    let flags = DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX | DT_END_ELLIPSIS;
                    let mut r = RECT { left: s(16), top: y + s(8), right: rc.right - s(16), bottom: y + s(32) };
                    let old = SelectObject(dc, *bold);
                    let Some(t) = t else { SetTextColor(dc, 0x808080); DrawTextW(dc, w(t!("Готово", "Done", zh: "已处理", tw: "已處理")).as_ptr(), -1, &mut r, flags); SelectObject(dc, old); continue };
                    SetTextColor(dc, 0x1F1F1F);
                    DrawTextW(dc, w(&t.text).as_ptr(), -1, &mut r, flags);
                    SelectObject(dc, *small);
                    SetTextColor(dc, 0x777777);
                    (r.top, r.bottom) = (y + s(32), y + s(52));
                    DrawTextW(dc, w(&format!("{}   {}", t.due.map(Due::short).unwrap_or_default(), crate::store::stem(&t.path))).as_ptr(), -1, &mut r, flags);
                    SelectObject(dc, old);
                }
            });
            EndPaint(h, &ps);
            0
        }
        WM_CLOSE => { DestroyWindow(h); 0 }
        WM_DESTROY => { PostQuitMessage(0); 0 }
        _ => DefWindowProcW(h, m, wp, lp),
    }
}}
