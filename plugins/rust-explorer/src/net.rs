//! "Network" (网上邻居) in the left pane: the computers on the local network, then the shared folders of one of them.
//! Two virtual levels, "Network" and "Network\PC"; a share is a real path (\\PC\share) and is opened as one.
//! Computers come from lan.rs, plus the servers of mapped drives and of the UNC folders visited before. Nothing here waits
//! on the UI thread: a level opens at once with what is known (%APPDATA%\rust-explorer\network.txt), a worker asks the
//! network and WM_NET brings the answer.

use super::*;
use crate::lan::{self, Host};
use std::{collections::HashMap, sync::Mutex};

/// The virtual root, in the user's language (it shows in the address bar as it is).
pub fn root() -> PathBuf { PathBuf::from(t!("Сеть", "Network", ja: "ネットワーク", pt: "Rede", zh: "网络", es: "Red", de: "Netzwerk", fr: "Réseau", tr: "Ağ", tw: "網路", ko: "네트워크")) }

pub fn is_net(p: &Path) -> bool { p.starts_with(root()) }

/// The levels under the root: [] = the computers, [pc] = its shares.
fn levels(p: &Path) -> Option<Vec<String>> {
    let rest = p.strip_prefix(root()).ok()?;
    Some(rest.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect())
}

