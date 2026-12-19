//! "Rename in bulk" (PowerToys PowerRename): find / replace over the names of the selected items, with a live preview.
//! Plain text or a regular expression ($1 in the replacement), case on or off, with or without the extension, every
//! match or only the first. Names that would clash, come out empty or hold characters Windows refuses are skipped.

use super::*;
use std::cell::Cell;
use windows_sys::Win32::Graphics::Gdi::{CreateFontW, DeleteObject, COLOR_BTNFACE};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::EnableWindow;

const ID_FIND: i32 = 101;
const ID_REPL: i32 = 102;
const ID_REGEX: i32 = 103;
const ID_CASE: i32 = 104;
const ID_EXT: i32 = 105;
const ID_ALL: i32 = 106;
const ID_LIST: i32 = 107;
const ID_STATUS: i32 = 108;

#[derive(Clone, Copy, Default)]
pub struct Opts { pub regex: bool, pub case: bool, pub ext: bool, pub all: bool }

/// The new name of `name`, or the reason there is none. Ok(None) = unchanged.
pub fn rename_one(name: &str, find: &str, repl: &str, o: Opts) -> Result<Option<String>, String> {
    if find.is_empty() { return Ok(None); }
    let (part, tail) = match (o.ext, name.rfind('.')) {
        (false, Some(i)) if i > 0 => (&name[..i], &name[i..]),
        _ => (name, ""),
    };
    let pat = if o.regex { find.to_string() } else { regex_lite::escape(find) };
    let pat = if o.case { pat } else { format!("(?i){pat}") };
    let re = regex_lite::Regex::new(&pat).map_err(|e| e.to_string())?;
    let new_part = match (o.regex, o.all) {
        (true, true) => re.replace_all(part, repl),
        (true, false) => re.replace(part, repl),
        (false, true) => re.replace_all(part, regex_lite::NoExpand(repl)),
        (false, false) => re.replace(part, regex_lite::NoExpand(repl)),
    };
    let new = format!("{new_part}{tail}");
    Ok((new != name).then_some(new))
}

/// Why Windows would refuse `n` as a file name, if it would.
pub fn bad_name(n: &str) -> Option<&'static str> {
    let t = n.trim_end_matches([' ', '.']);
    if t.is_empty() { return Some(t!("пустое имя", "empty name", zh: "名称为空", tw: "名稱為空")); }
    if n.chars().any(|c| "\\/:*?\"<>|".contains(c) || (c as u32) < 32) { return Some(t!("недопустимый символ", "character not allowed", zh: "含非法字符", tw: "含非法字元")); }
    if t.len() != n.len() { return Some(t!("точка или пробел в конце", "ends in a dot or space", zh: "结尾是点或空格", tw: "結尾是點或空格")); }
    None
}

/// For each item: (old name, new name or "" when unchanged, problem).
pub fn plan(paths: &[PathBuf], find: &str, repl: &str, o: Opts) -> Result<Vec<(String, String, Option<String>)>, String> {
    let mut out = vec![];
    let mut taken: std::collections::HashSet<String> = std::collections::HashSet::new();
    for p in paths {
        let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let new = rename_one(&name, find, repl, o)?;
        let Some(new) = new else { out.push((name, String::new(), None)); continue };
        let problem = if let Some(b) = bad_name(&new) { Some(b.to_string()) }
            else if !taken.insert(new.to_lowercase()) { Some(t!("повтор", "same as another new name", zh: "与另一个新名称重复", tw: "與另一個新名稱重複").to_string()) }
            else if !new.eq_ignore_ascii_case(&name) && p.with_file_name(&new).exists() { Some(t!("уже существует", "already exists", zh: "已存在同名文件", tw: "已存在同名檔案").to_string()) }
            else { None };
        out.push((name, new, problem));
    }
    Ok(out)
}

thread_local! {
    static PATHS: RefCell<Vec<PathBuf>> = const { RefCell::new(Vec::new()) };
    static DONE: Cell<bool> = const { Cell::new(false) };
}

unsafe fn text_of(win: HWND, id: i32) -> String { unsafe {
    let c = GetDlgItem(win, id);
    let n = GetWindowTextLengthW(c).max(0) as usize;
    let mut b = vec![0u16; n + 1];
    GetWindowTextW(c, b.as_mut_ptr(), b.len() as i32);
    String::from_utf16_lossy(&b[..n])
}}

unsafe fn checked(win: HWND, id: i32) -> bool { unsafe { SendMessageW(GetDlgItem(win, id), BM_GETCHECK, 0, 0) == 1 } }

