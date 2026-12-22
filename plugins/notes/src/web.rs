//! `--serve`: the notes as a small page for the phone. Listens only on this computer's Tailscale address (a private,
//! encrypted network of the user's own devices), and answers only a browser that came with the key of the QR code.
//! Runs only while the user has switched it on.

use crate::{html, model, store, tasks::{self, Op}, tidy, w};
use std::{fs, io::Read, path::PathBuf, ptr, sync::Arc, time::Duration};
use tiny_http::{Header, Method, Request, Response, Server};
use windows_sys::Win32::System::Threading::{CreateEventW, EVENT_MODIFY_STATE, INFINITE, OpenEventW, SetEvent, WaitForSingleObject};

pub const PORT: u16 = 8737;
const EVENT: &str = "Local\\WinRustNotesPhone";
const RUN: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
const RUN_NAME: &str = "WinRust Notes phone";
const MAX_BODY: u64 = 64 << 20;

fn key_file() -> PathBuf { store::config("phone.txt") }
pub fn key() -> Option<String> { fs::read_to_string(key_file()).ok().map(|s| s.trim().to_string()).filter(|s| s.len() == 32) }

/// This computer's address in the Tailscale network (100.64.0.0/10).
pub fn address() -> Option<String> {
    use windows_sys::Win32::NetworkManagement::IpHelper::{GetIpAddrTable, MIB_IPADDRTABLE};
    let mut len = 0;
    unsafe { GetIpAddrTable(ptr::null_mut(), &mut len, 0) };
    let mut b = vec![0u32; len as usize / 4 + 16];
    len = b.len() as u32 * 4;
    let t = b.as_mut_ptr() as *mut MIB_IPADDRTABLE;
    if unsafe { GetIpAddrTable(t, &mut len, 0) } != 0 { return None; }
    let rows = unsafe { std::slice::from_raw_parts(ptr::addr_of!((*t).table) as *const windows_sys::Win32::NetworkManagement::IpHelper::MIB_IPADDRROW_XP, (*t).dwNumEntries as usize) };
    rows.iter().map(|r| r.dwAddr.to_le_bytes()).find(|a| a[0] == 100 && a[1] & 0xC0 == 64).map(|a| format!("{}.{}.{}.{}", a[0], a[1], a[2], a[3]))
}

pub fn url() -> Option<String> { Some(format!("http://{}:{PORT}/?k={}", address()?, key()?)) }

/// On: a new key, the server now and at every sign-in. Off: the key goes, so phones that had it are shut out for good.
pub fn switch(on: bool) -> std::io::Result<()> {
    use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, REG_SZ, RegDeleteKeyValueW, RegSetKeyValueW};
    if on {
        let mut k = [0u8; 16];
        use windows_sys::Win32::Security::Cryptography::{BCRYPT_USE_SYSTEM_PREFERRED_RNG, BCryptGenRandom};
        if unsafe { BCryptGenRandom(ptr::null_mut(), k.as_mut_ptr(), 16, BCRYPT_USE_SYSTEM_PREFERRED_RNG) } != 0 { return Err(std::io::Error::other("BCryptGenRandom")); }
        fs::write(key_file(), k.iter().map(|b| format!("{b:02x}")).collect::<String>())?;
        let exe = std::env::current_exe()?;
        let cmd = w(&format!("\"{}\" --serve", exe.display()));
        unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, w(RUN).as_ptr(), w(RUN_NAME).as_ptr(), REG_SZ, cmd.as_ptr() as _, cmd.len() as u32 * 2) };
        std::process::Command::new(exe).arg("--serve").spawn()?;
    } else {
        let _ = fs::remove_file(key_file());
        unsafe {
            RegDeleteKeyValueW(HKEY_CURRENT_USER, w(RUN).as_ptr(), w(RUN_NAME).as_ptr());
            let e = OpenEventW(EVENT_MODIFY_STATE, 0, w(EVENT).as_ptr());
            if !e.is_null() { SetEvent(e); }
        }
    }
    Ok(())
}

pub fn serve() {
    if key().is_none() { return; }
    let stop = unsafe { CreateEventW(ptr::null(), 1, 0, w(EVENT).as_ptr()) };
    if std::io::Error::last_os_error().raw_os_error() == Some(183) { return; } // one already runs
    // at sign-in Tailscale may not be up yet
    let server = loop {
        let at = std::env::var("WINRUST_NOTES_BIND").ok().or_else(address);
        if let Some(s) = at.and_then(|a| Server::http((a.as_str(), PORT)).ok()) { break Arc::new(s); }
        if unsafe { WaitForSingleObject(stop, 15_000) } == 0 { return; }
    };
    for _ in 0..3 {
        let s = server.clone();
        std::thread::spawn(move || while let Ok(r) = s.recv() { answer(r); });
    }
    unsafe { WaitForSingleObject(stop, INFINITE) };
    server.unblock();
    std::thread::sleep(Duration::from_millis(100));
}

