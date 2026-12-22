//! The notes window: the list on the left, a row of buttons and the text on the right. Text is saved by itself a moment
//! after the last key, and when another note is opened or the window closes.

use crate::{clip::{self, Pasted}, html, model::*, phone, rich::{self, Rich}, store::{self, Meta}, tasks::{self, Due, Op, Task}, tidy::{self, Grid}, w};
use std::{cell::{Cell, RefCell}, collections::HashMap, fs, path::{Path, PathBuf}, ptr, rc::Rc};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, SYSTEMTIME, WPARAM, FILETIME};
use windows_sys::Win32::Graphics::{Dwm::DwmSetWindowAttribute, Gdi::*};
use windows_sys::Win32::System::{DataExchange::COPYDATASTRUCT, LibraryLoader::{GetModuleHandleW, LoadLibraryW}};
use windows_sys::Win32::UI::Controls::{Dialogs::*, *};
use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::Shell::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

pub enum Ask { Show, Open(PathBuf), New(Option<PathBuf>) }

pub const CLASS: &str = "WinRustNotes";
const SEARCH: i32 = 1;
const LIST: i32 = 2;
const TEXT: i32 = 3;
const T_SAVE: usize = 1; // the pause after the last key
const T_LOOK: usize = 2; // did the phone change the open note (only while this window is in front)
const T_FIND: usize = 3;

const NEW: i32 = 100;
const BOLD: i32 = 101;
const ITALIC: i32 = 102;
const UNDER: i32 = 103;
const STRIKE: i32 = 104;
const HEADING: i32 = 105;
const MARK: i32 = 106;
const COLOR: i32 = 107;
const BULLETS: i32 = 108;
const NUMBERS: i32 = 109;
const CHECKS: i32 = 110;
const PICTURE: i32 = 111;
const RULE: i32 = 112;
const UNDO: i32 = 113;
const REDO: i32 = 114;
const PHONE: i32 = 115;
const MORE: i32 = 116;
const TIDY: i32 = 117;
const TABLE: i32 = 118;
const REMIND: i32 = 119;
const DELETE: i32 = 120;
const TAB_NOTES: i32 = 121;
const TAB_TASKS: i32 = 122;
const WM_FAILED: u32 = WM_APP + 1; // a reminder could not be set
const M_FOLDER: i32 = 200;
const M_MOVE: i32 = 201;
const M_COPY_AS: i32 = 202;
const M_REVEAL: i32 = 203;
const M_FILE: i32 = 204;
const M_DELETE: i32 = 205;
const M_SAVE: i32 = 206;

struct Button { id: i32, glyph: &'static str, tip: &'static str, rc: Cell<RECT> }

struct App {
    h: HWND, list: HWND, search: HWND, tips: HWND, text: Rich, light: bool,
    ui: Cell<HFONT>, bold: Cell<HFONT>, glyph: Cell<HFONT>, side: HBRUSH, page: HBRUSH,
    buttons: Vec<Button>, hot: Cell<i32>, state: RefCell<String>,
    rows: RefCell<Vec<Meta>>, words: RefCell<HashMap<PathBuf, (u64, String)>>, // the text of each note once searched
    path: RefCell<Option<PathBuf>>, dir: RefCell<PathBuf>, ver: Cell<u64>, // the open note; `dir`: where a new one goes
    in_tasks: Cell<bool>, tasks: RefCell<Vec<Task>>, seen: RefCell<tasks::Cache>, bar: Cell<i32>, // the list shows tasks; `bar`: height of the buttons
    dirty: Cell<bool>, loading: Cell<bool>, on: Cell<u32>, // `on`: a bit per button that shows pressed
}

thread_local! { static APP: RefCell<Option<Rc<App>>> = const { RefCell::new(None) }; }
fn app() -> Option<Rc<App>> { APP.with_borrow(Clone::clone) }

fn note_title() -> &'static str { t!("Заметки", "Notes", zh: "笔记", tw: "筆記", ja: "ノート", ko: "메모") }

fn ask_text(a: &Ask) -> String {
    match a { Ask::Show => "s".into(), Ask::Open(p) => format!("o{}", std::path::absolute(p).unwrap_or(p.clone()).display()), Ask::New(d) => format!("n{}", d.as_ref().map(|d| d.display().to_string()).unwrap_or_default()) }
}

pub fn run(a: Ask) { unsafe {
    let cls = w(CLASS);
    let first = FindWindowW(cls.as_ptr(), ptr::null());
    let text = ask_text(&a);
    if !first.is_null() && std::env::var_os("WINRUST_NOTES_DIR").is_none() {
        let d = w(&text);
        let c = COPYDATASTRUCT { dwData: 1, cbData: d.len() as u32 * 2, lpData: d.as_ptr() as _ };
        SetForegroundWindow(first);
        SendMessageW(first, WM_COPYDATA, 0, &raw const c as isize);
        return;
    }
    windows_sys::Win32::System::Ole::OleInitialize(ptr::null_mut()); // RichEdit's clipboard and drops
    LoadLibraryW(w("Msftedit.dll").as_ptr());
    let inst = GetModuleHandleW(ptr::null());
    let mut c: WNDCLASSW = std::mem::zeroed();
    c.lpfnWndProc = Some(proc);
    c.hInstance = inst;
    c.lpszClassName = cls.as_ptr();
    c.hCursor = LoadCursorW(ptr::null_mut(), IDC_ARROW);
    c.hIcon = LoadIconW(inst, 1 as _);
    RegisterClassW(&c);
    let h = CreateWindowExW(WS_EX_ACCEPTFILES, cls.as_ptr(), w(note_title()).as_ptr(), WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN, CW_USEDEFAULT, CW_USEDEFAULT, 1000, 700, ptr::null_mut(), ptr::null_mut(), inst, ptr::null());
    if h.is_null() { return; }
    let place: Vec<i32> = fs::read_to_string(store::config("window.txt")).unwrap_or_default().split_whitespace().filter_map(|n| n.parse().ok()).collect();
    let s = |n: i32| n * GetDpiForWindow(h) as i32 / 96;
    let mut max = false;
    if let [x, y, cx, cy, m] = place[..] {
        let r = RECT { left: x, top: y, right: x + cx, bottom: y + cy };
        if !MonitorFromRect(&r, MONITOR_DEFAULTTONULL).is_null() { SetWindowPos(h, ptr::null_mut(), x, y, cx.max(400), cy.max(300), SWP_NOZORDER); }
        max = m == 1;
    } else { SetWindowPos(h, ptr::null_mut(), 0, 0, s(1000), s(700), SWP_NOZORDER | SWP_NOMOVE); }
    refresh();
    let start = app().and_then(|a| a.rows.borrow().first().map(|m| m.path.clone()));
    match (&a, start) { (Ask::Show, Some(p)) => open(&p), (Ask::Show, None) => new(None), _ => { asked(&text); } }
    ShowWindow(h, if max { SW_SHOWMAXIMIZED } else { SW_SHOW });
    SetForegroundWindow(h);
    let mut m: MSG = std::mem::zeroed();
    while GetMessageW(&mut m, ptr::null_mut(), 0, 0) > 0 {
        if m.message == WM_KEYDOWN && key(&m) { continue; }
        let dlg = GetAncestor(m.hwnd, GA_ROOT);
        if dlg != h && !dlg.is_null() && IsDialogMessageW(dlg, &m) != 0 { continue; }
        TranslateMessage(&m);
        DispatchMessageW(&m);
    }
}}

/// What another start of the program wants from this window.
fn asked(s: &str) -> isize {
    match s.split_at_checked(1) {
        Some(("o", p)) => open(Path::new(p)),
        Some(("t", m)) => if let Some((t, op)) = tasks::unpack(m) { return if task_change(&t, op) { 2 } else { 1 }; },
        Some(("n", d)) => new((!d.is_empty()).then(|| d.into())),
        _ => {}
    }
    1
}

fn key(m: &MSG) -> bool {
    let Some(a) = app() else { return false };
    if m.hwnd != a.text.h && m.hwnd != a.search && m.hwnd != a.list { return false; }
    let down = |k: u16| unsafe { GetKeyState(k as i32) } < 0;
    let (ctrl, shift) = (down(VK_CONTROL) && !down(VK_MENU), down(VK_SHIFT));
    let k = m.wParam as u16;
    let text = m.hwnd == a.text.h;
    match k {
        _ if ctrl && k == b'N' as u16 => new(None),
        _ if ctrl && k == b'F' as u16 => unsafe { SetFocus(a.search); SendMessageW(a.search, EM_SETSEL, 0, -1); },
        _ if ctrl && k == b'S' as u16 => { save(true); }
        _ if ctrl && k == b'V' as u16 && text => paste(&a),
        _ if text && shift && k == VK_INSERT => paste(&a),
        _ if ctrl && text && k == b'B' as u16 => command(&a, BOLD),
        _ if ctrl && text && k == b'I' as u16 => command(&a, ITALIC),
        _ if ctrl && text && k == b'U' as u16 => command(&a, UNDER),
        VK_ESCAPE if m.hwnd == a.search => unsafe { SetWindowTextW(a.search, w("").as_ptr()); SetFocus(a.text.h); },
        VK_RETURN if text && !ctrl && !shift && a.text.enter_check() => {}
        VK_DELETE if m.hwnd == a.list && a.in_tasks.get() => { let t = picked(&a); if let Some(t) = t { task_change(&t, Op::Drop); } }
        VK_DELETE if m.hwnd == a.list => delete(&a),
        _ => return false,
    }
    true
}

