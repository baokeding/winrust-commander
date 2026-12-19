//! "Manage the right-click menu": every shell extension that adds to the menus of files, folders, drives and the folder
//! background, with its DLL and maker. Unticking one puts its CLSID on Windows' own block list for this user
//! (HKCU\...\Shell Extensions\Blocked), which the shell honours everywhere: in this window and in Explorer. Ticking it
//! again takes it off. No admin rights, nothing deleted: a slow or crashing extension is simply not loaded.

use super::*;
use std::cell::Cell;
use windows_sys::Win32::Graphics::Gdi::{CreateFontW, DeleteObject, COLOR_BTNFACE};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::EnableWindow;

const BLOCKED: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Shell Extensions\Blocked";
const BLOCKED_LM: &str = r"HKLM\Software\Microsoft\Windows\CurrentVersion\Shell Extensions\Blocked";

/// (where the menu shows, registry key under HKCR)
const PLACES: [(&str, &str); 6] = [
    ("文件", r"*\shellex\ContextMenuHandlers"),
    ("文件和文件夹", r"AllFilesystemObjects\shellex\ContextMenuHandlers"),
    ("文件夹", r"Directory\shellex\ContextMenuHandlers"),
    ("文件夹", r"Folder\shellex\ContextMenuHandlers"),
    ("空白处", r"Directory\Background\shellex\ContextMenuHandlers"),
    ("磁盘", r"Drive\shellex\ContextMenuHandlers"),
];

#[derive(Clone, Debug)]
pub struct Ext { pub clsid: String, pub name: String, pub places: Vec<&'static str>, pub dll: String, pub maker: String, pub blocked: bool, pub by_admin: bool }

fn is_guid(s: &str) -> bool { s.len() == 38 && s.starts_with('{') && s.ends_with('}') }

fn expand(s: &str) -> String {
    use windows_sys::Win32::System::Environment::ExpandEnvironmentStringsW;
    let src = w(s);
    let mut b = vec![0u16; 1024];
    let n = unsafe { ExpandEnvironmentStringsW(src.as_ptr(), b.as_mut_ptr(), b.len() as u32) } as usize;
    if n == 0 || n > b.len() { return s.to_string(); }
    String::from_utf16_lossy(&b[..n - 1])
}

/// The CompanyName of a DLL's version resource.
fn maker(dll: &str) -> String {
    use windows_sys::Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW};
    let p = w(dll);
    unsafe {
        let n = GetFileVersionInfoSizeW(p.as_ptr(), ptr::null_mut());
        if n == 0 { return String::new(); }
        let mut buf = vec![0u8; n as usize];
        if GetFileVersionInfoW(p.as_ptr(), 0, n, buf.as_mut_ptr() as _) == 0 { return String::new(); }
        let (mut tr, mut tl) = (ptr::null_mut(), 0u32);
        let lang = if VerQueryValueW(buf.as_ptr() as _, w(r"\VarFileInfo\Translation").as_ptr(), &mut tr, &mut tl) != 0 && tl >= 4 {
            let t = std::slice::from_raw_parts(tr as *const u16, 2);
            format!("{:04x}{:04x}", t[0], t[1])
        } else { "040904b0".into() };
        for l in [lang.as_str(), "040904b0", "080404b0", "000004b0"] {
            let (mut v, mut vl) = (ptr::null_mut(), 0u32);
            if VerQueryValueW(buf.as_ptr() as _, w(&format!(r"\StringFileInfo\{l}\CompanyName")).as_ptr(), &mut v, &mut vl) != 0 && vl > 1 {
                return String::from_utf16_lossy(std::slice::from_raw_parts(v as *const u16, vl as usize - 1)).trim().to_string();
            }
        }
        String::new()
    }
}