fn header(k: &str, v: &str) -> Header { Header::from_bytes(k, v).unwrap() }

fn send(r: Request, code: u16, kind: &str, body: Vec<u8>, more: Option<Header>) {
    let mut a = Response::from_data(body).with_status_code(code).with_header(header("Content-Type", kind)).with_header(header("X-Content-Type-Options", "nosniff")).with_header(header("Referrer-Policy", "no-referrer"))
        .with_header(header("Content-Security-Policy", "default-src 'none';script-src 'self';style-src 'unsafe-inline';img-src 'self' data: blob:;connect-src 'self';manifest-src 'self';frame-ancestors 'none'"));
    a.add_header(more.unwrap_or_else(|| header("Cache-Control", "no-store")));
    let _ = r.respond(a);
}

fn json(s: &str) -> String {
    let mut o = String::from("\"");
    for c in s.chars() { match c { '"' | '\\' => { o.push('\\'); o.push(c); } c if (c as u32) < 32 => o.push_str(&format!("\\u{:04x}", c as u32)), c => o.push(c) } }
    o + "\""
}

pub fn unpercent(s: &str) -> String {
    let b = s.as_bytes();
    let (mut o, mut i) = (vec![], 0);
    while i < b.len() {
        match (b[i] == b'%').then(|| s.get(i + 1..i + 3).and_then(|h| u8::from_str_radix(h, 16).ok())).flatten() { Some(c) => { o.push(c); i += 3; } None => { o.push(b[i]); i += 1; } }
    }
    String::from_utf8_lossy(&o).into_owned()
}

fn page() -> String {
    let words = [
        ("search", t!("Поиск", "Search", zh: "搜索", tw: "搜尋")), ("saved", t!("Сохранено", "Saved", zh: "已保存", tw: "已儲存")), ("saving", t!("Сохранение…", "Saving…", zh: "正在保存…", tw: "正在儲存…")),
        ("failed", t!("Не сохранено, повторю", "Not saved, will retry", zh: "没存上，会自动重试", tw: "未儲存，會自動重試")), ("clash", t!("На компьютере изменили эту заметку; ваш текст сохранён отдельно", "The note was changed on the computer; your text was saved as a separate note", zh: "电脑上也改了这条笔记，你的内容已另存为副本", tw: "電腦上也改了這則筆記，你的內容已另存為複本")),
        ("remove", t!("Удалить заметку? Она попадёт в корзину компьютера.", "Delete this note? It goes to the computer's Recycle Bin.", zh: "删除这条笔记？会放进电脑的回收站。", tw: "刪除這則筆記？會放進電腦的資源回收筒。")), ("offline", t!("Нет связи с компьютером", "Cannot reach the computer", zh: "连不上电脑", tw: "連不上電腦")), ("title", t!("Заметки", "Notes", zh: "笔记", tw: "筆記")),
        ("tasks", t!("Задачи", "Tasks", zh: "任务", tw: "任務")), ("newtask", t!("Новая задача", "New task", zh: "新任务，写要做什么", tw: "新任務，寫要做什麼")), ("dropt", t!("Удалить задачу?", "Delete this task?", zh: "删除这条任务？", tw: "刪除這條任務？")), ("none", t!("Задач нет", "No tasks", zh: "没有任务", tw: "沒有任務")),
        ("when", t!("Напоминание", "Reminder", zh: "提醒时间", tw: "提醒時間")), ("ok", t!("Готово", "OK", zh: "确定", tw: "確定")), ("cancel", t!("Отмена", "Cancel", zh: "取消", tw: "取消")), ("nodue", t!("Не напоминать", "No reminder", zh: "不提醒", tw: "不提醒")), ("pcnote", t!("Напомнит компьютер: телефон сам не зазвонит", "The computer reminds: the phone itself will not ring", zh: "到点在电脑上弹出，手机不会响", tw: "到點在電腦上彈出，手機不會響")),
        ("rowadd", t!("+ строка", "+ row", zh: "加行", tw: "加列")), ("coladd", t!("+ столбец", "+ column", zh: "加列", tw: "加欄")), ("rowdel", t!("− строка", "− row", zh: "删行", tw: "刪列")), ("coldel", t!("− столбец", "− column", zh: "删列", tw: "刪欄")),
    ];
    let mut p = include_str!("phone.html").to_string();
    for (k, v) in words { p = p.replace(&format!("{{{k}}}"), &html::esc(v)); }
    p
}