fn status(s: &str) {
    if let Some(a) = app() { if *a.state.borrow() != s { *a.state.borrow_mut() = s.into(); bar(&a); } }
}

/// Repaints the row of buttons.
fn bar(a: &App) {
    let mut r: RECT = unsafe { std::mem::zeroed() };
    unsafe { GetClientRect(a.h, &mut r); r.bottom = a.bar.get().max(sc(a.h, 78)); InvalidateRect(a.h, &r, 0); }
    unsafe { GetClientRect(a.h, &mut r); r.top = r.bottom - sc(a.h, 24); InvalidateRect(a.h, &r, 0); }
}

fn sc(h: HWND, n: i32) -> i32 { n * unsafe { GetDpiForWindow(h) } as i32 / 96 }

fn show_title(a: &App) {
    let t = a.path.borrow().as_ref().map(|p| format!("{} - {}", store::stem(p), note_title())).unwrap_or(note_title().into());
    unsafe { SetWindowTextW(a.h, w(&t).as_ptr()) };
}

/// Writes the open note if it changed. false: it could not be written, and must stay on the screen.
fn save(say: bool) -> bool {
    let Some(a) = app() else { return true };
    unsafe { KillTimer(a.h, T_SAVE) };
    if !a.dirty.get() && a.text.send(rich::EM_GETMODIFY, 0, 0) == 0 {
        if say && a.path.borrow().is_some() { status(t!("Сохранено", "Saved", zh: "已保存", tw: "已儲存")); }
        return true;
    }
    let note = a.text.get();
    let old = a.path.borrow().clone();
    if note.is_empty() && old.is_none() { a.dirty.set(false); return true; }
    let dir = a.dir.borrow().clone();
    match store::save(&note, &dir, old.as_deref(), a.ver.get()) {
        Ok(s) => {
            a.dirty.set(false);
            a.text.send(rich::EM_SETMODIFY, 0, 0);
            a.ver.set(s.ver);
            *a.path.borrow_mut() = Some(s.path);
            status(if s.clash { t!("Заметку изменили на телефоне: ваш текст сохранён отдельно", "The phone changed this note: your text is saved separately", zh: "手机也改了这条，你的内容已另存为副本", tw: "手機也改了這則，你的內容已另存為複本") } else { t!("Сохранено", "Saved", zh: "已保存", tw: "已儲存") });
            show_title(&a);
            if note.text().contains(['☐', '☑']) && let Some(p) = &*a.path.borrow() { tasks::remember(p); }
            reminders(a.h);
            refresh();
            true
        }
        Err(e) => {
            status(&tf!("Не сохранено: {}", "Not saved: {}", zh: "没有保存：{}", tw: "未儲存：{}", e));
            unsafe { SetTimer(a.h, T_SAVE, 5000, None) };
            false
        }
    }
}

/// Before the text goes away: saved, or the user lets it go.
fn leave() -> bool {
    if save(false) { return true; }
    let Some(a) = app() else { return true };
    let q = tf!("{}\n\nЗакрыть без сохранения?", "{}\n\nClose without saving?", zh: "{}\n\n要放弃这些改动吗？", tw: "{}\n\n要放棄這些變更嗎？", a.state.borrow());
    let yes = unsafe { MessageBoxW(a.h, w(&q).as_ptr(), w(note_title()).as_ptr(), MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2) } == IDYES;
    if yes { unsafe { KillTimer(a.h, T_SAVE) }; }
    yes
}

fn put(a: &App, n: &Note, path: Option<PathBuf>, ver: u64) {
    a.loading.set(true);
    a.text.set(n);
    a.loading.set(false);
    a.dirty.set(false);
    a.ver.set(ver);
    *a.path.borrow_mut() = path;
    status("");
    show_title(a);
    mark_row(a);
}

fn open(p: &Path) {
    let Some(a) = app() else { return };
    if a.path.borrow().as_deref() == Some(p) && store::version(p) == a.ver.get() { return; }
    if !leave() { return mark_row(&a); }
    match store::load(p) {
        Ok((n, v)) => put(&a, &n, Some(p.into()), v),
        Err(e) => { unsafe { MessageBoxW(a.h, w(&format!("{}\n\n{e}", p.display())).as_ptr(), w(note_title()).as_ptr(), MB_ICONWARNING) }; refresh(); }
    }
}

fn new(dir: Option<PathBuf>) {
    let Some(a) = app() else { return };
    if !leave() { return; }
    *a.dir.borrow_mut() = dir.filter(|d| d.is_dir()).unwrap_or_else(store::dir);
    put(&a, &Note::default(), None, 0);
    unsafe { SetFocus(a.text.h) };
}

/// The next reminder may be another one now. Aside: every note is read for it.
fn reminders(h: HWND) {
    let h = h as usize;
    std::thread::spawn(move || if tasks::schedule().is_err() { unsafe { PostMessageW(h as HWND, WM_FAILED, 0, 0) }; });
}

/// The selected row of the task list.
fn picked(a: &App) -> Option<Task> { a.tasks.borrow().get(unsafe { SendMessageW(a.list, LB_GETCURSEL, 0, 0) } as usize).cloned() }

/// In the text if the note is open here, else in its file.
fn task_change(t: &Task, op: Op) -> bool {
    let Some(a) = app() else { return false };
    let ok = if a.path.borrow().as_deref() == Some(&t.path) {
        look();
        let r = a.text;
        let lines: Vec<_> = r.checks().into_iter().map(|l| (l, tasks::parse(&unlinked(&r.line_text(l))).map(|x| x.1))).collect();
        let hit = lines.get(t.k).filter(|x| x.1.as_deref() == Some(&t.text)).or_else(|| lines.iter().find(|x| x.1.as_deref() == Some(&t.text)));
        match hit {
            Some(&(l, _)) => {
                let was = r.selection();
                match op { Op::Done(on) => r.set_done(l, on), Op::Due(d) => r.set_due(l, &d.map(Due::mark).unwrap_or_default()), Op::Drop => r.drop_line(l) }
                r.select(was);
                save(false)
            }
            None => false,
        }
    } else {
        match tasks::edit(t, op) { Ok(()) => { reminders(a.h); true } Err(e) => { status(&e.to_string()); false } }
    };
    refresh();
    ok
}

/// A named link is `HYPERLINK "address"name` in the control's text, `name` in the note's.
fn unlinked(s: &str) -> String {
    let (mut o, mut r) = (String::new(), s);
    while let Some((x, rest)) = r.split_once("HYPERLINK \"") { o.push_str(x); r = rest.split_once('"').map_or("", |v| v.1); }
    o + r
}

fn new_task(a: &App) {
    let Some((words, due)) = (unsafe { crate::ask::ask(a.h, a.ui.get(), None, None) }) else { return };
    let inbox = tasks::inbox();
    if a.path.borrow().as_ref() == Some(&inbox) && !save(false) { return; }
    if let Err(e) = tasks::add(&words, due) { return status(&e.to_string()); }
    look(); // the open note may be the one that got it
    reminders(a.h);
    refresh();
}

fn remind_task(a: &App, t: &Task) {
    if let Some((_, due)) = unsafe { crate::ask::ask(a.h, a.ui.get(), Some(&t.text), t.due) } { task_change(t, Op::Due(due)); }
}

/// The bell: a reminder for the line of the caret, which becomes a task.
fn remind_here(a: &App) {
    let r = a.text;
    if r.table_here().is_some() { return status(t!("В таблице напоминаний нет", "No reminders inside a table", zh: "表格里不能设提醒，请写在表格外面", tw: "表格裡不能設提醒，請寫在表格外面")); }
    let Some(k) = r.check_here() else { return new_task(a) };
    let l = r.checks()[k];
    let Some((_, words, due)) = tasks::parse(&unlinked(&r.line_text(l))) else { return };
    let Some((_, due)) = (unsafe { crate::ask::ask(a.h, a.ui.get(), Some(&words), due) }) else { return };
    if let Some(&l) = r.checks().get(k) { r.set_due(l, &due.map(Due::mark).unwrap_or_default()); }
    save(false);
}

