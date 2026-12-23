//! rust-explorer: the subclassed edit boxes.
//! (split out of main.rs; shares its items through `super::*`).

use super::*;

/// F4 / Ctrl+L / Alt+D: the address box, its text selected.
pub(super) fn address_focus() {
    let (edit, tab) = ST.with_borrow(|st| (st.edit, st.tab));
    unsafe {
        if ui::asking() { // out of the search box: an address again
            ui::set_asking(false);
            SetWindowTextW(edit, w(&address_text(&cur_dir())).as_ptr());
            ui::place_edit(tab);
            InvalidateRect(tab, ptr::null(), 0);
        }
        ShowWindow(edit, SW_SHOW);
        SetFocus(edit);
    }
    put(edit, EM_SETSEL, 0, -1);
}

/// Address box in search mode: a grey hint says what typing does (a "?" in front still works, for those used to it). Hits on
/// screen: their query is there to be changed.
pub(super) fn search_focus() {
    let (edit, tab) = ST.with_borrow(|st| (st.edit, st.tab));
    ui::set_asking(true);
    unsafe {
        SetWindowTextW(edit, w(&search::query().unwrap_or_default()).as_ptr());
        SetFocus(edit);
    }
    ui::set_asking(true); // SetFocus ran the focus handlers; the box is still taking a search
    put(edit, EM_SETSEL, 0, -1);
    search_hint();
    ui::place_edit(tab); // narrower: the switch between folder and PC is beside it
}

/// What the empty search box says, and the switch beside it.
pub(super) fn search_hint() {
    let (edit, tab) = ST.with_borrow(|st| (st.edit, st.tab));
    let hint = if search::pc() { t!("Поиск файлов на этом компьютере", "Search files on this PC", ja: "この PC のファイルを検索", pt: "Pesquisar arquivos neste computador", zh: "搜索本机所有磁盘", es: "Buscar archivos en este equipo", de: "Dateien auf diesem PC suchen", fr: "Rechercher des fichiers sur ce PC", tr: "Bu bilgisayarda dosya ara", tw: "搜尋本機所有磁碟") }
        else { t!("Поиск в этой папке и вложенных", "Search this folder and below", ja: "このフォルダー以下を検索", pt: "Pesquisar nesta pasta e subpastas", zh: "搜索当前文件夹及子文件夹", es: "Buscar en esta carpeta y subcarpetas", de: "In diesem Ordner und Unterordnern suchen", fr: "Rechercher dans ce dossier et ses sous-dossiers", tr: "Bu klasörde ve alt klasörlerde ara", tw: "搜尋目前資料夾及子資料夾") };
    unsafe {
        SendMessageW(edit, 0x1501, 1, w(hint).as_ptr() as isize); // EM_SETCUEBANNER, shown while focused too
        InvalidateRect(edit, ptr::null(), 1);
        InvalidateRect(tab, ptr::null(), 0); // the pill's magnifier and switch
    }
}

/// Trace of the icon drags (%TEMP%\rx-drag.log), to find out where one stops working. Cheap: a few lines per drag.
pub(super) fn drag_log(s: &str) {
    use std::io::Write;
    let p = std::env::temp_dir().join("rx-drag.log");
    if let Ok(mut f) = fs::OpenOptions::new().create(true).append(true).open(p) { let _ = writeln!(f, "{s}"); }
}

/// Ctrl+Backspace in an edit box (it arrives as WM_CHAR 0x7F): deletes back to the start of the previous word.
pub(super) unsafe fn delete_word(h: HWND) {
    unsafe {
        let (mut a, mut b) = (0u32, 0u32);
        SendMessageW(h, EM_GETSEL, &mut a as *mut u32 as usize, &mut b as *mut u32 as isize);
        if a == b {
            let n = GetWindowTextLengthW(h) as usize;
            let mut buf = vec![0u16; n + 1];
            GetWindowTextW(h, buf.as_mut_ptr(), n as i32 + 1);
            let mut i = a as usize;
            while i > 0 && buf[i - 1] == b' ' as u16 { i -= 1; }
            while i > 0 && buf[i - 1] != b' ' as u16 { i -= 1; }
            SendMessageW(h, EM_SETSEL, i, a as isize);
        }
        SendMessageW(h, EM_REPLACESEL, 1, w("").as_ptr() as isize);
    }
}

/// Rename box subclass: Ctrl+Backspace plus layered-desktop refresh while typing.
pub(super) unsafe extern "system" fn label_proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        if m == WM_WINDOWPOSCHANGING && !desk() {
            ui::clamp_rename_pos(lp);
        }
        if m == WM_CHAR && wp == 0x7F {
            delete_word(h);
            if desk() { desk_alpha::request_render(ST.with_borrow(|st| st.list)); }
            return 0;
        }
        if m == WM_LABEL_FULL {
            // the thumbnail view shows a shortened label: replace what the list put in the box with the whole name
            let (name, sel) = *Box::from_raw(lp as *mut (Vec<u16>, usize));
            SetWindowTextW(h, name.as_ptr());
            SendMessageW(h, EM_SETSEL, 0, sel as isize);
            return 1;
        }
        let r = CallWindowProcW(std::mem::transmute::<isize, WNDPROC>(LABEL_OLD.load(std::sync::atomic::Ordering::Relaxed)), h, m, wp, lp);
        if desk() && matches!(m, WM_CHAR | WM_KEYDOWN | WM_KEYUP | WM_PASTE | WM_CUT) { desk_alpha::request_render(ST.with_borrow(|st| st.list)); }
        r
    }
}

/// Address bar subclass: Enter / Esc go to the main window, everything else is the normal edit control.
pub(super) unsafe extern "system" fn edit_proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        if matches!(wp, 13 | 27) && matches!(m, WM_KEYDOWN | WM_CHAR) {
            if m == WM_KEYDOWN { PostMessageW(pane_of(h), WM_GO, wp, 0); }
            return 0; // WM_CHAR swallowed so there is no beep
        }
        if m == WM_CHAR && wp == 0x7F { delete_word(h); return 0; }
        CallWindowProcW(std::mem::transmute::<isize, WNDPROC>(EDIT_OLD.load(std::sync::atomic::Ordering::Relaxed)), h, m, wp, lp)
    }
}