unsafe fn opts(win: HWND) -> Opts { unsafe { Opts { regex: checked(win, ID_REGEX), case: checked(win, ID_CASE), ext: checked(win, ID_EXT), all: checked(win, ID_ALL) } } }

unsafe fn refresh(win: HWND) { unsafe {
    let list = GetDlgItem(win, ID_LIST);
    SendMessageW(list, LVM_DELETEALLITEMS, 0, 0);
    let (find, repl, o) = (text_of(win, ID_FIND), text_of(win, ID_REPL), opts(win));
    let r = PATHS.with_borrow(|p| plan(p, &find, &repl, o));
    let status = match r {
        Err(e) => tf!("Ошибка в выражении: {}", "Bad expression: {}", zh: "正则表达式有误：{}", tw: "規則運算式有誤：{}", e.lines().last().unwrap_or("")),
        Ok(rows) => {
            for (i, (old, new, problem)) in rows.iter().enumerate() {
                let shown = match problem { Some(p) => format!("{new}   ⚠ {p}"), None => new.clone() };
                let (a, b) = (w(old), w(&shown));
                let mut it: LVITEMW = std::mem::zeroed();
                it.mask = LVIF_TEXT;
                it.iItem = i as i32;
                it.pszText = a.as_ptr() as *mut _;
                SendMessageW(list, LVM_INSERTITEMW, 0, &it as *const _ as isize);
                it.iSubItem = 1;
                it.pszText = b.as_ptr() as *mut _;
                SendMessageW(list, LVM_SETITEMTEXTW, i, &it as *const _ as isize);
            }
            let n = rows.iter().filter(|r| !r.1.is_empty() && r.2.is_none()).count();
            let bad = rows.iter().filter(|r| r.2.is_some()).count();
            if bad > 0 { tf!("Будет переименовано: {}, пропущено: {}", "{} to rename, {} skipped", zh: "将改名 {} 个，跳过 {} 个", tw: "將改名 {} 個，略過 {} 個", n, bad) }
            else { tf!("Будет переименовано: {}", "{} to rename", zh: "将改名 {} 个", tw: "將改名 {} 個", n) }
        }
    };
    SetWindowTextW(GetDlgItem(win, ID_STATUS), w(&status).as_ptr());
}}

unsafe fn apply(win: HWND) { unsafe {
    let (find, repl, o) = (text_of(win, ID_FIND), text_of(win, ID_REPL), opts(win));
    let paths = PATHS.with_borrow(Clone::clone);
    let Ok(rows) = plan(&paths, &find, &repl, o) else { return };
    let mut errs = vec![];
    for (p, (_, new, problem)) in paths.iter().zip(rows) {
        if new.is_empty() || problem.is_some() { continue; }
        if let Err(e) = fs::rename(p, p.with_file_name(&new)) { errs.push(format!("{}: {e}", p.display())); }
    }
    if !errs.is_empty() { warn(win, &errs.join("\n")); }
    DONE.set(true);
}}

unsafe fn layout(win: HWND) { unsafe {
    let mut rc: RECT = std::mem::zeroed();
    GetClientRect(win, &mut rc);
    let (s, m) = (|v: i32| ui::sc(v), ui::sc(12));
    let lw = s(70);
    let row = s(28);
    let mv = |id: i32, x: i32, y: i32, w: i32, h: i32| { MoveWindow(GetDlgItem(win, id), x, y, w, h, 1); };
    mv(201, m, m + s(4), lw, s(22));
    mv(ID_FIND, m + lw, m, rc.right - 2 * m - lw, s(24));
    mv(202, m, m + row + s(4), lw, s(22));
    mv(ID_REPL, m + lw, m + row, rc.right - 2 * m - lw, s(24));
    let cy = m + 2 * row + s(4);
    let cw = (rc.right - 2 * m) / 4;
    for (i, id) in [ID_REGEX, ID_CASE, ID_EXT, ID_ALL].into_iter().enumerate() { mv(id, m + cw * i as i32, cy, cw, s(22)); }
    let ly = cy + s(30);
    let by = rc.bottom - m - s(30);
    mv(ID_LIST, m, ly, rc.right - 2 * m, by - ly - s(8));
    mv(ID_STATUS, m, by + s(6), rc.right - 2 * m - s(220), s(22));
    mv(1, rc.right - m - s(210), by, s(100), s(30));
    mv(2, rc.right - m - s(100), by, s(100), s(30));
    let list = GetDlgItem(win, ID_LIST);
    let half = (rc.right - 2 * m - s(24)) / 2;
    SendMessageW(list, LVM_SETCOLUMNWIDTH, 0, half as isize);
    SendMessageW(list, LVM_SETCOLUMNWIDTH, 1, half as isize);
}}