fn open_task(t: &Task) {
    open(&t.path);
    let Some(a) = app() else { return };
    if a.path.borrow().as_deref() != Some(&t.path) { return; }
    if let Some(l) = a.text.checks().get(t.k) { a.text.select(*l); a.text.send(rich::EM_SCROLLCARET, 0, 0); }
}

fn show_list(a: &App, of_tasks: bool) {
    if a.in_tasks.replace(of_tasks) == of_tasks { return; }
    if of_tasks { save(false); }
    a.rows.borrow_mut().clear();
    a.tasks.borrow_mut().clear();
    unsafe {
        SendMessageW(a.list, LB_RESETCONTENT, 0, 0);
        SendMessageW(a.search, EM_SETCUEBANNER, 1, w(if of_tasks { t!("Поиск в задачах", "Search the tasks", zh: "搜索任务", tw: "搜尋任務") } else { search_hint() }).as_ptr() as isize);
    }
    refresh();
    bar(a);
}
fn search_hint() -> &'static str { t!("Поиск в заметках", "Search the notes", zh: "搜索笔记", tw: "搜尋筆記") }

const GRIDS: [(i32, Grid); 6] = [(300, Grid::RowAbove), (301, Grid::RowBelow), (302, Grid::ColLeft), (303, Grid::ColRight), (304, Grid::DropRow), (305, Grid::DropCol)];
const M_NO_TABLE: i32 = 306;
fn grid_menu() -> Vec<(i32, &'static str)> {
    vec![(300, t!("Строка выше", "Row above", zh: "在上方加一行", tw: "在上方加一列")), (301, t!("Строка ниже", "Row below", zh: "在下方加一行", tw: "在下方加一列")), (302, t!("Столбец слева", "Column to the left", zh: "在左边加一列", tw: "在左邊加一欄")), (303, t!("Столбец справа", "Column to the right", zh: "在右边加一列", tw: "在右邊加一欄")), (0, ""),
        (304, t!("Удалить строку", "Delete the row", zh: "删除这一行", tw: "刪除這一列")), (305, t!("Удалить столбец", "Delete the column", zh: "删除这一列", tw: "刪除這一欄")), (M_NO_TABLE, t!("Удалить таблицу", "Delete the table", zh: "删除整个表格", tw: "刪除整個表格"))]
}
fn grid_do(a: &App, id: i32) {
    let r = a.text;
    let Some((k, at, row, col)) = r.table_here() else { return };
    let Some(mut t) = r.get().blocks.into_iter().filter_map(|b| if let Block::Table(t) = b { Some(t) } else { None }).nth(k) else { return };
    let was = r.selection();
    let left = GRIDS.iter().find(|g| g.0 == id).is_some_and(|g| tidy::grid(&mut t, row, col, g.1));
    r.put_table(at, left.then_some(t));
    let here = if left { was.min.min(at.max) } else { at.min };
    r.select(rich::Range { min: here, max: here });
}

/// Reads the folder again and fills the list, through the search box.
fn refresh() {
    let Some(a) = app() else { return };
    let mut b = [0u16; 200];
    let n = unsafe { GetWindowTextW(a.search, b.as_mut_ptr(), 200) } as usize;
    let q = String::from_utf16_lossy(&b[..n]).to_lowercase();
    let q: Vec<&str> = q.split_whitespace().collect();
    if a.in_tasks.get() {
        let mut v = tasks::all(&mut a.seen.borrow_mut());
        v.retain(|t| { let s = t.text.to_lowercase(); q.iter().all(|q| s.contains(q)) });
        tasks::sort(&mut v);
        if *a.tasks.borrow() != v {
            let (n, at) = (v.len(), unsafe { SendMessageW(a.list, LB_GETCURSEL, 0, 0) });
            *a.tasks.borrow_mut() = v;
            fill(&a, n);
            unsafe { SendMessageW(a.list, LB_SETCURSEL, at as usize, 0) };
        } else { unsafe { InvalidateRect(a.list, ptr::null(), 0) }; } // "today" and what is late move with the clock
        return;
    }
    let mut rows = store::list(&store::dir());
    if !q.is_empty() {
        let mut words = a.words.borrow_mut();
        rows.retain(|m| {
            let e = words.entry(m.path.clone()).or_default();
            if e.0 != m.ver { *e = (m.ver, format!("{} {}", m.name, fs::read_to_string(&m.path).map(|s| html::plain(&s)).unwrap_or_default()).to_lowercase()); }
            q.iter().all(|q| e.1.contains(q))
        });
    } else { a.words.borrow_mut().clear(); }
    let count = rows.len();
    let same = { let old = a.rows.borrow(); old.len() == count && old.iter().zip(&rows).all(|(x, y)| x.path == y.path && x.ver == y.ver) };
    if !same {
        *a.rows.borrow_mut() = rows;
        fill(&a, count);
    }
    mark_row(&a);
}

fn fill(a: &App, count: usize) { unsafe {
    SendMessageW(a.list, WM_SETREDRAW, 0, 0);
    SendMessageW(a.list, LB_RESETCONTENT, 0, 0);
    for i in 0..count { SendMessageW(a.list, LB_ADDSTRING, 0, i as isize); }
    SendMessageW(a.list, WM_SETREDRAW, 1, 0);
    InvalidateRect(a.list, ptr::null(), 1);
}}

fn mark_row(a: &App) {
    if a.in_tasks.get() { return; }
    let i = a.path.borrow().as_ref().and_then(|p| a.rows.borrow().iter().position(|m| m.path == *p));
    unsafe { SendMessageW(a.list, LB_SETCURSEL, i.unwrap_or(usize::MAX), 0) };
}

/// The phone may have written the open note: shown at once if nothing here waits to be saved.
fn look() {
    let Some(a) = app() else { return };
    let Some(p) = a.path.borrow().clone() else { return };
    if a.dirty.get() { return; }
    let v = store::version(&p);
    if v != 0 && v != a.ver.get() { if let Ok((n, v)) = store::load(&p) { put(&a, &n, Some(p), v); } }
}

fn text_width(a: &App) -> u32 {
    let mut r: RECT = unsafe { std::mem::zeroed() };
    unsafe { GetClientRect(a.text.h, &mut r) };
    ((r.right - sc(a.h, 24)).max(200) as u32) * 1440 / unsafe { GetDpiForWindow(a.h) }
}

fn paste(a: &App) {
    let s = a.text.selection();
    match clip::read(a.h, s.max > s.min, text_width(a), unsafe { GetDpiForWindow(a.h) }) {
        Pasted::Note(n) => a.text.insert(&n),
        Pasted::Files(f) => add_files(a, &f),
        Pasted::Url(u) => {
            let mut p = Para::default();
            p.push(a.text.text(s).replace('\r', "\n").trim_end_matches('\n'), &Fmt { link: Some(u.into()), ..Default::default() });
            a.text.insert(&Note { blocks: vec![Block::Para(p)] });
        }
        Pasted::Native => { a.text.send(WM_PASTE, 0, 0); }
    }
}

/// Pictures go into the note; of any other file, a link to it.
fn add_files(a: &App, files: &[PathBuf]) {
    for f in files {
        let n = clip::load(f).and_then(|d| clip::picture(d, text_width(a), unsafe { GetDpiForWindow(a.h) })).unwrap_or_else(|| {
            let mut p = Para::default();
            let name = f.file_name().unwrap_or(f.as_os_str()).to_string_lossy().into_owned();
            let u = format!("file:///{}", f.to_string_lossy().replace('\\', "/").replace('%', "%25").replace(' ', "%20").replace('#', "%23"));
            p.push(&name, &Fmt { link: safe_url(&u).then(|| u.into()), ..Default::default() });
            Note { blocks: vec![Block::Para(p)] }
        });
        a.text.insert(&n);
        if files.len() > 1 { a.text.insert_text("\r"); }
    }
    unsafe { SetFocus(a.text.h) };
}

fn follow(a: &App, r: rich::Range) {
    // a named link holds its address as hidden text: HYPERLINK "address"name
    let t = a.text.text(r);
    let u = t.split_once("HYPERLINK \"").and_then(|(_, r)| r.split_once('"')).map_or(t.trim(), |x| x.0).to_string();
    if !safe_url(&u) { return; }
    if let Some(p) = u.strip_prefix("file:///") {
        // a program is shown in its folder, never started from a note
        let p = crate::web::unpercent(p).replace('/', "\\");
        let path = Path::new(&p);
        let risky = path.extension().map(|e| e.to_string_lossy().to_lowercase()).is_some_and(|e| !["pdf", "txt", "doc", "docx", "xls", "xlsx", "ppt", "pptx", "csv", "dwg", "dxf", "png", "jpg", "jpeg", "gif", "bmp", "webp", "tif", "tiff", "mp4", "mp3", "zip", "rar", "7z", "skp", "rvt"].contains(&e.as_str()));
        if p.starts_with('\\') || !path.exists() { return status(t!("Файл не найден", "The file is not there", zh: "找不到这个文件", tw: "找不到這個檔案")); }
        if risky { return winrust_common::reveal(&p); }
        unsafe { ShellExecuteW(a.h, ptr::null(), w(&p).as_ptr(), ptr::null(), ptr::null(), SW_SHOWNORMAL) };
        return;
    }
    unsafe { ShellExecuteW(a.h, ptr::null(), w(&u).as_ptr(), ptr::null(), ptr::null(), SW_SHOWNORMAL) };
}