/// "Network\PC\share\more" -> \\PC\share\more: a share and below are ordinary folders.
pub fn real(p: &Path) -> Option<PathBuf> {
    let l = levels(p)?;
    if l.len() < 2 { return None; }
    if l[0] == ftp::SCHEME { return Some(ftp::parse(&format!("ftp://{}", l[1..].join("/")))?.0); }
    let mut u = PathBuf::from(format!(r"\\{}\{}\", address(&l[0]), l[1]));
    for x in &l[2..] { u.push(x); }
    Some(u)
}

/// Up from a share's root (\\PC\share\) goes to the PC's list of shares.
pub fn up_from_share(p: &Path) -> Option<PathBuf> {
    let s = p.to_string_lossy();
    let rest = s.strip_prefix(r"\\")?;
    let parts: Vec<&str> = rest.split('\\').filter(|x| !x.is_empty()).collect();
    (parts.len() == 2 && !rest.starts_with(r"?\") && !rest.starts_with(r".\")).then(|| root().join(shown_for(parts[0])))
}

/// The server of a UNC path: \\PC\share\x -> PC (not \\?\ or \\.\ device paths, nor WSL).
fn server_of(s: &str) -> Option<String> {
    let rest = s.strip_prefix(r"\\")?;
    if rest.starts_with('?') || rest.starts_with('.') { return None; }
    let name = rest.split('\\').next()?.trim();
    (!name.is_empty() && !name.eq_ignore_ascii_case("wsl.localhost") && !name.eq_ignore_ascii_case("wsl$")).then(|| name.to_string())
}

/// The servers behind the mapped network drives.
fn mapped_servers() -> Vec<String> {
    use windows_sys::Win32::NetworkManagement::WNet::WNetGetConnectionW;
    let mut out = vec![];
    for l in b'A'..=b'Z' {
        let mut buf = [0u16; 512];
        let mut n = buf.len() as u32;
        if unsafe { WNetGetConnectionW(w(&format!("{}:", l as char)).as_ptr(), buf.as_mut_ptr(), &mut n) } == 0 {
            let len = buf.iter().position(|&c| c == 0).unwrap_or(0);
            if let Some(s) = server_of(&String::from_utf16_lossy(&buf[..len])) { out.push(s); }
        }
    }
    out
}

static LIST: Mutex<Option<Vec<Host>>> = Mutex::new(None);
static TABLE: Mutex<Option<Vec<(String, Option<Host>)>>> = Mutex::new(None); // dropped when either side may have changed
/// PC as shown -> its shares, or the error; and the spelling that worked.
static SHARES: Mutex<Option<HashMap<String, Result<Vec<String>, u32>>>> = Mutex::new(None);
static ADDRESS: Mutex<Option<HashMap<String, String>>> = Mutex::new(None);
static SCANNING: AtomicBool = AtomicBool::new(false);
static ASKING: Mutex<Vec<String>> = Mutex::new(vec![]);
static WAITING: Mutex<Vec<isize>> = Mutex::new(vec![]); // windows to tell when the scan has news
thread_local!(static NOTE: RefCell<String> = const { RefCell::new(String::new()) }); // why the last click opened nothing

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> { m.lock().unwrap_or_else(|e| e.into_inner()) }

fn file() -> PathBuf { PathBuf::from(env::var_os("APPDATA").unwrap_or_default()).join(r"rust-explorer\network.txt") }

fn hosts() -> Vec<Host> {
    if cfg!(test) { return vec![]; }
    lock(&LIST).get_or_insert_with(|| lan::from_text(&fs::read_to_string(file()).unwrap_or_default())).clone()
}

fn found(v: Vec<Host>, done: bool) {
    let v = lan::merge(hosts(), v, lan::unix(), done);
    if done { let _ = fs::create_dir_all(file().parent().unwrap_or(Path::new(""))); let _ = fs::write(file(), lan::to_text(&v)); }
    *lock(&LIST) = Some(v);
    *lock(&TABLE) = None;
}

/// The servers used before, as they were spelled: a saved login belongs to the spelling.
fn used() -> Vec<String> {
    let mut v = mapped_servers();
    v.extend(recent::visited_unc().iter().filter_map(|s| server_of(s)));
    let mut seen = std::collections::HashSet::new();
    v.retain(|s| seen.insert(s.to_uppercase()));
    v
}

fn is_host(h: &Host, server: &str) -> bool {
    let bare = server.strip_suffix(".local").unwrap_or(server);
    server.parse() == Ok(h.ip) || (!h.name.is_empty() && h.name.eq_ignore_ascii_case(bare))
}

/// Everything to show, each with its own label: computers first, then the rest by address.
/// Kept between paints: finding the used servers reads a file and asks for 26 drive letters.
fn table() -> Vec<(String, Option<Host>)> {
    if let Some(v) = lock(&TABLE).as_ref() { return v.clone(); }
    let v = label_all(hosts(), if cfg!(test) { vec![] } else { used() });
    *lock(&TABLE) = Some(v.clone());
    v
}

fn label_all(mut hosts: Vec<Host>, used: Vec<String>) -> Vec<(String, Option<Host>)> {
    hosts.sort_by_key(|h| (h.kind, h.name.is_empty(), h.name.to_lowercase(), h.ip));
    let extra: Vec<String> = used.into_iter().filter(|s| !hosts.iter().any(|h| is_host(h, s))).collect();
    let mut out: Vec<(String, Option<Host>)> = vec![];
    for h in hosts {
        let name = if h.name.is_empty() { h.ip.to_string() } else if out.iter().any(|x| x.0.eq_ignore_ascii_case(&h.name)) { format!("{} ({})", h.name, h.ip) } else { h.name.clone() };
        out.push((name, Some(h)));
    }
    let at = out.iter().take_while(|x| x.1.as_ref().is_some_and(|h| h.kind <= lan::SHARE)).count();
    out.splice(at..at, extra.into_iter().map(|s| (s, None)));
    out
}

fn host(shown: &str) -> Option<Host> { table().into_iter().find(|x| x.0.eq_ignore_ascii_case(shown))?.1 }

/// The label of a server in a real path.
fn shown_for(server: &str) -> String {
    table().into_iter().find(|x| x.1.as_ref().is_some_and(|h| is_host(h, server))).map_or_else(|| server.to_string(), |x| x.0)
}

fn address(shown: &str) -> String { lock(&ADDRESS).as_ref().and_then(|m| m.get(shown).cloned()).unwrap_or_else(|| shown.to_string()) }

/// The second and third column of a computer's row, and its icon.
pub fn address_of(dir: &Path, name: &str) -> Option<String> {
    levels(dir)?.is_empty().then(|| host(name).map_or(String::new(), |h| h.ip.to_string()))
}

pub fn kind_of(dir: &Path, name: &str) -> Option<String> {
    if !levels(dir)?.is_empty() { return Some(t!("Общая папка", "Shared folder", zh: "共享文件夹", tw: "共用資料夾").into()); }
    if ftp::parse(name).is_some() { return Some(t!("Сервер FTP", "FTP server", zh: "FTP 服务器", tw: "FTP 伺服器").into()); }
    let pc = t!("Компьютер", "Computer", zh: "电脑", tw: "電腦");
    let Some(h) = host(name) else { return Some(pc.into()) };
    if !h.up { return Some(t!("Не в сети", "Offline", zh: "电脑，不在线", tw: "電腦，不在線上").into()); }
    Some(match h.kind {
        lan::ME => t!("Этот компьютер", "This computer", zh: "本机", tw: "本機"),
        lan::SHARE => t!("Компьютер, общие папки", "Computer, shares files", zh: "电脑，有共享", tw: "電腦，有共用"),
        lan::PC => pc,
        lan::PRINTER => t!("Принтер", "Printer", zh: "打印机", tw: "印表機"),
        lan::ROUTER => t!("Роутер", "Router", zh: "路由器", tw: "路由器"),
        _ => t!("Другое устройство", "Other device", zh: "其他设备", tw: "其他裝置"),
    }.into())
}

pub fn icon(p: &Path) -> Option<i32> {
    use windows_sys::Win32::UI::Shell::{SIID_DESKTOPPC, SIID_DRIVENET, SIID_PRINTER, SIID_WORLD};
    let l = levels(p)?;
    if l.first().is_some_and(|x| x == ftp::SCHEME) { return stock(SIID_DRIVENET); }
    let [pc] = l.as_slice() else { return None };
    stock(match host(pc).map(|h| h.kind) { Some(lan::PRINTER) => SIID_PRINTER, Some(lan::ROUTER) => SIID_WORLD, Some(lan::OTHER) => SIID_DRIVENET, _ => SIID_DESKTOPPC })
}

fn stock(id: i32) -> Option<i32> {
    use windows_sys::Win32::UI::Shell::{SHGSI_SYSICONINDEX, SHGetStockIconInfo, SHSTOCKICONINFO};
    let mut si: SHSTOCKICONINFO = unsafe { std::mem::zeroed() };
    si.cbSize = size_of::<SHSTOCKICONINFO>() as u32;
    (unsafe { SHGetStockIconInfo(id, SHGSI_SYSICONINDEX, &mut si) } >= 0).then_some(si.iSysImageIndex)
}

pub fn is_root(p: &Path) -> bool { levels(p).is_some_and(|l| l.is_empty()) }

/// The status line of these places.
pub fn status(dir: &Path) -> Option<String> {
    if ftp::is(dir) { return ftp::status(dir); }
    let note = NOTE.with_borrow(|n| n.clone());
    if !note.is_empty() { return Some(note); }
    let l = levels(dir)?;
    let Some(pc) = l.first() else {
        let v = table();
        let pcs = v.iter().filter(|x| x.1.as_ref().is_none_or(|h| h.kind <= lan::PC)).count();
        let s = tf!("Компьютеров: {}  ·  других устройств: {}", "{} computers  ·  {} other devices", zh: "{} 台电脑  ·  {} 台其他设备", tw: "{} 台電腦  ·  {} 台其他裝置", pcs, v.len() - pcs);
        return Some(if SCANNING.load(Relaxed) { format!("{s}  ·  {}", t!("поиск…", "searching…", zh: "正在查找…", tw: "正在尋找…")) } else { s });
    };
    if let Some(Err(e)) = lock(&SHARES).as_ref().and_then(|m| m.get(pc)) { return Some(why(pc, *e)); }
    lock(&ASKING).contains(pc).then(|| tf!("Подключение к {}…", "Connecting to {}…", zh: "正在连接 {}…", tw: "正在連線 {}…", pc))
}

const LOGIN: [u32; 7] = [5, 86, 1326, 1327, 1331, 1909, 2202]; // access denied, wrong or missing name / password
const SILENT: u32 = 53; // ERROR_BAD_NETPATH

fn why(pc: &str, e: u32) -> String {
    if LOGIN.contains(&e) { tf!("{}: нужны имя пользователя и пароль (F5 — ещё раз)", "{} wants a user name and password (F5 to try again)", zh: "{} 需要用户名和密码（按 F5 再试）", tw: "{} 需要使用者名稱和密碼（按 F5 再試）", pc) }
    else { tf!("{} не в сети или не открывает общие папки", "{} is offline or shares no folders", zh: "{} 不在线，或者没有开共享文件夹", tw: "{} 不在線上，或沒有共用資料夾", pc) }
}

/// Asks the network about the level being opened; the answer comes as WM_NET.
pub fn start(h: HWND, dir: &Path) {
    NOTE.with_borrow_mut(String::clear);
    let Some(l) = levels(dir) else { return };
    *lock(&TABLE) = None;
    match l.as_slice() { [] => look(h), [pc] => ask_shares(h, pc, true), _ => {} }
}

fn look(h: HWND) {
    let w = h as isize;
    { let mut v = lock(&WAITING); if !v.contains(&w) { v.push(w); } }
    if SCANNING.swap(true, Relaxed) { return; }
    std::thread::spawn(|| {
        let tell = || for w in lock(&WAITING).iter() { unsafe { PostMessageW(*w as HWND, WM_NET, 0, 0) }; };
        let all = lan::scan(|v| { found(v, false); tell(); });
        found(all, true);
        SCANNING.store(false, Relaxed);
        tell();
        lock(&WAITING).clear();
        // the first question for a Windows name can take ten seconds: ask now, so a click finds the answer ready
        for (name, h) in table() {
            if h.is_none_or(|h| h.kind == lan::SHARE && h.up) { std::thread::spawn(move || { let _ = std::net::ToSocketAddrs::to_socket_addrs(&(name.as_str(), 445)); }); }
        }
    });
}

fn ask_shares(h: HWND, pc: &str, login: bool) {
    { let mut v = lock(&ASKING); if v.iter().any(|x| x == pc) { return; } v.push(pc.to_string()); }
    let old = { let mut m = lock(&SHARES); let m = m.get_or_insert_default(); if m.get(pc).is_some_and(|r| r.is_err()) { m.remove(pc); } m.contains_key(pc) };
    let (w, pc) = (h as isize, pc.to_string());
    std::thread::spawn(move || {
        let host = host(&pc);
        let mut names: Vec<String> = used().into_iter().filter(|s| host.as_ref().is_some_and(|h| is_host(h, s))).collect();
        names.push(host.as_ref().filter(|h| !h.name.is_empty()).map_or(pc.clone(), |h| h.name.clone()));
        names.extend(host.as_ref().map(|h| h.ip.to_string()));
        let mut got = Err(SILENT);
        if host.as_ref().is_none_or(|h| lan::answers(h.ip)) {
            for n in names {
                got = shares(&n);
                let refused = got.as_ref().is_err_and(|e| LOGIN.contains(e));
                if got.is_ok() || refused { lock(&ADDRESS).get_or_insert_default().insert(pc.clone(), n); break; }
            }
        }
        let ask = login && !old && got.as_ref().is_err_and(|e| LOGIN.contains(e));
        if got.is_ok() || !old { lock(&SHARES).get_or_insert_default().insert(pc.clone(), got); } // a passing failure does not empty a list that is open
        lock(&ASKING).retain(|x| *x != pc);
        unsafe { PostMessageW(w as HWND, WM_NET, ask as usize, 0) };
    });
}

/// WM_NET: shows the news if the window is still at this place. `login`: the computer wants a name and password.
pub fn arrived(h: HWND, login: bool) {
    let dir = cur_dir();
    if ui::searching() || !is_net(&dir) { return; }
    if login && let Some([pc]) = levels(&dir).as_deref() && lock(&SHARES).as_ref().and_then(|m| m.get(pc)).is_some_and(|r| r.is_err())
        && sign_in(h, &format!(r"\\{}\IPC$", address(pc))) { ask_shares(h, pc, false); }
    refresh(h);
}

/// Windows' own login box (it can keep the password).
fn sign_in(h: HWND, unc: &str) -> bool {
    use windows_sys::Win32::NetworkManagement::WNet::{CONNECT_INTERACTIVE, CONNECT_TEMPORARY, NETRESOURCEW, RESOURCETYPE_ANY, WNetAddConnection3W};
    let mut name = w(unc);
    let mut rn: NETRESOURCEW = unsafe { std::mem::zeroed() };
    (rn.dwType, rn.lpRemoteName) = (RESOURCETYPE_ANY, name.as_mut_ptr());
    unsafe { WNetAddConnection3W(h as _, &rn, ptr::null(), ptr::null(), CONNECT_INTERACTIVE | CONNECT_TEMPORARY) == 0 }
}

/// New rows in place: the selection and the scroll position stay, the history does not grow.
pub fn refresh(h: HWND) {
    let dir = cur_dir();
    let Some(rows) = rows_of(&dir) else { return };
    let list = ST.with_borrow(|st| st.list);
    let at = put(list, LVM_GETNEXTITEM, usize::MAX, LVNI_SELECTED as isize);
    let (n, picked, changed) = ST.with_borrow_mut(|st| {
        let picked = usize::try_from(at).ok().and_then(|i| st.rows.get(i)).map(|r| r.name.clone());
        let changed = ftp::is(&dir) || !st.rows.iter().map(|r| &r.name).eq(rows.iter().map(|r| &r.name));
        if changed { st.rows = rows; st.labels.clear(); } else { st.rows.iter_mut().for_each(|r| r.icon = -1); }
        (st.rows.len(), picked, changed)
    });
    if changed {
        reset_thumbs();
        put(list, LVM_SETITEMCOUNT, n, 2); // LVSICF_NOSCROLL
        if let Some(p) = picked { select_row(&p); }
    }
    unsafe { InvalidateRect(list, ptr::null(), 0); ui::status_dirty(h); }
}

/// A folder on a computer of this network that does not answer now: Windows would wait for it half a minute with the window
/// frozen. Says so in the status line instead, and looks where the computer went.
pub fn silent(h: HWND, dir: &Path) -> bool {
    let Some(server) = server_of(&dir.to_string_lossy()) else { return false };
    let Some(host) = hosts().into_iter().find(|x| is_host(x, &server)) else { return false };
    if host.kind == lan::ME || lan::answers(host.ip) { return false; }
    look(h);
    NOTE.with_borrow_mut(|n| *n = why(&server, SILENT));
    unsafe { ui::status_dirty(h) };
    true
}

/// The shared folders of `pc`, as `net view \\pc` lists them (disk shares, no hidden admin shares such as C$).
fn shares(pc: &str) -> Result<Vec<String>, u32> {
    use windows_sys::Win32::NetworkManagement::WNet::{NETRESOURCEW, RESOURCE_GLOBALNET, RESOURCETYPE_DISK, RESOURCEUSAGE_ALL, WNetCloseEnum, WNetEnumResourceW, WNetOpenEnumW};
    let remote = w(&format!(r"\\{pc}"));
    let mut start: NETRESOURCEW = unsafe { std::mem::zeroed() };
    start.dwScope = RESOURCE_GLOBALNET;
    start.dwType = RESOURCETYPE_DISK;
    start.lpRemoteName = remote.as_ptr() as *mut u16;
    let mut en = ptr::null_mut();
    let e = unsafe { WNetOpenEnumW(RESOURCE_GLOBALNET, RESOURCETYPE_DISK, RESOURCEUSAGE_ALL, &start, &mut en) };
    if e != 0 { return Err(e); }
    let mut out = vec![];
    let mut buf = vec![0u64; 16 * 1024 / 8]; // NETRESOURCEW entries plus their strings, 8-aligned
    loop {
        let (mut count, mut size) = (u32::MAX, (buf.len() * 8) as u32);
        let r = unsafe { WNetEnumResourceW(en, &mut count, buf.as_mut_ptr() as *mut _, &mut size) };
        if r == 259 { break; } // ERROR_NO_MORE_ITEMS
        if r != 0 { unsafe { WNetCloseEnum(en) }; return Err(r); }
        let items = unsafe { std::slice::from_raw_parts(buf.as_ptr() as *const NETRESOURCEW, count as usize) };
        for it in items {
            if it.lpRemoteName.is_null() { continue; }
            let full = unsafe { String::from_utf16_lossy(std::slice::from_raw_parts(it.lpRemoteName, (0..).take_while(|&i| *it.lpRemoteName.add(i) != 0).count())) };
            if let Some(name) = full.rsplit('\\').next().filter(|n| !n.is_empty() && !n.ends_with('$')) { out.push(name.to_string()); }
        }
    }
    unsafe { WNetCloseEnum(en) };
    out.sort_by_key(|s| s.to_lowercase());
    Ok(out)
}

/// The rows of a virtual level (all folders), as far as known, in the order to show them.
pub fn rows(dir: &Path) -> Option<Vec<String>> {
    match levels(dir)?.as_slice() {
        [] => Some(table().into_iter().map(|x| x.0).chain(ftp::sites()).collect()),
        [pc] => Some(lock(&SHARES).as_ref().and_then(|m| m.get(pc)).and_then(|r| r.as_ref().ok()).cloned().unwrap_or_default()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn virtual_levels_map_to_unc_paths() {
        let r = root();
        assert_eq!(real(&r.join("NAS")), None);
        assert_eq!(real(&r.join("NAS").join("docs")), Some(PathBuf::from(r"\\NAS\docs\")));
        assert_eq!(real(&r.join("NAS").join("docs").join("a")), Some(PathBuf::from(r"\\NAS\docs\a")));
        assert_eq!(up_from_share(Path::new(r"\\NAS\docs\")), Some(r.join("NAS")));
        assert_eq!(up_from_share(Path::new(r"\\NAS\docs\a")), None);
        assert!(is_net(&r.join("NAS")) && !is_net(Path::new(r"C:\Network")));
    }

    #[test]
    #[ignore] // needs a PC on the network: WINRUST_NET_PC=name cargo test -- --ignored net
    fn lists_shares_of_a_real_pc() {
        let Ok(pc) = std::env::var("WINRUST_NET_PC") else { return };
        println!("shares: {:?}", shares(&pc));
        assert!(shares(&pc).is_ok_and(|s| !s.is_empty()));
    }

    #[test]
    fn servers_of_unc_paths() {
        assert_eq!(server_of(r"\\NAS\docs").as_deref(), Some("NAS"));
        assert_eq!(server_of(r"\\192.168.1.100\share\x").as_deref(), Some("192.168.1.100"));
        assert_eq!(server_of(r"\\?\C:\x"), None);
        assert_eq!(server_of(r"\\wsl.localhost\Ubuntu"), None);
        assert_eq!(server_of(r"C:\x"), None);
    }

    use std::net::Ipv4Addr;

    #[test]
    fn each_computer_once_and_computers_first() {
        let h = |ip: u8, name: &str, kind| Host { ip: Ipv4Addr::new(192, 168, 1, ip), mac: 0, name: name.into(), kind, up: true, seen: 0 };
        let v = label_all(vec![h(1, "", lan::ROUTER), h(7, "Android", lan::OTHER), h(8, "Android", lan::OTHER), h(78, "box1", lan::SHARE), h(36, "ANN", lan::SHARE), h(69, "ME", lan::ME)],
            vec!["ann".into(), "192.168.1.78".into(), "box1.local".into(), "far-nas".into()]);
        assert_eq!(v.iter().map(|x| x.0.as_str()).collect::<Vec<_>>(), ["ME", "ANN", "box1", "far-nas", "192.168.1.1", "Android", "Android (192.168.1.8)"]);
    }
}