unsafe extern "system" fn proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT { unsafe {
    match m {
        WM_SIZE => { layout(h); 0 }
        WM_COMMAND => {
            let (id, code) = ((wp & 0xFFFF) as i32, (wp >> 16) as u32);
            match id {
                1 => { apply(h); DestroyWindow(h); }
                2 => { DestroyWindow(h); }
                ID_FIND | ID_REPL if code == EN_CHANGE => refresh(h),
                ID_REGEX | ID_CASE | ID_EXT | ID_ALL if code == BN_CLICKED => refresh(h),
                _ => {}
            }
            0
        }
        WM_GETMINMAXINFO => { (*(lp as *mut MINMAXINFO)).ptMinTrackSize = POINT { x: ui::sc(560), y: ui::sc(360) }; 0 }
        WM_CLOSE => { DestroyWindow(h); 0 }
        _ => DefWindowProcW(h, m, wp, lp),
    }
}}

/// The right-click item. Modal to the window: its own loop until the dialog closes, then the folder is reloaded.
pub unsafe fn show(pane: HWND, paths: Vec<PathBuf>) { unsafe {
    if paths.is_empty() { return; }
    PATHS.with_borrow_mut(|p| *p = paths);
    DONE.set(false);
    let inst = GetModuleHandleW(ptr::null());
    let cls = w("RustBulkRename");
    RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(proc), hInstance: inst, lpszClassName: cls.as_ptr(), hCursor: LoadCursorW(ptr::null_mut(), IDC_ARROW), hIcon: LoadIconW(inst, 1 as _), hbrBackground: (COLOR_BTNFACE + 1) as _, ..std::mem::zeroed() });
    let root = GetAncestor(pane, GA_ROOT);
    let mut pr: RECT = std::mem::zeroed();
    GetWindowRect(root, &mut pr);
    let (ww, wh) = (ui::sc(760), ui::sc(540));
    let title = t!("Массовое переименование", "Rename in bulk", zh: "批量改名", tw: "批次重新命名");
    let win = CreateWindowExW(WS_EX_DLGMODALFRAME, cls.as_ptr(), w(title).as_ptr(), WS_OVERLAPPEDWINDOW & !WS_MINIMIZEBOX | WS_CLIPCHILDREN,
        pr.left + (pr.right - pr.left - ww) / 2, pr.top + (pr.bottom - pr.top - wh) / 2, ww, wh, root, ptr::null_mut(), inst, ptr::null());
    let font = CreateFontW(-ui::sc(14), 0, 0, 0, 400, 0, 0, 0, 1, 0, 0, 5, 0, w("Microsoft YaHei UI").as_ptr());
    let add = |cls: &str, text: &str, style: u32, ex: u32, id: i32| {
        let c = CreateWindowExW(ex, w(cls).as_ptr(), w(text).as_ptr(), WS_CHILD | WS_VISIBLE | style, 0, 0, 10, 10, win, id as isize as _, inst, ptr::null());
        SendMessageW(c, WM_SETFONT, font as usize, 1);
        c
    };
    add("STATIC", t!("Найти", "Find", zh: "查找", tw: "尋找"), 0, 0, 201);
    let find = add("EDIT", "", WS_TABSTOP | ES_AUTOHSCROLL as u32, WS_EX_CLIENTEDGE, ID_FIND);
    add("STATIC", t!("Заменить на", "Replace with", zh: "替换为", tw: "取代為"), 0, 0, 202);
    add("EDIT", "", WS_TABSTOP | ES_AUTOHSCROLL as u32, WS_EX_CLIENTEDGE, ID_REPL);
    let chk = BS_AUTOCHECKBOX as u32 | WS_TABSTOP;
    add("BUTTON", t!("Регулярное выражение", "Regular expression", zh: "正则表达式", tw: "規則運算式"), chk, 0, ID_REGEX);
    add("BUTTON", t!("Учитывать регистр", "Match case", zh: "区分大小写", tw: "區分大小寫"), chk, 0, ID_CASE);
    add("BUTTON", t!("С расширением", "Include extension", zh: "包括扩展名", tw: "包含副檔名"), chk, 0, ID_EXT);
    let all = add("BUTTON", t!("Все совпадения", "Every match", zh: "替换全部匹配", tw: "取代全部相符"), chk, 0, ID_ALL);
    SendMessageW(all, BM_SETCHECK, 1, 0);
    let list = add("SysListView32", "", WS_TABSTOP | LVS_REPORT | LVS_NOSORTHEADER | LVS_SHOWSELALWAYS, WS_EX_CLIENTEDGE, ID_LIST);
    SendMessageW(list, LVM_SETEXTENDEDLISTVIEWSTYLE, 0, (LVS_EX_FULLROWSELECT | LVS_EX_DOUBLEBUFFER) as isize);
    for (i, t) in [t!("Имя", "Name", zh: "原名称", tw: "原名稱"), t!("Новое имя", "New name", zh: "新名称", tw: "新名稱")].iter().enumerate() {
        let wt = w(t);
        let mut c: LVCOLUMNW = std::mem::zeroed();
        c.mask = LVCF_TEXT | LVCF_WIDTH;
        c.cx = ui::sc(300);
        c.pszText = wt.as_ptr() as *mut _;
        SendMessageW(list, LVM_INSERTCOLUMNW, i, &c as *const _ as isize);
    }
    add("STATIC", "", 0, 0, ID_STATUS);
    add("BUTTON", t!("Переименовать", "Rename", zh: "改名", tw: "重新命名"), WS_TABSTOP | BS_DEFPUSHBUTTON as u32, 0, 1);
    add("BUTTON", t!("Отмена", "Cancel", zh: "取消", tw: "取消"), WS_TABSTOP, 0, 2);
    layout(win);
    refresh(win);
    ShowWindow(win, SW_SHOW);
    SetFocus(find);
    EnableWindow(root, 0);
    let mut msg = std::mem::zeroed();
    while IsWindow(win) != 0 && GetMessageW(&mut msg, ptr::null_mut(), 0, 0) > 0 {
        if msg.message == WM_KEYDOWN && msg.wParam == 0x1B && (msg.hwnd == win || IsChild(win, msg.hwnd) != 0) { DestroyWindow(win); continue; }
        if IsDialogMessageW(win, &msg) != 0 { continue; }
        TranslateMessage(&msg);
        DispatchMessageW(&msg);
    }
    EnableWindow(root, 1);
    SetForegroundWindow(root);
    DeleteObject(font as _);
    if DONE.get() { reload(pane); }
}}