/// (title, filter) in one buffer of the file dialogs.
fn file_dialog(a: &App, save_as: Option<&str>) -> Vec<PathBuf> { unsafe {
    let mut b = vec![0u16; 32768];
    if let Some(n) = save_as { for (d, s) in b.iter_mut().zip(n.encode_utf16()) { *d = s; } }
    let filter = if save_as.is_some() { w("HTML\0*.html\0") } else { w(&format!("{}\0*.png;*.jpg;*.jpeg;*.jfif;*.bmp;*.gif;*.tif;*.tiff\0", t!("Картинки", "Pictures", zh: "图片", tw: "圖片"))) };
    let mut o: OPENFILENAMEW = std::mem::zeroed();
    o.lStructSize = size_of::<OPENFILENAMEW>() as u32;
    o.hwndOwner = a.h;
    o.lpstrFilter = filter.as_ptr();
    o.lpstrFile = b.as_mut_ptr();
    o.nMaxFile = b.len() as u32;
    let ok = if save_as.is_some() { o.Flags = OFN_EXPLORER | OFN_OVERWRITEPROMPT | OFN_NOCHANGEDIR; GetSaveFileNameW(&mut o) } else { o.Flags = OFN_EXPLORER | OFN_ALLOWMULTISELECT | OFN_FILEMUSTEXIST | OFN_NOCHANGEDIR; GetOpenFileNameW(&mut o) };
    if ok == 0 { return vec![]; }
    let mut v: Vec<PathBuf> = b.split(|&c| c == 0).take_while(|s| !s.is_empty()).map(|s| PathBuf::from(String::from_utf16_lossy(s))).collect();
    if v.len() > 1 { let d = v.remove(0); for f in &mut v { *f = d.join(&*f); } }
    v
}}

fn delete(a: &App) {
    let i = if a.in_tasks.get() { -1 } else { unsafe { SendMessageW(a.list, LB_GETCURSEL, 0, 0) } };
    let Some(p) = a.rows.borrow().get(i as usize).map(|m| m.path.clone()).or_else(|| a.path.borrow().clone()) else { return };
    unsafe { KillTimer(a.h, T_SAVE) };
    if !store::recycle(&p) { return status(t!("Не удалось удалить", "Could not delete", zh: "删除失败", tw: "刪除失敗")); }
    if a.path.borrow().as_ref() == Some(&p) { *a.path.borrow_mut() = None; a.dirty.set(false); a.text.send(rich::EM_SETMODIFY, 0, 0); }
    reminders(a.h);
    refresh();
    if a.path.borrow().is_none() {
        let next = { let r = a.rows.borrow(); r.get((i as usize).min(r.len().saturating_sub(1))).map(|m| m.path.clone()) };
        match next { Some(n) => open(&n), None => new(None) }
    }
    status(t!("Заметка в корзине", "Moved to the Recycle Bin", zh: "已放进回收站", tw: "已移到資源回收筒"));
}

/// Another folder for the notes (one that a cloud drive or a NAS keeps in step, say), the notes there are copied on request.
fn choose_folder(a: &App) { unsafe {
    let title = w(t!("Папка для заметок", "Folder for the notes", zh: "选择存放笔记的文件夹（可以选网盘或 NAS 的同步文件夹）", tw: "選擇存放筆記的資料夾（可以選雲端硬碟或 NAS 的同步資料夾）"));
    let mut b: BROWSEINFOW = std::mem::zeroed();
    b.hwndOwner = a.h;
    b.lpszTitle = title.as_ptr();
    b.ulFlags = BIF_RETURNONLYFSDIRS | BIF_NEWDIALOGSTYLE;
    let id = SHBrowseForFolderW(&b);
    if id.is_null() { return; }
    let mut p = [0u16; 260];
    let ok = SHGetPathFromIDListW(id, p.as_mut_ptr()) != 0;
    windows_sys::Win32::System::Com::CoTaskMemFree(id as _);
    let to = PathBuf::from(String::from_utf16_lossy(&p[..p.iter().position(|&c| c == 0).unwrap_or(0)]));
    let from = store::dir();
    if !ok || !to.is_absolute() || to == from || !leave() { return; }
    let rows = store::list(&from);
    let q = tf!("Скопировать туда заметки: {}? Старые останутся на месте.", "Copy {} notes there too? The old ones stay where they are.", zh: "要把现有的 {} 条笔记也复制过去吗？原来的会保留。", tw: "要把現有的 {} 則筆記也複製過去嗎？原來的會保留。", rows.len());
    if !rows.is_empty() && MessageBoxW(a.h, w(&q).as_ptr(), w(note_title()).as_ptr(), MB_YESNO | MB_ICONQUESTION) == IDYES {
        for m in &rows {
            let t = to.join(m.path.file_name().unwrap_or_default());
            if t.exists() { continue; } // theirs stays
            if let Err(e) = fs::copy(&m.path, &t) { MessageBoxW(a.h, w(&format!("{}\n\n{e}", t.display())).as_ptr(), w(note_title()).as_ptr(), MB_ICONWARNING); return; }
        }
    }
    let _ = fs::write(store::config("folder.txt"), to.to_string_lossy().as_bytes());
    *a.path.borrow_mut() = None;
    refresh();
    let first = a.rows.borrow().first().map(|m| m.path.clone());
    match first { Some(f) => open(&f), None => new(None) }
}}

unsafe fn popup(a: &App, items: &[(i32, &str)], at: POINT) -> i32 { unsafe {
    let m = CreatePopupMenu();
    for (id, t) in items { if *id == 0 { AppendMenuW(m, MF_SEPARATOR, 0, ptr::null()); } else { AppendMenuW(m, MF_STRING, *id as usize, w(t).as_ptr()); } }
    let id = TrackPopupMenu(m, TPM_RETURNCMD | TPM_RIGHTBUTTON, at.x, at.y, 0, a.h, ptr::null());
    DestroyMenu(m);
    id
}}

const COLORS: [u32; 5] = [0xD13438, 0xE07000, 0x107C10, 0x0078D4, 0x8764B8]; // named by color_name

fn color_name(i: usize) -> &'static str {
    match i { 0 => t!("Красный", "Red", zh: "红色", tw: "紅色"), 1 => t!("Оранжевый", "Orange", zh: "橙色", tw: "橙色"), 2 => t!("Зелёный", "Green", zh: "绿色", tw: "綠色"), 3 => t!("Синий", "Blue", zh: "蓝色", tw: "藍色"), _ => t!("Фиолетовый", "Purple", zh: "紫色", tw: "紫色") }
}