/// Every context-menu extension, one row per CLSID, third-party ones first.
pub fn scan() -> Vec<Ext> {
    use winrust_common::reg;
    let mut out: Vec<Ext> = vec![];
    let blocked_cu: Vec<String> = reg::values(BLOCKED).into_iter().map(|v| v.0.to_ascii_uppercase()).collect();
    let blocked_lm: Vec<String> = reg::values(BLOCKED_LM).into_iter().map(|v| v.0.to_ascii_uppercase()).collect();
    for (place, key) in PLACES {
        for sub in reg::subkeys(&format!(r"HKCR\{key}")) {
            let def = reg::get_text(&format!(r"HKCR\{key}\{sub}"), "").unwrap_or_default();
            let clsid = if is_guid(&def) { def } else if is_guid(&sub) { sub.clone() } else { continue };
            let up = clsid.to_ascii_uppercase();
            if let Some(e) = out.iter_mut().find(|e| e.clsid.eq_ignore_ascii_case(&clsid)) {
                if !e.places.contains(&place) { e.places.push(place); }
                continue;
            }
            let cname = reg::get_text(&format!(r"HKCR\CLSID\{clsid}"), "").unwrap_or_default();
            let name = if !cname.is_empty() && !is_guid(&sub) { format!("{sub}  ({cname})") } else if !is_guid(&sub) { sub.clone() } else if !cname.is_empty() { cname } else { clsid.clone() };
            let dll = reg::get_text(&format!(r"HKCR\CLSID\{clsid}\InprocServer32"), "").map(|d| expand(d.trim_matches('"'))).unwrap_or_default();
            let mk = if dll.is_empty() { String::new() } else { maker(&dll) };
            out.push(Ext { clsid, name, places: vec![place], dll, maker: mk, blocked: blocked_cu.contains(&up) || blocked_lm.contains(&up), by_admin: blocked_lm.contains(&up) });
        }
    }
    out.sort_by_key(|e| (e.maker.starts_with("Microsoft"), e.name.to_lowercase()));
    out
}

/// On or off for this user. false = could not write.
pub fn set_blocked(clsid: &str, block: bool, name: &str) -> bool {
    use windows_sys::Win32::System::Registry::{RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ};
    if block {
        let (key, n, v) = (w(r"Software\Microsoft\Windows\CurrentVersion\Shell Extensions\Blocked"), w(clsid), w(name));
        unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), n.as_ptr(), REG_SZ, v.as_ptr() as _, (v.len() * 2) as u32) == 0 }
    } else {
        winrust_common::reg::delete_value(BLOCKED, clsid)
    }
}

thread_local! {
    static ROWS: RefCell<Vec<Ext>> = const { RefCell::new(Vec::new()) };
    static FILLING: Cell<bool> = const { Cell::new(false) };
    static CHANGED: Cell<bool> = const { Cell::new(false) };
}

const ID_LIST: i32 = 301;
const ID_NOTE: i32 = 302;

unsafe fn fill(win: HWND) { unsafe {
    let list = GetDlgItem(win, ID_LIST);
    FILLING.set(true);
    SendMessageW(list, LVM_DELETEALLITEMS, 0, 0);
    let rows = scan();
    for (i, e) in rows.iter().enumerate() {
        let cols = [e.name.clone(), e.places.join("、"), if e.maker.is_empty() { "?".into() } else { e.maker.clone() }, e.dll.clone()];
        for (c, t) in cols.iter().enumerate() {
            let wt = w(t);
            let mut it: LVITEMW = std::mem::zeroed();
            it.mask = LVIF_TEXT;
            it.iItem = i as i32;
            it.iSubItem = c as i32;
            it.pszText = wt.as_ptr() as *mut _;
            SendMessageW(list, if c == 0 { LVM_INSERTITEMW } else { LVM_SETITEMTEXTW }, i, &it as *const _ as isize);
        }
        let mut st: LVITEMW = std::mem::zeroed();
        st.stateMask = LVIS_STATEIMAGEMASK;
        st.state = (if e.blocked { 1 } else { 2 }) << 12; // 1 = unticked, 2 = ticked
        SendMessageW(list, LVM_SETITEMSTATE, i, &st as *const _ as isize);
    }
    ROWS.with_borrow_mut(|r| *r = rows);
    FILLING.set(false);
}}