#[cfg(test)]
mod tests {
    use super::*;

    const O: Opts = Opts { regex: false, case: false, ext: false, all: true };

    #[test]
    fn plain_text_any_case_name_only() {
        assert_eq!(rename_one("IMG_001.JPG", "img_", "Trip ", O).unwrap().as_deref(), Some("Trip 001.JPG"));
        assert_eq!(rename_one("a.jpg", "jpg", "png", O).unwrap(), None); // the extension is left alone
        assert_eq!(rename_one("a.jpg", "jpg", "png", Opts { ext: true, ..O }).unwrap().as_deref(), Some("a.png"));
        assert_eq!(rename_one("a$b.txt", "$", "$1", O).unwrap().as_deref(), Some("a$1b.txt")); // literal, no groups
    }

    #[test]
    fn regex_groups_and_first_only() {
        let r = Opts { regex: true, ..O };
        assert_eq!(rename_one("2026-12-19 plan.dwg", r"(\d+)-(\d+)-(\d+)", "$3.$2.$1", r).unwrap().as_deref(), Some("19.12.2026 plan.dwg"));
        assert_eq!(rename_one("aaa.txt", "a", "b", Opts { all: false, ..O }).unwrap().as_deref(), Some("baa.txt"));
        assert!(rename_one("x", "(", "", r).is_err());
    }

    #[test]
    fn clashes_and_bad_names_are_flagged() {
        let d = std::env::temp_dir().join(format!("bulk-test-{}", std::process::id()));
        fs::create_dir_all(&d).unwrap();
        for n in ["a1.txt", "a2.txt", "b.txt"] { fs::write(d.join(n), "").unwrap(); }
        let paths: Vec<PathBuf> = ["a1.txt", "a2.txt"].iter().map(|n| d.join(n)).collect();
        let rows = plan(&paths, r"\d", "", Opts { regex: true, ..O }).unwrap();
        assert!(rows[0].2.is_none() && rows[1].2.is_some()); // both would be "a.txt"
        let rows = plan(&paths, "a1", "b", O).unwrap();
        assert!(rows[0].2.is_some()); // b.txt exists
        assert!(bad_name("a:b").is_some() && bad_name("ok.txt").is_none() && bad_name("x.").is_some());
        let _ = fs::remove_dir_all(&d);
    }
}