fn command(a: &App, id: i32) {
    let t = a.text;
    let under = |id: i32| { let r = a.buttons.iter().find(|b| b.id == id).map(|b| b.rc.get()).unwrap_or(unsafe { std::mem::zeroed() }); let mut p = POINT { x: r.left, y: r.bottom }; unsafe { ClientToScreen(a.h, &mut p) }; p };
    match id {
        NEW => return if a.in_tasks.get() { new_task(a) } else { new(None) },
        TAB_NOTES | TAB_TASKS => return show_list(a, id == TAB_TASKS),
        TIDY => {
            let mut old = t.get();
            while matches!(old.blocks.last(), Some(Block::Para(p)) if p.runs.is_empty()) { old.blocks.pop(); } // the control keeps one after a table
            let mut n = old.clone();
            tidy::tidy(&mut n);
            if n == old { return status(t!("Уже в порядке", "Already tidy", zh: "已经很整齐了", tw: "已經很整齊了")); }
            t.exchange(&n);
            save(false);
            status(t!("Приведено в порядок; Ctrl+Z вернёт как было", "Tidied; Ctrl+Z brings the old layout back", zh: "已整理，不满意按 Ctrl+Z 退回", tw: "已整理，不滿意按 Ctrl+Z 退回"));
        }
        TABLE if t.table_here().is_some() => { let g = unsafe { popup(a, &grid_menu(), under(id)) }; if g == 0 { return; } grid_do(a, g); }
        TABLE => {
            const SIZES: [(usize, usize); 6] = [(2, 2), (3, 2), (4, 3), (4, 4), (6, 4), (8, 5)]; // rows, columns
            let names: Vec<String> = SIZES.iter().map(|(r, c)| tf!("{} строк × {} столбцов", "{} rows × {} columns", zh: "{} 行 × {} 列", tw: "{} 列 × {} 欄", r, c)).collect();
            let v: Vec<(i32, &str)> = names.iter().enumerate().map(|(i, s)| (i as i32 + 1, s.as_str())).collect();
            let i = unsafe { popup(a, &v, under(id)) };
            if i == 0 { return; }
            let (r, c) = SIZES[i as usize - 1];
            let at = t.selection().min;
            t.insert_text("\r");
            t.insert(&Note { blocks: vec![Block::Table(Table { rows: vec![vec![vec![Para::default()]; c]; r], widths: vec![] })] });
            let first = t.raw().iter().skip(at as usize).position(|&c| c == 0xFFF9).map_or(at, |i| at + i as i32 + 2);
            t.select(rich::Range { min: first, max: first });
        }
        REMIND => return remind_here(a),
        DELETE => return delete(a),
        BOLD => t.toggle(rich::BOLD),
        ITALIC => t.toggle(rich::ITALIC),
        UNDER => t.toggle(rich::UNDERLINE),
        STRIKE => t.toggle(rich::STRIKE),
        HEADING => t.toggle_head(),
        MARK => t.toggle_mark(),
        COLOR => {
            let mut v: Vec<(i32, &str)> = vec![(1, t!("Обычный цвет", "Default colour", zh: "默认颜色", tw: "預設顏色"))];
            v.extend((0..COLORS.len()).map(|i| (i as i32 + 2, color_name(i))));
            match unsafe { popup(a, &v, under(id)) } { 0 => return, 1 => t.color(None), n => t.color(Some(COLORS[n as usize - 2])) }
        }
        BULLETS => t.toggle_kind(Kind::Bullet),
        NUMBERS => t.toggle_kind(Kind::Number),
        CHECKS => t.toggle_checks(),
        PICTURE => { let f = file_dialog(a, None); add_files(a, &f); }
        RULE => { t.insert_text("\r"); t.insert(&Note { blocks: vec![Block::Para(html::rule())] }); t.insert_text("\r"); t.color(None); }
        UNDO => { t.send(rich::EM_UNDO, 0, 0); }
        REDO => { t.send(rich::EM_REDO, 0, 0); }
        PHONE => return unsafe { phone::show(a.h, a.ui.get()) },
        MORE => {
            let v = [
                (M_SAVE, t!("Сохранить\tCtrl+S", "Save now\tCtrl+S", zh: "立即保存\tCtrl+S", tw: "立即儲存\tCtrl+S")), (M_COPY_AS, t!("Сохранить копию как…", "Save a copy as…", zh: "另存一份到…", tw: "另存一份到…")), (M_FILE, t!("Копировать файл (для чата)", "Copy as a file (to paste into a chat)", zh: "复制为文件（可粘贴到微信、QQ）", tw: "複製為檔案（可貼到聊天視窗）")), (0, ""),
                (M_REVEAL, t!("Показать в папке", "Show in folder", zh: "打开所在文件夹", tw: "開啟所在資料夾")), (M_MOVE, t!("Другая папка для заметок…", "Another folder for the notes…", zh: "更改笔记文件夹…", tw: "變更筆記資料夾…")), (0, ""),
                (M_DELETE, t!("Удалить заметку", "Delete the note", zh: "删除这条笔记", tw: "刪除這則筆記")),
            ];
            let id = unsafe { popup(a, &v, under(id)) };
            if id != 0 { command(a, id); }
            return;
        }
        M_SAVE => { save(true); return; }
        M_COPY_AS | M_FILE | M_REVEAL | M_FOLDER => {
            if !save(false) { return; }
            let Some(p) = a.path.borrow().clone() else { return };
            match id {
                M_FILE => { clip::put_file(a.h, &p); status(t!("Файл скопирован", "The file is copied", zh: "已复制，去聊天窗口粘贴即可", tw: "已複製，到聊天視窗貼上即可")); }
                M_COPY_AS => if let Some(mut f) = file_dialog(a, Some(&p.file_name().unwrap_or_default().to_string_lossy())).pop() {
                    if f.extension().is_none() { f.set_extension("html"); }
                    if f == p { return; }
                    match fs::copy(&p, &f) { Ok(_) => status(t!("Копия сохранена", "The copy is saved", zh: "副本已保存", tw: "複本已儲存")), Err(e) => status(&e.to_string()) }
                },
                _ => winrust_common::reveal(&p.to_string_lossy()),
            }
            return;
        }
        M_MOVE => return choose_folder(a),
        M_DELETE => return delete(a),
        _ => return,
    }
    unsafe { SetFocus(t.h) };
    pressed(a);
}

/// Which buttons describe the text at the caret.
fn pressed(a: &App) {
    let t = a.text;
    let k = t.kind();
    let on = [(BOLD, t.has(rich::BOLD)), (ITALIC, t.has(rich::ITALIC)), (UNDER, t.has(rich::UNDERLINE)), (STRIKE, t.has(rich::STRIKE)), (HEADING, t.is_head()), (MARK, t.marked()), (BULLETS, k == Kind::Bullet), (NUMBERS, k == Kind::Number)]
        .iter().filter(|x| x.1).fold(0, |m, x| m | 1 << (x.0 - 100));
    if a.on.replace(on) != on { bar(a); }
}

fn fonts(a: &App) { unsafe {
    let f = |px: i32, weight: i32, face: &str| CreateFontW(-sc(a.h, px), 0, 0, 0, weight, 0, 0, 0, DEFAULT_CHARSET as u32, 0, 0, CLEARTYPE_QUALITY as u32, 0, w(face).as_ptr());
    for (c, n) in [(&a.ui, f(13, 400, "Microsoft YaHei UI")), (&a.bold, f(14, 600, "Microsoft YaHei UI")), (&a.glyph, f(16, 400, "Segoe MDL2 Assets"))] { let old = c.replace(n); if !old.is_null() { DeleteObject(old); } }
    SendMessageW(a.search, WM_SETFONT, a.ui.get() as usize, 1);
    SendMessageW(a.list, LB_SETITEMHEIGHT, 0, sc(a.h, 54) as isize);
    SendMessageW(a.tips, WM_SETFONT, a.ui.get() as usize, 0);
}}

fn layout(a: &App) { unsafe {
    let mut r: RECT = std::mem::zeroed();
    GetClientRect(a.h, &mut r);
    let s = |n: i32| sc(a.h, n);
    let side = s(240).min(r.right / 3);
    let mut x = side + s(8);
    let mut y = s(6);
    for (i, b) in a.buttons.iter().enumerate() {
        b.rc.set(match b.id {
            NEW => RECT { left: side - s(38), top: s(6), right: side - s(6), bottom: s(38) },
            TAB_NOTES => RECT { left: s(6), top: s(44), right: side / 2, bottom: s(72) },
            TAB_TASKS => RECT { left: side / 2, top: s(44), right: side - s(6), bottom: s(72) },
            _ => {
                if matches!(b.id, HEADING | BULLETS | PICTURE | TIDY | UNDO | PHONE) { x += s(8); }
                if x + s(33) > r.right && x > side + s(60) { (x, y) = (side + s(8), y + s(34)); } // a narrow window: a second row
                let l = x;
                x += s(33);
                RECT { left: l, top: y, right: l + s(32), bottom: y + s(32) }
            }
        });
        let mut t: TTTOOLINFOW = std::mem::zeroed();
        t.cbSize = size_of::<TTTOOLINFOW>() as u32;
        t.hwnd = a.h;
        t.uId = i + 1;
        t.rect = b.rc.get();
        SendMessageW(a.tips, TTM_NEWTOOLRECTW, 0, &raw const t as isize);
    }
    let top = y + s(38);
    a.bar.set(top);
    MoveWindow(a.search, s(12), s(12), side - s(58), s(22), 1);
    r.bottom -= s(24); // the line for messages
    MoveWindow(a.list, 0, s(78), side, r.bottom - s(78), 1);
    MoveWindow(a.text.h, side + s(20), top + s(10), (r.right - side - s(20)).max(50), (r.bottom - top - s(10)).max(50), 1);
    InvalidateRect(a.h, ptr::null(), 0);
}}

impl App {
    fn colors(&self) -> (u32, u32, u32, u32, u32) { if self.light { (0xF5F5F5, 0xFFFFFF, 0x1F1F1F, 0x777777, 0xDCE9F5) } else { (0x2A2A2A, 0x1F1F1F, 0xEEEEEE, 0x9A9A9A, 0x3D4B59) } } // side, page, ink, dim, hot
}