unsafe fn on_toggle(win: HWND, i: usize, ticked: bool) { unsafe {
    let Some(e) = ROWS.with_borrow(|r| r.get(i).cloned()) else { return };
    if e.blocked == !ticked { return; }
    if e.by_admin && ticked {
        warn(win, t!("Отключено администратором (HKLM): включить можно только там", "Blocked by an administrator (HKLM): it can only be allowed there", zh: "这一项是管理员在 HKLM 里禁用的，只能在那里恢复", tw: "這一項是管理員在 HKLM 裡停用的，只能在那裡恢復"));
        fill(win);
        return;
    }
    if set_blocked(&e.clsid, !ticked, &e.name) {
        ROWS.with_borrow_mut(|r| if let Some(x) = r.get_mut(i) { x.blocked = !ticked; });
        CHANGED.set(true);
    } else {
        warn(win, t!("Не удалось записать в реестр", "Could not write to the registry", zh: "写入注册表失败", tw: "寫入登錄檔失敗"));
        fill(win);
    }
}}

unsafe fn layout(win: HWND) { unsafe {
    let mut rc: RECT = std::mem::zeroed();
    GetClientRect(win, &mut rc);
    let m = ui::sc(12);
    let by = rc.bottom - m - ui::sc(30);
    MoveWindow(GetDlgItem(win, ID_NOTE), m, m, rc.right - 2 * m, ui::sc(40), 1);
    MoveWindow(GetDlgItem(win, ID_LIST), m, m + ui::sc(44), rc.right - 2 * m, by - m - ui::sc(52), 1);
    MoveWindow(GetDlgItem(win, 3), m, by, ui::sc(140), ui::sc(30), 1);
    MoveWindow(GetDlgItem(win, 2), rc.right - m - ui::sc(100), by, ui::sc(100), ui::sc(30), 1);
}}

unsafe extern "system" fn proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT { unsafe {
    match m {
        WM_SIZE => { layout(h); 0 }
        WM_NOTIFY => {
            let hdr = &*(lp as *const NMHDR);
            if hdr.idFrom == ID_LIST as usize && hdr.code == LVN_ITEMCHANGED && !FILLING.get() {
                let nm = &*(lp as *const NMLISTVIEW);
                if nm.uChanged & LVIF_STATE != 0 && (nm.uNewState ^ nm.uOldState) & LVIS_STATEIMAGEMASK != 0 && nm.iItem >= 0 {
                    on_toggle(h, nm.iItem as usize, (nm.uNewState & LVIS_STATEIMAGEMASK) >> 12 == 2);
                }
            }
            0
        }
        WM_COMMAND => {
            match (wp & 0xFFFF) as i32 {
                2 => { DestroyWindow(h); }
                3 => { // all third-party ones off: the quick cure for a slow menu
                    let n = ROWS.with_borrow(|r| r.iter().filter(|e| !e.blocked && !e.maker.starts_with("Microsoft")).map(|e| (e.clsid.clone(), e.name.clone())).collect::<Vec<_>>());
                    for (c, name) in &n { set_blocked(c, true, name); }
                    if !n.is_empty() { CHANGED.set(true); }
                    fill(h);
                }
                _ => {}
            }
            0
        }
        WM_GETMINMAXINFO => { (*(lp as *mut MINMAXINFO)).ptMinTrackSize = POINT { x: ui::sc(640), y: ui::sc(360) }; 0 }
        WM_CLOSE => { DestroyWindow(h); 0 }
        _ => DefWindowProcW(h, m, wp, lp),
    }
}}