fn answer(mut r: Request) {
    let url = r.url().to_string();
    let (path, query) = url.split_once('?').unwrap_or((&url, ""));
    let arg = |k: &str| query.split('&').filter_map(|p| p.split_once('=')).find(|p| p.0 == k).map(|p| unpercent(p.1));
    let Some(key) = key() else { return send(r, 403, "text/plain", vec![], None) };
    if path == "/" && arg("k").as_deref() == Some(key.as_str()) {
        let c = format!("k={key}; Path=/; Max-Age=31536000; HttpOnly; SameSite=Strict");
        let _ = r.respond(Response::empty(303).with_header(header("Set-Cookie", &c)).with_header(header("Location", "/")).with_header(header("Cache-Control", "no-store")));
        return;
    }
    let known = r.headers().iter().filter(|h| h.field.equiv("Cookie")).any(|h| h.value.as_str().split(';').any(|c| c.trim().strip_prefix("k=") == Some(key.as_str())));
    if !known { return send(r, 403, "text/plain; charset=utf-8", t!("Отсканируйте QR-код в окне заметок на компьютере.", "Scan the QR code in the notes window on the computer.", zh: "请在电脑的笔记窗口里点「手机」，扫描二维码进入。", tw: "請在電腦的筆記視窗按「手機」，掃描 QR 碼進入。").as_bytes().to_vec(), None); }
    let dir = store::dir();
    // a note is named as the list names it: never a path
    let find = |n: &str| store::list(&dir).into_iter().find(|m| m.name == n);
    let not_found = (404, "text/plain", vec![]);
    let (code, kind, body) = match (r.method(), path) {
        (Method::Get, "/") => (200, "text/html; charset=utf-8", page().into_bytes()),
        (Method::Get, "/app.js") => (200, "text/javascript; charset=utf-8", include_bytes!("phone.js").to_vec()),
        (Method::Get, "/list") => {
            let q = arg("q").unwrap_or_default().to_lowercase();
            let hit = |m: &store::Meta| q.is_empty() || m.name.to_lowercase().contains(&q) || fs::read_to_string(&m.path).is_ok_and(|s| html::plain(&s).to_lowercase().contains(&q));
            let rows: Vec<String> = store::list(&dir).iter().filter(|m| hit(m)).map(|m| format!("{{\"n\":{},\"s\":{},\"t\":{}}}", json(&m.name), json(&m.snippet), m.ver / 1000)).collect();
            (200, "application/json", format!("[{}]", rows.join(",")).into_bytes())
        }
        (Method::Get, "/tasks") => {
            let q = arg("q").unwrap_or_default().to_lowercase();
            let mut v = tasks::all(&mut tasks::Cache::new());
            v.retain(|t| t.text.to_lowercase().contains(&q));
            tasks::sort(&mut v);
            let now = tasks::Due::now();
            let rows: Vec<String> = v.iter().map(|t| format!("{{\"n\":{},\"k\":{},\"d\":{},\"t\":{},\"due\":{},\"w\":{},\"late\":{}}}", json(&store::stem(&t.path)), t.k, t.done, json(&t.text),
                json(&t.due.map_or(String::new(), |d| d.mark()[3..].replace(' ', "T"))), json(&t.due.map_or(String::new(), tasks::Due::short)), !t.done && t.due.is_some_and(|d| d < now))).collect();
            (200, "application/json", format!("[{}]", rows.join(",")).into_bytes())
        }
        (Method::Get, "/note") => match arg("n").and_then(|n| find(&n)).and_then(|m| store::load(&m.path).ok()) {
            Some((n, ver)) => (200, "application/json", format!("{{\"v\":\"{ver}\",\"h\":{}}}", json(&html::body(&n, true))).into_bytes()),
            None => not_found,
        },
        (Method::Get, p) if p.starts_with("/i/") => {
            let img = arg("n").and_then(|n| find(&n)).and_then(|m| store::load(&m.path).ok()).and_then(|(n, _)| n.images().find(|i| model::hash(&i.data) == p[3..]).map(|i| (i.mime, i.data.clone())));
            match img { Some((m, d)) => return send(r, 200, m, d, Some(header("Cache-Control", "private, max-age=31536000, immutable"))), None => not_found }
        }
        // only our own page can add this header (a form or a link on another site cannot)
        (Method::Post, _) if !r.headers().iter().any(|h| h.field.equiv("X-Notes")) => (403, "text/plain", vec![]),
        (Method::Post, "/save") => {
            let mut s = vec![];
            let read = r.as_reader().take(MAX_BODY + 1).read_to_end(&mut s);
            if read.is_err() || s.len() as u64 > MAX_BODY { return send(r, 413, "text/plain", vec![], None); }
            let old = arg("n").filter(|n| !n.is_empty()).map(|n| dir.join(format!("{}{}", n.replace(['/', '\\', ':'], ""), store::EXT)));
            let pics: Vec<_> = old.as_ref().and_then(|p| store::load(p).ok()).map(|(n, _)| n.images().cloned().collect()).unwrap_or_default();
            let lost = std::cell::Cell::new(false);
            let mut note = html::read(&String::from_utf8_lossy(&s), html::From::Note, &|src| {
                let h = src.split('?').next().unwrap_or("").rsplit('/').next().unwrap_or("");
                let d = pics.iter().find(|i| model::hash(&i.data) == h).map(|i| i.data.clone());
                if d.is_none() { lost.set(true); }
                d
            });
            let tidied = arg("tidy").is_some();
            if tidied { tidy::tidy(&mut note); }
            model::linkify(&mut note);
            // a picture named but not there any more: refuse rather than save the note without it
            if lost.get() { (409, "text/plain", vec![]) }
            else if note.is_empty() && old.is_none() { (200, "application/json", b"{\"n\":\"\",\"v\":\"0\",\"i\":[]}".to_vec()) }
            else { match store::save(&note, &dir, old.as_deref(), arg("v").and_then(|v| v.parse().ok()).unwrap_or(0)) {
                Ok(d) => {
                    let i: Vec<String> = note.images().map(|i| format!("\"{}\"", model::hash(&i.data))).collect();
                    std::thread::spawn(tasks::schedule);
                    let h = if tidied { format!(",\"h\":{}", json(&html::body(&note, true))) } else { String::new() };
                    (200, "application/json", format!("{{\"n\":{},\"v\":\"{}\",\"c\":{},\"i\":[{}]{h}}}", json(&store::stem(&d.path)), d.ver, d.clash, i.join(",")).into_bytes())
                }
                Err(e) => (500, "text/plain", e.to_string().into_bytes()),
            } }
        }
        (Method::Post, "/task") => {
            let (n, k, t) = (arg("n").unwrap_or_default(), arg("k").and_then(|k| k.parse().ok()).unwrap_or(0), arg("t").unwrap_or_default());
            let op = match arg("op").as_deref() { Some("done") => Some(Op::Done(true)), Some("open") => Some(Op::Done(false)), Some("drop") => Some(Op::Drop), Some("due") => Some(Op::Due(arg("due").and_then(|d| tasks::Due::parse(&d)))), _ => None };
            let all = tasks::all(&mut tasks::Cache::new());
            let mine = || all.iter().filter(|x| store::stem(&x.path) == n && x.text == t);
            match (mine().find(|x| x.k == k).or_else(|| mine().next()), op) {
                (Some(t), Some(op)) if tasks::act(t, op).is_ok() => { std::thread::spawn(tasks::schedule); (200, "text/plain", vec![]) }
                _ => not_found,
            }
        }
        (Method::Post, "/newtask") => {
            let mut s = String::new();
            let ok = r.as_reader().take(20_000).read_to_string(&mut s).is_ok() && !s.trim().is_empty();
            if ok && tasks::add(&s, arg("due").and_then(|d| tasks::Due::parse(&d))).is_ok() { std::thread::spawn(tasks::schedule); (200, "text/plain", vec![]) } else { (400, "text/plain", vec![]) }
        }
        (Method::Post, "/delete") => match arg("n").and_then(|n| find(&n)) { Some(m) if store::recycle(&m.path) => (200, "text/plain", vec![]), _ => not_found },
        _ => not_found,
    };
    send(r, code, kind, body, None);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn names_travel_whole() {
        assert_eq!(unpercent("%E7%AC%94%E8%AE%B0%201%"), "笔记 1%");
        assert_eq!(json("a\"b\\c\n"), "\"a\\\"b\\\\c\\u000a\"");
    }
}