unsafe fn paint(a: &App, dc: HDC) { unsafe {
    let (_, _, ink, dim, hot) = a.colors();
    let mut r: RECT = std::mem::zeroed();
    GetClientRect(a.h, &mut r);
    let top = a.bar.get().max(sc(a.h, 78));
    let edge = sc(a.h, 240).min(r.right / 3);
    let mem = CreateCompatibleDC(dc);
    let bmp = CreateCompatibleBitmap(dc, r.right.max(1), top);
    let old = SelectObject(mem, bmp);
    FillRect(mem, &RECT { bottom: top, ..r }, a.side);
    FillRect(mem, &RECT { left: edge, bottom: top, ..r }, a.page);
    SetBkMode(mem, TRANSPARENT as i32);
    // the field around the search box
    let box_ = CreateSolidBrush(rich::bgr(if a.light { 0xFFFFFF } else { 0x1F1F1F }));
    FillRect(mem, &RECT { left: sc(a.h, 6), top: sc(a.h, 7), right: edge - sc(a.h, 42), bottom: sc(a.h, 37) }, box_);
    DeleteObject(box_);
    SelectObject(mem, a.glyph.get());
    for b in &a.buttons {
        let mut q = b.rc.get();
        let on = match b.id { TAB_NOTES => !a.in_tasks.get(), TAB_TASKS => a.in_tasks.get(), i => a.on.get() >> (i - 100) & 1 != 0 };
        if on || a.hot.get() == b.id { let f = CreateSolidBrush(rich::bgr(if on { hot } else if a.light { 0xE8E8E8 } else { 0x383838 })); FillRect(mem, &q, f); DeleteObject(f); }
        SetTextColor(mem, rich::bgr(ink));
        SelectObject(mem, if matches!(b.id, TAB_NOTES | TAB_TASKS) { a.ui.get() } else if b.glyph.is_ascii() { a.bold.get() } else { a.glyph.get() }); // the icon font has no "1. 2. 3."
        DrawTextW(mem, w(b.glyph).as_ptr(), -1, &mut q, DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX);
    }
    BitBlt(dc, 0, 0, r.right, top, mem, 0, 0, SRCCOPY);
    SelectObject(mem, old);
    DeleteObject(bmp);
    DeleteDC(mem);
    let mut q = RECT { top: r.bottom - sc(a.h, 24), ..r };
    r.bottom = q.top;
    FillRect(dc, &q, a.side);
    let old = SelectObject(dc, a.ui.get());
    SetBkMode(dc, TRANSPARENT as i32);
    SetTextColor(dc, rich::bgr(dim));
    (q.left, q.right) = (sc(a.h, 14), q.right - sc(a.h, 14));
    DrawTextW(dc, w(&a.state.borrow()).as_ptr(), -1, &mut q, DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS);
    SelectObject(dc, old);
    FillRect(dc, &RECT { left: edge, top, ..r }, a.page); // the margin around the text (the controls are clipped out)
}}

fn when(us: u64) -> String { unsafe {
    use windows_sys::Win32::System::{SystemInformation::GetLocalTime, Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime}};
    let t = us * 10 + 116_444_736_000_000_000;
    let f = FILETIME { dwLowDateTime: t as u32, dwHighDateTime: (t >> 32) as u32 };
    let (mut u, mut l, mut n): (SYSTEMTIME, SYSTEMTIME, SYSTEMTIME) = (std::mem::zeroed(), std::mem::zeroed(), std::mem::zeroed());
    FileTimeToSystemTime(&f, &mut u);
    SystemTimeToTzSpecificLocalTime(ptr::null(), &u, &mut l);
    GetLocalTime(&mut n);
    if (l.wYear, l.wMonth, l.wDay) == (n.wYear, n.wMonth, n.wDay) { format!("{:02}:{:02}", l.wHour, l.wMinute) } else if l.wYear == n.wYear { format!("{}-{}", l.wMonth, l.wDay) } else { format!("{}-{}-{}", l.wYear, l.wMonth, l.wDay) }
}}

unsafe fn task_row(a: &App, d: &DRAWITEMSTRUCT) { unsafe {
    let v = a.tasks.borrow();
    let Some(t) = v.get(d.itemID as usize) else { return };
    let (side, _, ink, dim, hot) = a.colors();
    let b = CreateSolidBrush(rich::bgr(if d.itemState & ODS_SELECTED != 0 { hot } else { side }));
    FillRect(d.hDC, &d.rcItem, b);
    DeleteObject(b);
    SetBkMode(d.hDC, TRANSPARENT as i32);
    let s = |n| sc(a.h, n);
    let flags = DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX | DT_END_ELLIPSIS;
    let mut r = RECT { left: d.rcItem.left + s(12), top: d.rcItem.top, right: d.rcItem.left + s(32), bottom: d.rcItem.bottom };
    SelectObject(d.hDC, a.glyph.get());
    SetTextColor(d.hDC, rich::bgr(if t.done { dim } else { ink }));
    DrawTextW(d.hDC, w(if t.done { "\u{E73A}" } else { "\u{E739}" }).as_ptr(), -1, &mut r, flags);
    r = RECT { left: d.rcItem.left + s(38), top: d.rcItem.top + s(7), right: d.rcItem.right - s(8), bottom: d.rcItem.top + s(28) };
    SelectObject(d.hDC, a.ui.get());
    DrawTextW(d.hDC, w(&t.text).as_ptr(), -1, &mut r, flags);
    (r.top, r.bottom) = (d.rcItem.top + s(28), d.rcItem.top + s(48));
    let late = !t.done && t.due.is_some_and(|x| x < Due::now());
    SetTextColor(d.hDC, rich::bgr(if late { if a.light { 0xC42B1C } else { 0xFF8A80 } } else { dim }));
    let mut line = String::new();
    if let Some(x) = t.due { line += &format!("{}{}  ", if late { t!("Просрочено: ", "Late: ", zh: "已过期 ", tw: "已過期 ") } else { "" }, x.short()); }
    DrawTextW(d.hDC, w(&(line + &store::stem(&t.path))).as_ptr(), -1, &mut r, flags);
}}

/// A click on the box of a task's row ticks it.
unsafe extern "system" fn list_proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM, _: usize, _: usize) -> LRESULT { unsafe {
    if matches!(m, WM_LBUTTONDOWN | WM_LBUTTONDBLCLK) && let Some(a) = app() && a.in_tasks.get() && (lp as i16 as i32) < sc(a.h, 36) {
        let i = SendMessageW(h, LB_ITEMFROMPOINT, 0, lp);
        let t = a.tasks.borrow().get((i & 0xFFFF) as usize).filter(|_| i >> 16 == 0).cloned();
        if let Some(t) = t { task_change(&t, Op::Done(!t.done)); }
        return 0;
    }
    DefSubclassProc(h, m, wp, lp)
}}

unsafe fn row(a: &App, d: &DRAWITEMSTRUCT) { unsafe {
    if a.in_tasks.get() { return task_row(a, d); }
    let rows = a.rows.borrow();
    let Some(m) = rows.get(d.itemID as usize) else { return };
    let (side, _, ink, dim, hot) = a.colors();
    let b = CreateSolidBrush(rich::bgr(if d.itemState & ODS_SELECTED != 0 { hot } else { side }));
    FillRect(d.hDC, &d.rcItem, b);
    DeleteObject(b);
    SetBkMode(d.hDC, TRANSPARENT as i32);
    let s = |n| sc(a.h, n);
    let mut r = RECT { left: d.rcItem.left + s(14), top: d.rcItem.top + s(7), right: d.rcItem.right - s(8), bottom: d.rcItem.top + s(28) };
    let flags = DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX | DT_END_ELLIPSIS;
    SelectObject(d.hDC, a.bold.get());
    SetTextColor(d.hDC, rich::bgr(ink));
    DrawTextW(d.hDC, w(&m.name).as_ptr(), -1, &mut r, flags);
    (r.top, r.bottom) = (d.rcItem.top + s(28), d.rcItem.top + s(48));
    SelectObject(d.hDC, a.ui.get());
    SetTextColor(d.hDC, rich::bgr(dim));
    DrawTextW(d.hDC, w(&format!("{}  {}", when(m.ver), m.snippet)).as_ptr(), -1, &mut r, flags);
}}

/// The file manager's own light / dark choice, else the WinRust style.
fn light() -> bool {
    let f = PathBuf::from(std::env::var_os("APPDATA").unwrap_or_default()).join(r"rust-explorer\commander-theme.txt");
    match fs::read_to_string(f).unwrap_or_default().trim() { "light" => true, "dark" => false, _ => winrust_common::style::style().light() }
}