/// The window, modal to the file window.
pub unsafe fn show(pane: HWND) { unsafe {
    CHANGED.set(false);
    let inst = GetModuleHandleW(ptr::null());
    let cls = w("RustMenuManager");
    RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(proc), hInstance: inst, lpszClassName: cls.as_ptr(), hCursor: LoadCursorW(ptr::null_mut(), IDC_ARROW), hIcon: LoadIconW(inst, 1 as _), hbrBackground: (COLOR_BTNFACE + 1) as _, ..std::mem::zeroed() });
    let root = GetAncestor(pane, GA_ROOT);
    let mut pr: RECT = std::mem::zeroed();
    GetWindowRect(root, &mut pr);
    let (ww, wh) = (ui::sc(980), ui::sc(620));
    let title = t!("Управление контекстным меню", "Manage the right-click menu", zh: "右键菜单管理", tw: "右鍵選單管理");
    let win = CreateWindowExW(0, cls.as_ptr(), w(title).as_ptr(), WS_OVERLAPPEDWINDOW & !WS_MINIMIZEBOX | WS_CLIPCHILDREN,
        pr.left + (pr.right - pr.left - ww) / 2, pr.top + (pr.bottom - pr.top - wh) / 2, ww, wh, root, ptr::null_mut(), inst, ptr::null());
    let font = CreateFontW(-ui::sc(14), 0, 0, 0, 400, 0, 0, 0, 1, 0, 0, 5, 0, w("Microsoft YaHei UI").as_ptr());
    let add = |cls: &str, text: &str, style: u32, ex: u32, id: i32| {
        let c = CreateWindowExW(ex, w(cls).as_ptr(), w(text).as_ptr(), WS_CHILD | WS_VISIBLE | style, 0, 0, 10, 10, win, id as isize as _, inst, ptr::null());
        SendMessageW(c, WM_SETFONT, font as usize, 1);
        c
    };
    add("STATIC", t!("Снимите флажок, чтобы отключить расширение (для этого пользователя, и в Проводнике тоже). Сначала сторонние. Изменения видны в новых окнах.",
        "Untick an extension to turn it off (for this user, in Explorer too). Third-party ones are listed first. Takes effect in new windows.",
        zh: "取消勾选即禁用该扩展（只影响当前用户，系统资源管理器也一样生效）。第三方的排在前面。重新打开窗口后生效，随时可以勾回来。",
        tw: "取消勾選即停用該擴充（只影響目前使用者，系統檔案總管也一樣生效）。第三方的排在前面。重新開啟視窗後生效，隨時可以勾回來。"), 0, 0, ID_NOTE);
    let list = add("SysListView32", "", WS_TABSTOP | LVS_REPORT | LVS_SINGLESEL | LVS_SHOWSELALWAYS, WS_EX_CLIENTEDGE, ID_LIST);
    SendMessageW(list, LVM_SETEXTENDEDLISTVIEWSTYLE, 0, (LVS_EX_FULLROWSELECT | LVS_EX_DOUBLEBUFFER | LVS_EX_CHECKBOXES) as isize);
    for (i, (t, cx)) in [(t!("Расширение", "Extension", zh: "扩展", tw: "擴充"), 300), (t!("Где", "Where", zh: "出现在", tw: "出現在"), 140), (t!("Производитель", "Maker", zh: "厂商", tw: "廠商"), 170), (t!("Файл", "File", zh: "程序文件", tw: "程式檔案"), 330)].iter().enumerate() {
        let wt = w(t);
        let mut c: LVCOLUMNW = std::mem::zeroed();
        c.mask = LVCF_TEXT | LVCF_WIDTH;
        c.cx = ui::sc(*cx);
        c.pszText = wt.as_ptr() as *mut _;
        SendMessageW(list, LVM_INSERTCOLUMNW, i, &c as *const _ as isize);
    }
    add("BUTTON", t!("Отключить все сторонние", "Turn off all third-party", zh: "禁用全部第三方", tw: "停用全部第三方"), WS_TABSTOP, 0, 3);
    add("BUTTON", t!("Закрыть", "Close", zh: "关闭", tw: "關閉"), WS_TABSTOP | BS_DEFPUSHBUTTON as u32, 0, 2);
    layout(win);
    fill(win);
    ShowWindow(win, SW_SHOW);
    SetFocus(list);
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
}}

#[cfg(test)]
mod tests {
    #[test]
    fn finds_the_extensions_windows_ships() {
        let all = super::scan();
        assert!(!all.is_empty());
        assert!(all.iter().all(|e| super::is_guid(&e.clsid)));
        // one row per CLSID
        let mut ids: Vec<String> = all.iter().map(|e| e.clsid.to_ascii_uppercase()).collect();
        ids.sort();
        let n = ids.len();
        ids.dedup();
        assert_eq!(ids.len(), n);
    }
}