unsafe fn create(h: HWND) { unsafe {
    let inst = GetModuleHandleW(ptr::null());
    let light = light();
    let child = |cls: &str, style: u32, id: i32| CreateWindowExW(0, w(cls).as_ptr(), ptr::null(), WS_CHILD | WS_VISIBLE | style, 0, 0, 10, 10, h, id as usize as _, inst, ptr::null());
    let search = child("EDIT", WS_TABSTOP | ES_AUTOHSCROLL as u32, SEARCH);
    let list = child("LISTBOX", WS_TABSTOP | WS_VSCROLL | (LBS_OWNERDRAWFIXED | LBS_NOTIFY | LBS_NOINTEGRALHEIGHT) as u32, LIST);
    let text = child("RICHEDIT50W", WS_TABSTOP | WS_VSCROLL | (ES_MULTILINE | ES_AUTOVSCROLL | ES_NOHIDESEL) as u32, TEXT);
    let tips = CreateWindowExW(WS_EX_TOPMOST, TOOLTIPS_CLASSW, ptr::null(), WS_POPUP | TTS_ALWAYSTIP | TTS_NOPREFIX, 0, 0, 0, 0, h, ptr::null_mut(), inst, ptr::null());
    let b = |id, glyph, tip| Button { id, glyph, tip, rc: Cell::new(std::mem::zeroed()) };
    let buttons = vec![
        b(NEW, "\u{E710}", t!("Новая заметка (Ctrl+N)", "New note (Ctrl+N)", zh: "新建笔记 (Ctrl+N)", tw: "新增筆記 (Ctrl+N)")),
        b(BOLD, "\u{E8DD}", t!("Жирный (Ctrl+B)", "Bold (Ctrl+B)", zh: "加粗 (Ctrl+B)", tw: "粗體 (Ctrl+B)")),
        b(ITALIC, "\u{E8DB}", t!("Курсив (Ctrl+I)", "Italic (Ctrl+I)", zh: "斜体 (Ctrl+I)", tw: "斜體 (Ctrl+I)")),
        b(UNDER, "\u{E8DC}", t!("Подчёркнутый (Ctrl+U)", "Underline (Ctrl+U)", zh: "下划线 (Ctrl+U)", tw: "底線 (Ctrl+U)")),
        b(STRIKE, "\u{EDE0}", t!("Зачёркнутый", "Strikethrough", zh: "删除线", tw: "刪除線")),
        b(HEADING, "\u{E8D2}", t!("Заголовок", "Heading", zh: "标题", tw: "標題")),
        b(MARK, "\u{E7E6}", t!("Выделить жёлтым", "Highlight", zh: "黄色高亮", tw: "黃色螢光")),
        b(COLOR, "\u{E8D3}", t!("Цвет текста", "Text colour", zh: "文字颜色", tw: "文字顏色")),
        b(BULLETS, "\u{E8FD}", t!("Список", "Bullets", zh: "项目符号", tw: "項目符號")),
        b(NUMBERS, "1.", t!("Нумерация", "Numbers", zh: "编号", tw: "編號")),
        b(CHECKS, "\u{E73A}", t!("Флажок: щелчок по нему ставит галочку", "Check box: click it to tick", zh: "待办勾选框，点一下打勾", tw: "待辦核取方塊，點一下打勾")),
        b(PICTURE, "\u{EB9F}", t!("Картинка (или вставьте Ctrl+V)", "Picture (or paste with Ctrl+V)", zh: "插入图片（也可以直接 Ctrl+V 粘贴）", tw: "插入圖片（也可以直接 Ctrl+V 貼上）")),
        b(RULE, "\u{E738}", t!("Разделитель", "Divider line", zh: "分隔线", tw: "分隔線")),
        b(TABLE, "\u{E80A}", t!("Таблица: вставить, добавить или удалить строки и столбцы", "Table: insert one, add or delete rows and columns", zh: "表格：插入；光标在表格里时可增删行列", tw: "表格：插入；游標在表格裡時可增刪列與欄")),
        b(TIDY, "\u{E945}", t!("Навести порядок: списки, заголовки, пустые строки", "Tidy up: lists, headings, blank lines", zh: "一键整理排版：列表、标题、空行、对齐成表格", tw: "一鍵整理排版：清單、標題、空行、對齊成表格")),
        b(REMIND, "\u{EA8F}", t!("Напомнить об этой строке", "Remind me of this line", zh: "给这一行设提醒", tw: "給這一行設提醒")),
        b(UNDO, "\u{E7A7}", t!("Отменить (Ctrl+Z)", "Undo (Ctrl+Z)", zh: "撤销 (Ctrl+Z)", tw: "復原 (Ctrl+Z)")),
        b(REDO, "\u{E7A6}", t!("Вернуть (Ctrl+Y)", "Redo (Ctrl+Y)", zh: "重做 (Ctrl+Y)", tw: "重做 (Ctrl+Y)")),
        b(PHONE, "\u{E8EA}", t!("Открыть на телефоне", "Open on the phone", zh: "手机访问", tw: "手機存取")),
        b(DELETE, "\u{E74D}", t!("Удалить заметку (в корзину)", "Delete the note (to the Recycle Bin)", zh: "删除这条笔记（进回收站）", tw: "刪除這則筆記（進資源回收筒）")),
        b(TAB_NOTES, note_title(), t!("Все заметки", "All notes", zh: "全部笔记", tw: "全部筆記")),
        b(TAB_TASKS, t!("Задачи", "Tasks", zh: "任务", tw: "任務"), t!("Задачи из всех заметок", "The tasks of all notes", zh: "所有笔记里的待办，按提醒时间排", tw: "所有筆記裡的待辦，按提醒時間排")),
        b(MORE, "\u{E712}", t!("Ещё", "More", zh: "更多", tw: "更多")),
    ];
    let mut a = App {
        h, list, search, tips, text: Rich { h: text, ink: 0 }, light, ui: Cell::new(ptr::null_mut()), bold: Cell::new(ptr::null_mut()), glyph: Cell::new(ptr::null_mut()), side: ptr::null_mut(), page: ptr::null_mut(),
        buttons, hot: Cell::new(0), state: RefCell::default(), rows: RefCell::default(), words: RefCell::default(), path: RefCell::default(), dir: RefCell::new(store::dir()), ver: Cell::new(0), in_tasks: Cell::new(false), tasks: RefCell::default(), seen: RefCell::default(), bar: Cell::new(0), dirty: Cell::new(false), loading: Cell::new(false), on: Cell::new(0),
    };
    let (side, page, ink, ..) = a.colors();
    (a.side, a.page, a.text.ink) = (CreateSolidBrush(rich::bgr(side)), CreateSolidBrush(rich::bgr(page)), ink);
    let a = Rc::new(a);
    if !light {
        let on = 1i32;
        DwmSetWindowAttribute(h, 20, &raw const on as _, 4); // dark title bar
        for c in [list, text] { SetWindowTheme(c, w("DarkMode_Explorer").as_ptr(), ptr::null()); }
    }
    for (i, b) in a.buttons.iter().enumerate() {
        let tip = w(b.tip);
        let mut t: TTTOOLINFOW = std::mem::zeroed();
        t.cbSize = size_of::<TTTOOLINFOW>() as u32;
        t.uFlags = TTF_SUBCLASS;
        t.hwnd = h;
        t.uId = i + 1;
        t.lpszText = tip.as_ptr() as _;
        SendMessageW(tips, TTM_ADDTOOLW, 0, &raw const t as isize);
    }
    SendMessageW(search, EM_SETCUEBANNER, 1, w(search_hint()).as_ptr() as isize);
    let t = a.text;
    t.send(rich::EM_EXLIMITTEXT, 0, i32::MAX as isize);
    t.send(rich::EM_SETBKGNDCOLOR, 0, rich::bgr(page) as isize);
    t.send(rich::EM_AUTOURLDETECT, 1, 0);
    t.send(rich::EM_SETEVENTMASK, 0, rich::ENM_CHANGE | rich::ENM_SELCHANGE | rich::ENM_LINK);
    RevokeDrop(text); // our window takes the files (WM_DROPFILES)
    SetWindowSubclass(text, Some(text_proc), 1, 0);
    SetWindowSubclass(list, Some(list_proc), 1, 0);
    DragAcceptFiles(text, 1);
    fonts(&a);
    APP.with_borrow_mut(|x| *x = Some(a.clone()));
    layout(&a);
}}
use windows_sys::Win32::System::Ole::RevokeDragDrop as RevokeDrop;

unsafe extern "system" fn text_proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM, _: usize, _: usize) -> LRESULT { unsafe {
    let Some(a) = app() else { return DefSubclassProc(h, m, wp, lp) };
    let at = POINT { x: lp as i16 as i32, y: (lp >> 16) as i16 as i32 };
    match m {
        WM_LBUTTONDOWN if a.text.click_check(at.x, at.y) => return 0,
        WM_DROPFILES => { let f = clip::files(wp as HDROP); DragFinish(wp as HDROP); add_files(&a, &f); return 0; }
        WM_CONTEXTMENU => {
            let mut p = at;
            if lp == -1 { GetCaretPos(&mut p); ClientToScreen(h, &mut p); }
            let v = [(1, t!("Вырезать", "Cut", zh: "剪切", tw: "剪下")), (2, t!("Копировать", "Copy", zh: "复制", tw: "複製")), (3, t!("Вставить", "Paste", zh: "粘贴", tw: "貼上")), (0, ""), (4, t!("Выделить всё", "Select all", zh: "全选", tw: "全選"))];
            let mut v = v.to_vec();
            if a.text.table_here().is_some() { v.push((0, "")); v.extend(grid_menu()); }
            match popup(&a, &v, p) { i @ 300.. => grid_do(&a, i), 1 => { a.text.send(WM_CUT, 0, 0); } 2 => { a.text.send(WM_COPY, 0, 0); } 3 => paste(&a), 4 => a.text.select(rich::Range { min: 0, max: -1 }), _ => {} }
            return 0;
        }
        _ => {}
    }
    DefSubclassProc(h, m, wp, lp)
}}

unsafe extern "system" fn proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT { unsafe {
    if m == WM_CREATE { create(h); return 0; }
    let Some(a) = app() else { return DefWindowProcW(h, m, wp, lp) };
    let at = POINT { x: lp as i16 as i32, y: (lp >> 16) as i16 as i32 };
    let hit = |p: POINT| a.buttons.iter().find(|b| PtInRect(&b.rc.get(), p) != 0).map_or(0, |b| b.id);
    match m {
        WM_SIZE => { if wp != SIZE_MINIMIZED as usize { layout(&a); } 0 }
        WM_DPICHANGED => { let r = &*(lp as *const RECT); fonts(&a); SetWindowPos(h, ptr::null_mut(), r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE); layout(&a); 0 }
        WM_GETMINMAXINFO => { let i = &mut *(lp as *mut MINMAXINFO); i.ptMinTrackSize = POINT { x: sc(h, 520), y: sc(h, 300) }; 0 }
        WM_ERASEBKGND => 1,
        WM_PAINT => { let mut ps: PAINTSTRUCT = std::mem::zeroed(); let dc = BeginPaint(h, &mut ps); paint(&a, dc); EndPaint(h, &ps); 0 }
        WM_MOUSEMOVE => {
            let i = hit(at);
            if a.hot.replace(i) != i { bar(&a); }
            let mut t = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: h, dwHoverTime: 0 };
            TrackMouseEvent(&mut t);
            0
        }
        WM_MOUSELEAVE => { a.hot.set(0); bar(&a); 0 }
        WM_LBUTTONUP => { let i = hit(at); if i != 0 { command(&a, i); } 0 }
        WM_MEASUREITEM => { (*(lp as *mut MEASUREITEMSTRUCT)).itemHeight = sc(h, 54) as u32; 1 }
        WM_DRAWITEM => { row(&a, &*(lp as *const DRAWITEMSTRUCT)); 1 }
        WM_CTLCOLORLISTBOX => a.side as isize,
        WM_CTLCOLOREDIT => {
            let c = if a.light { 0xFFFFFF } else { 0x1F1F1F };
            SetTextColor(wp as HDC, rich::bgr(a.colors().2));
            SetBkColor(wp as HDC, c);
            a.page as isize // the same colour
        }
        WM_COMMAND => {
            match (wp as i32 & 0xFFFF, (wp >> 16) as u32) {
                (SEARCH, EN_CHANGE) => { SetTimer(h, T_FIND, 200, None); }
                (LIST, LBN_SELCHANGE) if a.in_tasks.get() => { let t = picked(&a); if let Some(t) = t { open_task(&t); } }
                (LIST, LBN_SELCHANGE) => { let i = SendMessageW(a.list, LB_GETCURSEL, 0, 0); let p = a.rows.borrow().get(i as usize).map(|m| m.path.clone()); if let Some(p) = p { open(&p); } }
                (TEXT, EN_CHANGE) if !a.loading.get() => { a.dirty.set(true); status(""); SetTimer(h, T_SAVE, 1200, None); }
                _ => {}
            }
            0
        }
        WM_NOTIFY => {
            let n = &*(lp as *const NMHDR);
            if n.hwndFrom == a.text.h && n.code == rich::EN_SELCHANGE && !a.loading.get() { pressed(&a); }
            if n.hwndFrom == a.text.h && n.code == rich::EN_LINK {
                let l = ptr::read_unaligned(lp as *const rich::EnLink);
                let s = a.text.selection();
                if l.msg == WM_LBUTTONUP && s.min == s.max { follow(&a, l.range); return 1; }
            }
            0
        }
        WM_CONTEXTMENU if wp as HWND == a.list && a.in_tasks.get() => {
            let mut p = at;
            if lp != -1 {
                let mut c = p;
                ScreenToClient(a.list, &mut c);
                let i = SendMessageW(a.list, LB_ITEMFROMPOINT, 0, (c.y as isize) << 16 | c.x as isize & 0xFFFF);
                if i >> 16 != 0 { return 0; }
                SendMessageW(a.list, LB_SETCURSEL, (i & 0xFFFF) as usize, 0);
            } else { p = POINT { x: 0, y: 0 }; ClientToScreen(a.list, &mut p); }
            let Some(t) = picked(&a) else { return 0 };
            let v = [(1, t!("Открыть заметку", "Open the note", zh: "打开所在笔记", tw: "開啟所在筆記")), (2, t!("Напоминание…", "Reminder…", zh: "设置提醒…", tw: "設定提醒…")), (0, ""), (3, t!("Удалить задачу", "Delete the task", zh: "删除这条任务", tw: "刪除這條任務"))];
            match popup(&a, &v, p) { 1 => open_task(&t), 2 => remind_task(&a, &t), 3 => { task_change(&t, Op::Drop); } _ => {} }
            0
        }
        WM_FAILED => { status(t!("Напоминание не удалось поставить", "The reminder could not be set", zh: "提醒没有设上：系统的计划任务不可用", tw: "提醒沒有設上：系統的排程工作不可用")); 0 }
        WM_CONTEXTMENU if wp as HWND == a.list => {
            let mut p = at;
            if lp != -1 {
                let mut c = p;
                ScreenToClient(a.list, &mut c);
                let i = SendMessageW(a.list, LB_ITEMFROMPOINT, 0, (c.y as isize) << 16 | c.x as isize & 0xFFFF);
                let row = a.rows.borrow().get((i & 0xFFFF) as usize).filter(|_| i >> 16 == 0).map(|m| m.path.clone());
                let Some(q) = row else { return 0 };
                open(&q);
            } else { p = POINT { x: 0, y: 0 }; ClientToScreen(a.list, &mut p); }
            let v = [(M_REVEAL, t!("Показать в папке", "Show in folder", zh: "打开所在文件夹", tw: "開啟所在資料夾")), (M_FILE, t!("Копировать файл (для чата)", "Copy as a file (to paste into a chat)", zh: "复制为文件（可粘贴到微信、QQ）", tw: "複製為檔案（可貼到聊天視窗）")), (0, ""), (M_DELETE, t!("Удалить заметку", "Delete the note", zh: "删除这条笔记", tw: "刪除這則筆記"))];
            let id = popup(&a, &v, p);
            if id != 0 { command(&a, id); }
            0
        }
        WM_DROPFILES => { let f = clip::files(wp as HDROP); DragFinish(wp as HDROP); add_files(&a, &f); 0 }
        WM_TIMER => {
            match wp {
                T_SAVE => { save(false); }
                T_FIND => { KillTimer(h, T_FIND); refresh(); }
                T_LOOK => look(),
                _ => {}
            }
            0
        }
        WM_ACTIVATE => {
            if wp & 0xFFFF != 0 { SetTimer(h, T_LOOK, 5000, None); look(); refresh(); SetFocus(a.text.h); } else { KillTimer(h, T_LOOK); save(false); }
            0
        }
        WM_COPYDATA => {
            let c = &*(lp as *const COPYDATASTRUCT);
            let s = String::from_utf16_lossy(std::slice::from_raw_parts(c.lpData as *const u16, c.cbData as usize / 2));
            if !s.starts_with('t') { // a task ticked in a reminder does not call the window up
                if IsIconic(h) != 0 { ShowWindow(h, SW_RESTORE); }
                SetForegroundWindow(h);
            }
            asked(s.trim_end_matches('\0'))
        }
        WM_QUERYENDSESSION => save(false) as isize,
        WM_CLOSE => { if leave() { DestroyWindow(h); } 0 }
        WM_DESTROY => {
            let mut p: WINDOWPLACEMENT = std::mem::zeroed();
            p.length = size_of::<WINDOWPLACEMENT>() as u32;
            GetWindowPlacement(h, &mut p);
            let r = p.rcNormalPosition;
            let _ = fs::write(store::config("window.txt"), format!("{} {} {} {} {}", r.left, r.top, r.right - r.left, r.bottom - r.top, (p.showCmd == SW_SHOWMAXIMIZED as u32) as i32));
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(h, m, wp, lp),
    }
}}
