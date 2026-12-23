//! ftp:// folders in the pane: browse, open, copy out, copy in, rename, delete, new folder.
//! An address is an ordinary PathBuf ("ftp://host:port/dir/file"), so tabs, history and the path pill work as for a folder;
//! `text` is its canonical spelling. Nothing here waits on the UI thread: a folder opens at once with what is known, a
//! worker asks the server and WM_FTP brings the answer. Transfers are jobs (jobs.rs): progress in the status line, Esc stops.
//! Passwords: in memory, or in Windows' Credential Manager when "remember" is ticked; never in a file or in the address.
// shortcut: plain FTP only (no FTPS); a file opened from the server is a copy, changes to it are not sent back

use super::*;
use std::{collections::HashMap, io::{self, BufRead, BufReader, Read, Write}, net::{TcpStream, ToSocketAddrs}, sync::Mutex, time::Duration};

pub const SCHEME: &str = "ftp:";

pub fn is(p: &Path) -> bool { p.components().next().is_some_and(|c| c.as_os_str().eq_ignore_ascii_case(SCHEME)) }

fn parts(p: &Path) -> Vec<String> { p.components().skip(1).map(|c| c.as_os_str().to_string_lossy().into_owned()).collect() }

/// The address as it is written: "ftp://host:port/a/b".
pub fn text(p: &Path) -> String { format!("ftp://{}", parts(p).join("/")) }

fn site(p: &Path) -> String { parts(p).into_iter().next().unwrap_or_default() }

/// The path on the server.
fn remote(p: &Path) -> String { format!("/{}", parts(p)[1..].join("/")) }

pub fn is_root(p: &Path) -> bool { is(p) && parts(p).len() == 1 }

/// A typed address: (the folder without login data, the login if one was typed). None = not an ftp address.
pub fn parse(s: &str) -> Option<(PathBuf, Option<(String, String)>)> {
    let s = s.trim();
    if !s.get(..6)?.eq_ignore_ascii_case("ftp://") { return None; }
    let rest = &s[6..];
    let (at, path) = rest.split_at(rest.find(['/', '\\']).unwrap_or(rest.len()));
    let (login, host) = match at.rsplit_once('@') { Some((l, h)) => (Some(l), h), None => (None, at) };
    let (name, port) = match host.rsplit_once(':') { Some((n, p)) => (n, p.parse::<u16>().ok()?), None => (host, 21) };
    if name.is_empty() || name.contains([':', '?', '*', ' ', '|', '<', '>', '"']) { return None; }
    let mut p = PathBuf::from(format!("ftp://{}", if port == 21 { name.to_lowercase() } else { format!("{}:{port}", name.to_lowercase()) }));
    for x in path.split(['/', '\\']).filter(|x| usable(x)) { p.push(unescape(x)); }
    let login = login.map(|l| { let (u, w) = l.split_once(':').unwrap_or((l, "")); (unescape(u), unescape(w)) });
    Some((p, login))
}

/// %20 and the like. A name that would not be a plain name afterwards (or is no UTF-8) stays as it was.
fn unescape(s: &str) -> String {
    let (b, mut out, mut i) = (s.as_bytes(), vec![], 0);
    while i < b.len() {
        match (b[i] == b'%').then(|| s.get(i + 1..i + 3).and_then(|h| u8::from_str_radix(h, 16).ok())).flatten() {
            Some(x) => { out.push(x); i += 3; }
            None => { out.push(b[i]); i += 1; }
        }
    }
    String::from_utf8(out).ok().filter(|t| usable(t)).unwrap_or_else(|| s.to_string())
}

/// A name from the server that can stand as one part of a path: it must not climb out of the folder or name a drive.
fn usable(n: &str) -> bool {
    !n.is_empty() && n != "." && n != ".." && !n.contains(['/', '\\']) && !n.chars().any(char::is_control) && n.as_bytes().get(1) != Some(&b':')
}

/// `n` as a name Windows accepts.
fn local_name(n: &str) -> String {
    let mut s: String = n.chars().map(|c| if c.is_control() || r#"<>:"/\|?*"#.contains(c) { '_' } else { c }).collect();
    if s.ends_with(['.', ' ']) { s.pop(); s.push('_'); }
    let stem = s.split('.').next().unwrap_or("").trim_end().to_uppercase();
    let device = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL") || (stem.len() == 4 && (stem.starts_with("COM") || stem.starts_with("LPT")) && stem.as_bytes()[3].is_ascii_digit());
    if device { s.insert(0, '_'); }
    s
}

// ---------- the protocol ----------

/// `code`: the server's reply, 0 = no connection or it broke, 1 = stopped with Esc.
#[derive(Clone, Debug)]
struct Fail { code: u16, text: String }
type Res<T> = Result<T, Fail>;
impl From<io::Error> for Fail { fn from(e: io::Error) -> Self { Fail { code: 0, text: e.to_string() } } }
fn stopped() -> Fail { Fail { code: 1, text: t!("Остановлено", "Stopped", zh: "已停止", tw: "已停止").into() } }

#[derive(Clone, Debug, PartialEq)]
pub struct Item { name: String, dir: bool, link: bool, size: u64, time: u64 }

struct Conn { r: BufReader<TcpStream>, local: bool /* names in the Windows code page, not UTF-8 */, epsv: bool, mlsd: bool }

const WAIT: Duration = Duration::from_secs(15);

fn dial(a: std::net::SocketAddr) -> io::Result<TcpStream> {
    let s = TcpStream::connect_timeout(&a, Duration::from_secs(5))?;
    s.set_read_timeout(Some(WAIT))?;
    s.set_write_timeout(Some(WAIT))?;
    Ok(s)
}

impl Conn {
    fn open(site: &str, user: &str, pass: &str) -> Res<Conn> {
        let host = if site.contains(':') { site.to_string() } else { format!("{site}:21") };
        let mut last = io::Error::from(io::ErrorKind::NotFound);
        let mut s = None;
        for a in host.to_socket_addrs()? { match dial(a) { Ok(x) => { s = Some(x); break; } Err(e) => last = e } }
        let Some(s) = s else { return Err(last.into()) };
        let _ = s.set_nodelay(true);
        let mut c = Conn { r: BufReader::new(s), local: false, epsv: true, mlsd: true };
        while c.reply()?.0 < 200 {} // 120: "ready in a moment"
        let mut r = c.say(&format!("USER {user}"))?;
        if r.0 == 331 { r = c.say(&format!("PASS {pass}"))?; }
        if r.0 >= 300 { return Err(Fail { code: 530, text: r.1 }); }
        let _ = c.say("OPTS UTF8 ON")?;
        c.want("TYPE I")?;
        Ok(c)
    }

    fn reply(&mut self) -> Res<(u16, String)> {
        let mut first: Option<Vec<u8>> = None;
        for _ in 0..1000 {
            let mut l = vec![];
            (&mut self.r).take(64 << 10).read_until(b'\n', &mut l)?;
            if l.is_empty() { return Err(io::Error::from(io::ErrorKind::UnexpectedEof).into()); }
            let start = first.get_or_insert_with(|| l.clone());
            // "220-text" ... "220 end"
            let done = l.len() >= 4 && start.len() >= 3 && l[..3] == start[..3] && l[3] != b'-';
            if done || (l.len() < 4 && l[..l.len().min(3)].iter().all(u8::is_ascii_digit)) {
                let t = self.decode(&l).trim_end().to_string();
                let code = t.get(..3).and_then(|c| c.parse().ok()).ok_or_else(|| Fail { code: 0, text: t.clone() })?;
                return Ok((code, t.get(4..).unwrap_or("").to_string()));
            }
        }
        Err(io::Error::from(io::ErrorKind::InvalidData).into())
    }

    fn decode(&mut self, b: &[u8]) -> String {
        if let Ok(s) = std::str::from_utf8(b) { return s.to_string(); }
        self.local = true;
        use windows_sys::Win32::Globalization::{CP_ACP, MultiByteToWideChar};
        let mut u = vec![0u16; b.len() + 1];
        let n = unsafe { MultiByteToWideChar(CP_ACP, 0, b.as_ptr(), b.len() as i32, u.as_mut_ptr(), u.len() as i32) };
        String::from_utf16_lossy(&u[..n.max(0) as usize])
    }

    fn send(&mut self, cmd: &str) -> Res<()> {
        if cmd.chars().any(char::is_control) { return Err(Fail { code: 553, text: t!("Недопустимое имя", "Invalid name", zh: "名称无效", tw: "名稱無效").into() }); }
        let mut b = cmd.as_bytes().to_vec();
        if self.local && !cmd.is_ascii() {
            use windows_sys::Win32::Globalization::{CP_ACP, WideCharToMultiByte};
            let u: Vec<u16> = cmd.encode_utf16().collect();
            b = vec![0; u.len() * 4];
            let n = unsafe { WideCharToMultiByte(CP_ACP, 0, u.as_ptr(), u.len() as i32, b.as_mut_ptr(), b.len() as i32, ptr::null(), ptr::null_mut()) };
            b.truncate(n.max(0) as usize);
        }
        b.extend(b"\r\n");
        Ok(self.r.get_mut().write_all(&b)?)
    }

    fn say(&mut self, cmd: &str) -> Res<(u16, String)> {
        self.send(cmd)?;
        let r = self.reply()?;
        if r.0 < 500 || cmd.is_ascii() || self.local { return Ok(r); }
        // "no such file" can mean that an old server does not read UTF-8: once more in the Windows code page
        self.local = true;
        self.send(cmd)?;
        let again = self.reply()?;
        if again.0 < 500 { return Ok(again); }
        self.local = false;
        Ok(r)
    }

    /// `say`, where a refusal is an error.
    fn want(&mut self, cmd: &str) -> Res<String> {
        let (code, text) = self.say(cmd)?;
        if code < 400 { Ok(text) } else { Err(Fail { code, text }) }
    }

    /// Starts a command that sends or takes data; always to the server's own address, whatever PASV claims.
    fn data(&mut self, cmd: &str) -> Res<TcpStream> {
        let mut port = None;
        if self.epsv {
            let (code, t) = self.say("EPSV")?;
            if code == 229 { port = t.rsplit('|').nth(1).and_then(|p| p.parse::<u16>().ok()); } else { self.epsv = false; }
        }
        if port.is_none() {
            let t = self.want("PASV")?;
            let n: Vec<u16> = t.split(|c: char| !c.is_ascii_digit()).filter_map(|x| x.parse().ok()).collect();
            port = n.len().checked_sub(6).map(|i| (n[i + 4] & 255) << 8 | n[i + 5] & 255);
        }
        let Some(port) = port else { return Err(io::Error::from(io::ErrorKind::InvalidData).into()) };
        let s = dial((self.r.get_ref().peer_addr()?.ip(), port).into())?;
        self.want(cmd)?;
        Ok(s)
    }

    fn done(&mut self) -> Res<()> {
        let (code, text) = self.reply()?;
        if code < 400 { Ok(()) } else { Err(Fail { code, text }) }
    }

    fn list(&mut self, dir: &str) -> Res<Vec<Item>> {
        self.want(&format!("CWD {dir}"))?;
        let mut s = if self.mlsd {
            match self.data("MLSD") {
                Err(e) if e.code >= 500 => { self.mlsd = false; None }
                r => Some(r?),
            }
        } else { None };
        if s.is_none() { s = Some(self.data("LIST")?); }
        let mut b = vec![];
        s.take().unwrap().take(64 << 20).read_to_end(&mut b)?;
        self.done()?;
        let t = self.decode(&b);
        Ok(t.lines().filter_map(|l| if self.mlsd { mlsd_line(l) } else { list_line(l, now()) }).filter(|i| usable(&i.name)).collect())
    }

    fn get(&mut self, from: &str, to: &Path, p: &jobs::Progress) -> Res<()> {
        let mut f = fs::File::create(to)?;
        let mut s = self.data(&format!("RETR {from}"))?;
        pump(&mut s, &mut f, p)?;
        drop(s);
        self.done()
    }

    fn put(&mut self, from: &Path, to: &str, p: &jobs::Progress) -> Res<()> {
        let mut f = fs::File::open(from)?;
        let mut s = self.data(&format!("STOR {to}"))?;
        pump(&mut f, &mut s, p)?;
        let _ = s.shutdown(std::net::Shutdown::Write);
        drop(s);
        // a phone can take a while to write a big file out
        self.r.get_ref().set_read_timeout(Some(WAIT * 8))?;
        let r = self.done();
        self.r.get_ref().set_read_timeout(Some(WAIT))?;
        r
    }
}

fn pump(from: &mut impl Read, to: &mut impl Write, p: &jobs::Progress) -> Res<()> {
    let mut b = vec![0u8; 256 << 10];
    loop {
        if p.cancelled() { return Err(stopped()); }
        let n = from.read(&mut b)?;
        if n == 0 { return Ok(to.flush()?); }
        to.write_all(&b[..n])?;
        p.bytes.fetch_add(n as u64, Relaxed);
    }
}

/// 100 ns units since 1601 of a UTC date.
fn filetime(y: i64, mo: i64, d: i64, secs: i64) -> u64 {
    let (y2, m2) = if mo > 2 { (y, mo - 3) } else { (y - 1, mo + 9) };
    let days = 365 * y2 + y2.div_euclid(4) - y2.div_euclid(100) + y2.div_euclid(400) + (153 * m2 + 2) / 5 + d - 1 - 584_694; // 1601-01-01
    ((days * 86_400 + secs).max(0) as u64) * 10_000_000
}

/// "type=file;size=12;modify=20261223101500; name"
fn mlsd_line(l: &str) -> Option<Item> {
    let (facts, name) = l.split_once(' ')?;
    let mut it = Item { name: name.to_string(), dir: false, link: false, size: 0, time: 0 };
    for f in facts.split(';') {
        let Some((k, v)) = f.split_once('=') else { continue };
        match k.to_ascii_lowercase().as_str() {
            "type" => match v.to_ascii_lowercase().as_str() {
                "cdir" | "pdir" => return None,
                "dir" => it.dir = true,
                t if t.starts_with("os.unix=s") => (it.dir, it.link) = (true, true), // slink / symlink
                _ => {}
            },
            "size" => it.size = v.parse().unwrap_or(0),
            "modify" => {
                let n = |a: usize, b: usize| v.get(a..b).and_then(|x| x.parse::<i64>().ok());
                if let (Some(y), Some(m), Some(d), Some(h), Some(mi), Some(s)) = (n(0, 4), n(4, 6), n(6, 8), n(8, 10), n(10, 12), n(12, 14)) { it.time = filetime(y, m, d, h * 3600 + mi * 60 + s); }
            }
            _ => {}
        }
    }
    if it.dir { it.size = 0; }
    Some(it)
}

/// A line of LIST: Unix "drwxr-xr-x 2 u g 4096 Dec 23 10:15 name" or DOS "12-23-26 10:15AM <DIR> name".
fn list_line(l: &str, now: u64) -> Option<Item> {
    // the first `n` words, and all that follows one space after them
    fn words(l: &str, n: usize) -> Option<(Vec<&str>, &str)> {
        let (mut v, mut rest) = (vec![], l);
        for _ in 0..n {
            rest = rest.trim_start();
            let e = rest.find(' ')?;
            v.push(&rest[..e]);
            rest = &rest[e..];
        }
        Some((v, rest))
    }
    let clock = |t: &str| -> Option<i64> {
        let up = t.to_ascii_uppercase();
        let (h, m) = up.trim_end_matches(['A', 'P', 'M']).split_once(':')?;
        let (h, m): (i64, i64) = (h.parse().ok()?, m.parse().ok()?);
        Some((if up.ends_with("PM") { h % 12 + 12 } else if up.ends_with("AM") { h % 12 } else { h }) * 3600 + m * 60)
    };
    if l.starts_with(|c: char| c.is_ascii_digit()) {
        let (v, rest) = words(l, 3)?;
        let d: Vec<i64> = v[0].split('-').filter_map(|x| x.parse().ok()).collect();
        let [mo, day, y] = d[..] else { return None };
        let y = if y < 70 { y + 2000 } else if y < 100 { y + 1900 } else { y };
        let dir = v[2].eq_ignore_ascii_case("<DIR>");
        return Some(Item { name: rest.trim_start().to_string(), dir, link: false, size: v[2].parse().unwrap_or(0), time: to_utc(filetime(y, mo, day, clock(v[1])?)) });
    }
    let kind = l.chars().next().filter(|c| "-dl".contains(*c))?;
    // some servers leave the group out
    let (v, rest) = [8, 7].iter().find_map(|&n| words(l, n).filter(|(v, _)| month(v[n - 3]).is_some() && v[n - 4].parse::<u64>().is_ok()))?;
    let n = v.len();
    let (mo, day) = (month(v[n - 3])?, v[n - 2].parse::<i64>().ok()?);
    let time = if v[n - 1].contains(':') {
        let s = clock(v[n - 1])?;
        let y = 1601 + (now / 10_000_000 / 86_400) as i64 * 400 / 146_097;
        // no year = within the last months; a date ahead of us is last year's
        (y - 1..=y + 1).rev().map(|y| filetime(y, mo, day, s)).find(|&t| t <= now + 2 * 86_400 * 10_000_000)?
    } else { filetime(v[n - 1].parse().ok()?, mo, day, 0) };
    let name = rest.strip_prefix(' ').unwrap_or(rest);
    let name = if kind == 'l' { name.split(" -> ").next()? } else { name };
    Some(Item { name: name.to_string(), dir: kind != '-', link: kind == 'l', size: if kind == '-' { v[n - 4].parse().unwrap_or(0) } else { 0 }, time: to_utc(time) })
}

fn month(s: &str) -> Option<i64> {
    ["jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec"].iter().position(|m| s.eq_ignore_ascii_case(m)).map(|i| i as i64 + 1)
}

/// LIST shows the server's clock; on a home network that is ours.
fn to_utc(t: u64) -> u64 {
    use windows_sys::Win32::{Foundation::FILETIME, Storage::FileSystem::LocalFileTimeToFileTime};
    let l = FILETIME { dwLowDateTime: t as u32, dwHighDateTime: (t >> 32) as u32 };
    let mut u = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
    if unsafe { LocalFileTimeToFileTime(&l, &mut u) } == 0 { return t; }
    (u.dwHighDateTime as u64) << 32 | u.dwLowDateTime as u64
}

fn now() -> u64 { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos() as u64 / 100) + 116_444_736_000_000_000 }

// ---------- logins ----------

#[derive(Clone)]
struct Login { user: String, pass: String, save: bool }

static LOGINS: Mutex<Option<HashMap<String, Login>>> = Mutex::new(None);
static IDLE: Mutex<Vec<(String, Conn)>> = Mutex::new(vec![]); // open connections nobody uses right now

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> { m.lock().unwrap_or_else(|e| e.into_inner()) }

/// The login typed in the address.
pub fn remember(p: &Path, login: Option<(String, String)>) {
    let Some((user, pass)) = login else { return };
    lock(&IDLE).retain(|c| c.0 != site(p)); // those are somebody else's
    lock(&LOGINS).get_or_insert_default().insert(site(p), Login { user, pass, save: false });
}

fn target(site: &str) -> Vec<u16> { w(&format!("WinRust FTP {site}")) }

fn saved_login(site: &str) -> Option<Login> {
    use windows_sys::Win32::Security::Credentials::{CRED_TYPE_GENERIC, CREDENTIALW, CredFree, CredReadW};
    let mut c: *mut CREDENTIALW = ptr::null_mut();
    unsafe {
        if CredReadW(target(site).as_ptr(), CRED_TYPE_GENERIC, 0, &mut c) == 0 { return None; }
        let user = if (*c).UserName.is_null() { String::new() } else { wstr((*c).UserName) };
        let blob = if (*c).CredentialBlob.is_null() { vec![] } else { std::slice::from_raw_parts((*c).CredentialBlob, (*c).CredentialBlobSize as usize).to_vec() };
        CredFree(c as _);
        Some(Login { user, pass: String::from_utf8(blob).ok()?, save: false })
    }
}

fn save_login(site: &str, l: &Login) {
    use windows_sys::Win32::Security::Credentials::{CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC, CREDENTIALW, CredWriteW};
    let (mut t, mut u, mut b) = (target(site), w(&l.user), l.pass.clone().into_bytes());
    let mut c: CREDENTIALW = unsafe { std::mem::zeroed() };
    (c.Type, c.Persist, c.TargetName, c.UserName) = (CRED_TYPE_GENERIC, CRED_PERSIST_LOCAL_MACHINE, t.as_mut_ptr(), u.as_mut_ptr());
    (c.CredentialBlob, c.CredentialBlobSize) = (b.as_mut_ptr(), b.len() as u32);
    unsafe { CredWriteW(&c, 0) };
}

/// Windows' own login box.
fn ask_login(h: HWND, site: &str, wrong: bool) -> Option<Login> {
    use windows_sys::Win32::{Security::Credentials::*, System::Com::CoTaskMemFree};
    let (cap, msg) = (w(&format!("ftp://{site}")), w(t!("Имя и пароль, заданные на FTP-сервере", "The user name and password set in the FTP server", zh: "请输入对方 FTP 上设置的用户名和密码", tw: "請輸入對方 FTP 上設定的使用者名稱和密碼")));
    let mut info: CREDUI_INFOW = unsafe { std::mem::zeroed() };
    (info.cbSize, info.hwndParent, info.pszMessageText, info.pszCaptionText) = (size_of::<CREDUI_INFOW>() as u32, h, msg.as_ptr(), cap.as_ptr());
    let user = lock(&LOGINS).as_ref().and_then(|m| m.get(site)).map(|l| l.user.clone()).or_else(|| saved_login(site).map(|l| l.user)).unwrap_or_default();
    let mut start = vec![0u8; 2048];
    let mut n = start.len() as u32;
    unsafe {
        let filled = !user.is_empty() && CredPackAuthenticationBufferW(0, w(&user).as_ptr(), w("").as_ptr(), start.as_mut_ptr(), &mut n) != 0;
        let (mut package, mut out, mut size, mut save) = (0u32, ptr::null_mut(), 0u32, 0);
        let e = CredUIPromptForWindowsCredentialsW(&info, if wrong { 1326 } else { 0 }, &mut package, if filled { start.as_ptr() as _ } else { ptr::null() }, if filled { n } else { 0 }, &mut out, &mut size, &mut save, CREDUIWIN_GENERIC | CREDUIWIN_CHECKBOX);
        if e != 0 { return None; }
        let got = unpack(out as *const u8, size);
        std::slice::from_raw_parts_mut(out as *mut u8, size as usize).fill(0);
        CoTaskMemFree(out);
        got.map(|(user, pass)| Login { user, pass, save: save != 0 })
    }
}

/// Name and password out of what the login box returns.
unsafe fn unpack(b: *const u8, size: u32) -> Option<(String, String)> {
    let (mut u, mut p) = (vec![0u16; 514], vec![0u16; 514]);
    let (mut un, mut pn) = (u.len() as u32, p.len() as u32);
    let ok = unsafe { windows_sys::Win32::Security::Credentials::CredUnPackAuthenticationBufferW(0, b as _, size, u.as_mut_ptr(), &mut un, ptr::null_mut(), ptr::null_mut(), p.as_mut_ptr(), &mut pn) } != 0;
    ok.then(|| (wstr(u.as_ptr()), wstr(p.as_ptr())))
}

fn connect(site: &str) -> Res<Conn> {
    let own = lock(&LOGINS).as_ref().and_then(|m| m.get(site).cloned()).or_else(|| saved_login(site));
    let l = own.unwrap_or(Login { user: "anonymous".into(), pass: "guest".into(), save: false });
    let c = Conn::open(site, &l.user, &l.pass)?;
    if l.save { save_login(site, &l); }
    lock(&LOGINS).get_or_insert_default().insert(site.to_string(), Login { save: false, ..l });
    known(site);
    Ok(c)
}

/// Runs `f` on a connection to `site`. One kept from before may have been closed by the server meanwhile: then once more on a new one.
fn with<T>(site: &str, mut f: impl FnMut(&mut Conn) -> Res<T>) -> Res<T> {
    let kept = { let mut v = lock(&IDLE); v.iter().position(|c| c.0 == site).map(|i| v.swap_remove(i).1) };
    if let Some(mut c) = kept && c.say("NOOP").is_ok_and(|r| r.0 < 400) { return hand_back(site, f(&mut c), c); }
    let mut c = connect(site)?;
    let r = f(&mut c);
    hand_back(site, r, c)
}

fn hand_back<T>(site: &str, r: Res<T>, c: Conn) -> Res<T> {
    // after a break in the middle the next reply would belong to the wrong question
    if r.as_ref().map_or_else(|e| e.code >= 400, |_| true) {
        let mut v = lock(&IDLE);
        v.push((site.to_string(), c));
        if v.len() > 4 { v.remove(0); }
    }
    r
}

// ---------- the servers used before (shown under Network) ----------

fn sites_file() -> PathBuf { PathBuf::from(env::var_os("APPDATA").unwrap_or_default()).join(r"rust-explorer\ftp.txt") }

/// "ftp://host:port" of each, as shown.
pub fn sites() -> Vec<String> {
    if cfg!(test) { return vec![]; }
    fs::read_to_string(sites_file()).unwrap_or_default().lines().filter(|l| parse(l).is_some_and(|p| is_root(&p.0))).map(str::to_string).collect()
}

fn known(site: &str) {
    let (mut v, s) = (sites(), format!("ftp://{site}"));
    if cfg!(test) || v.contains(&s) { return; }
    v.push(s);
    let _ = fs::create_dir_all(sites_file().parent().unwrap_or(Path::new("")));
    let _ = fs::write(sites_file(), v.join("\n"));
}

/// Takes a server out of the list under Network, with its password.
pub fn forget(shown: &str) {
    use windows_sys::Win32::Security::Credentials::{CRED_TYPE_GENERIC, CredDeleteW};
    let site = shown.trim_start_matches("ftp://");
    let v: Vec<String> = sites().into_iter().filter(|s| s != shown).collect();
    let _ = fs::write(sites_file(), v.join("\n"));
    lock(&LOGINS).get_or_insert_default().remove(site);
    lock(&IDLE).retain(|c| c.0 != site);
    unsafe { CredDeleteW(target(site).as_ptr(), CRED_TYPE_GENERIC, 0) };
}

// ---------- the pane ----------

/// Address -> what is in it, or why not.
static SEEN: Mutex<Option<HashMap<String, Res<Vec<Item>>>>> = Mutex::new(None);
static ASKING: Mutex<Vec<(isize, String)>> = Mutex::new(vec![]);

pub enum News { Listed(PathBuf), Login(PathBuf), Open(PathBuf), Made(PathBuf, String), Failed(PathBuf, String) }

fn post(h: isize, n: News) {
    let raw = Box::into_raw(Box::new(n));
    unsafe { if PostMessageW(h as HWND, WM_FTP, raw as usize, 0) == 0 { drop(Box::from_raw(raw)); } }
}

fn listing(dir: &Path) -> Res<Vec<Item>> { let r = remote(dir); with(&site(dir), |c| c.list(&r)) }

/// Asks the server about the folder being opened; the answer comes as WM_FTP.
pub fn start(h: HWND, dir: &Path) {
    if !is(dir) { return; }
    let (key, dir) = ((h as isize, text(dir)), dir.to_path_buf());
    { let mut v = lock(&ASKING); if v.contains(&key) { return; } v.push(key.clone()); }
    {
        let mut m = lock(&SEEN);
        let m = m.get_or_insert_default();
        if m.len() > 300 { m.clear(); }
        if m.get(&key.1).is_some_and(|r| r.is_err()) { m.remove(&key.1); }
    }
    std::thread::spawn(move || {
        let r = listing(&dir);
        let login = r.as_ref().is_err_and(|e| e.code == 530);
        lock(&SEEN).get_or_insert_default().insert(key.1.clone(), r);
        lock(&ASKING).retain(|k| *k != key);
        post(key.0, if login { News::Login(dir) } else { News::Listed(dir) });
    });
}

pub fn rows(dir: &Path) -> Vec<Row> {
    let v = lock(&SEEN).as_ref().and_then(|m| m.get(&text(dir))).and_then(|r| r.as_ref().ok()).cloned().unwrap_or_default();
    v.into_iter().map(|i| Row { name: i.name, dir: i.dir, size: i.size, time: i.time, icon: -1, thumb: -2, hdr: false, grp: -1 }).collect()
}

fn why(dir: &Path, e: &Fail) -> String {
    let s = site(dir);
    match e.code {
        0 => tf!("{}: нет связи. Сервер FTP включён? (F5 — ещё раз)", "{} does not answer. Is its FTP server running? (F5 to try again)", zh: "连不上 {}，请确认对方的 FTP 服务已打开（按 F5 再试）", tw: "連不上 {}，請確認對方的 FTP 服務已開啟（按 F5 再試）", s),
        530 => tf!("{}: нужны имя пользователя и пароль (F5 — ещё раз)", "{} wants a user name and password (F5 to try again)", zh: "{} 需要用户名和密码（按 F5 再试）", tw: "{} 需要使用者名稱和密碼（按 F5 再試）", s),
        _ => format!("{s}: {} {}", e.code, e.text),
    }
}

/// The status line while asking, or why there is nothing.
pub fn status(dir: &Path) -> Option<String> {
    let k = text(dir);
    match lock(&SEEN).as_ref().and_then(|m| m.get(&k)) { Some(Err(e)) => return Some(why(dir, e)), Some(Ok(_)) => return None, None => {} }
    Some(tf!("Подключение к {}…", "Connecting to {}…", zh: "正在连接 {}…", tw: "正在連線 {}…", site(dir)))
}

/// WM_FTP.
pub unsafe fn arrived(h: HWND, news: News) {
    let here = |d: &Path| !ui::searching() && cur_dir() == d;
    match news {
        News::Listed(d) => if here(&d) { net::refresh(h); },
        News::Login(d) => if here(&d) {
            net::refresh(h);
            let s = site(&d);
            let wrong = lock(&LOGINS).as_ref().is_some_and(|m| m.contains_key(&s)) || saved_login(&s).is_some();
            if let Some(l) = ask_login(h, &s, wrong) {
                lock(&LOGINS).get_or_insert_default().insert(s, l);
                if here(&d) { start(h, &d); net::refresh(h); }
            }
        },
        News::Open(p) => unsafe { activate(h, p, false) },
        News::Made(d, name) => if here(&d) { net::refresh(h); rename_new(Some(name)); },
        News::Failed(d, e) => { if here(&d) { start(h, &d); } warn(h, &e); }
    }
}

/// A short change on the server, then the folder's new content.
fn change(h: HWND, dir: &Path, made: Option<String>, f: impl Fn(&mut Conn) -> Res<()> + Send + 'static) {
    let (h, dir) = (h as isize, dir.to_path_buf());
    std::thread::spawn(move || {
        let r = with(&site(&dir), f).and_then(|()| listing(&dir));
        match r {
            Ok(v) => { lock(&SEEN).get_or_insert_default().insert(text(&dir), Ok(v)); post(h, match made { Some(n) => News::Made(dir, n), None => News::Listed(dir) }); }
            Err(e) => { let t = why(&dir, &e); post(h, News::Failed(dir, t)); }
        }
    });
}

/// `name`, or "name (2).ext"… the first not in `taken`.
fn free(taken: &[Item], name: &str, dir: bool) -> String {
    let (stem, ext) = match name.rsplit_once('.') { Some((s, e)) if !dir && !s.is_empty() => (s, format!(".{e}")), _ => (name, String::new()) };
    (1..).map(|n| if n == 1 { name.to_string() } else { format!("{stem} ({n}){ext}") }).find(|n| !taken.iter().any(|i| i.name.eq_ignore_ascii_case(n))).unwrap()
}

pub fn new_folder(h: HWND, dir: &Path) {
    let have = lock(&SEEN).as_ref().and_then(|m| m.get(&text(dir))).and_then(|r| r.as_ref().ok()).cloned().unwrap_or_default();
    let name = free(&have, t!("Новая папка", "New folder", zh: "新建文件夹", tw: "新增資料夾"), true);
    let at = remote(&dir.join(&name));
    change(h, dir, Some(name), move |c| c.want(&format!("MKD {at}")).map(drop));
}

pub fn rename(h: HWND, from: &Path, new: &str) {
    let Some(dir) = from.parent() else { return };
    if !usable(new) || from.file_name().is_some_and(|n| n == new) { return; }
    let have = lock(&SEEN).as_ref().and_then(|m| m.get(&text(dir))).and_then(|r| r.as_ref().ok()).cloned().unwrap_or_default();
    // many servers would replace the other file without a word
    if have.iter().any(|i| i.name == new) { return warn(h, &tf!("Имя уже занято: {}", "The name is taken: {}", zh: "已经有同名的文件：{}", tw: "已經有同名的檔案：{}", new)); }
    let (a, b) = (remote(from), remote(&dir.join(new)));
    change(h, dir, None, move |c| { c.want(&format!("RNFR {a}"))?; c.want(&format!("RNTO {b}")).map(drop) });
}

// ---------- transfers ----------

/// Everything under `it` in `dir` (server paths), folders before their contents; links are not followed.
fn walk(c: &mut Conn, dir: &str, it: Item, rel: PathBuf, out: &mut Vec<(String, PathBuf, Item)>, p: &jobs::Progress) -> Res<()> {
    if p.cancelled() { return Err(stopped()); }
    let at = format!("{}/{}", dir.trim_end_matches('/'), it.name);
    let deeper = it.dir && !it.link && rel.components().count() < 60;
    out.push((at.clone(), rel.clone(), it));
    if deeper {
        let mut names: Vec<Item> = vec![];
        for mut i in c.list(&at)? {
            let n = i.name.clone();
            i.name = free(&names, &local_name(&n), i.dir); // "a:b" and "a?b" both become "a_b"
            names.push(i.clone());
            let r = rel.join(&i.name);
            i.name = n;
            walk(c, &at, i, r, out, p)?;
        }
    }
    Ok(())
}

/// The selected things of one server folder, as the server lists them now.
fn picked(c: &mut Conn, dir: &str, names: &[String]) -> Res<Vec<Item>> { Ok(c.list(dir)?.into_iter().filter(|i| names.contains(&i.name)).collect()) }

fn split(paths: &[PathBuf]) -> Option<(PathBuf, Vec<String>)> {
    let dir = paths.first()?.parent()?.to_path_buf();
    Some((dir, paths.iter().filter_map(|p| p.file_name().map(|n| n.to_string_lossy().into_owned())).collect()))
}

fn fetch(c: &mut Conn, dir: &str, names: &[String], to: &Path, p: &jobs::Progress) -> Res<Vec<PathBuf>> {
    let (mut all, mut tops) = (vec![], vec![]);
    for it in picked(c, dir, names)? {
        let top = jobs::free_name(to, &local_name(&it.name), it.dir);
        let rel = PathBuf::from(top.file_name().unwrap_or_default());
        tops.push(top);
        walk(c, dir, it, rel, &mut all, p)?;
    }
    let files = || all.iter().filter(|a| !a.2.dir);
    p.total_files.store(files().count() as u64, Relaxed);
    p.total_bytes.store(files().map(|a| a.2.size).sum(), Relaxed);
    for (from, rel, it) in &all {
        let dst = to.join(rel);
        if it.dir { if !it.link { fs::create_dir_all(&dst)?; } continue; }
        // under another name until it is complete
        let part = dst.with_file_name(format!("{}.part", dst.file_name().unwrap_or_default().to_string_lossy()));
        let r = c.get(from, &part, p).and_then(|()| Ok(fs::rename(&part, &dst)?));
        if let Err(e) = r { let _ = fs::remove_file(&part); return Err(Fail { code: e.code, text: if e.code == 1 { e.text } else { format!("{}: {}", it.name, e.text) } }); }
        p.files.fetch_add(1, Relaxed);
    }
    Ok(tops)
}

fn job_end<T>(r: Res<T>) -> Result<T, String> { r.map_err(|e| e.text) }

fn busy(h: HWND) -> bool {
    if jobs::busy() { warn(h, t!("Дождитесь конца текущей операции", "Wait until the current operation is finished", zh: "请等当前任务完成", tw: "請等目前工作完成")); }
    jobs::busy()
}

/// Copies from the server into the folder `to`.
pub fn download(h: HWND, paths: &[PathBuf], to: PathBuf) {
    let Some((dir, names)) = split(paths) else { return };
    if busy(h) { return; }
    let what = tf!("Загрузка с {}", "Downloading from {}", zh: "正在从 {} 下载", tw: "正在從 {} 下載", site(&dir));
    jobs::spawn(h as isize, what, move |p| {
        job_end(with(&site(&dir), |c| fetch(c, &remote(&dir), &names, &to, p)))?;
        Ok(jobs::JobProduct::None)
    });
}

/// A copy in the temp folder, opened in its program.
pub fn open(h: HWND, path: &Path) {
    let Some((dir, names)) = split(&[path.to_path_buf()]) else { return };
    if busy(h) { return; }
    static N: AtomicUsize = AtomicUsize::new(0);
    let root = env::temp_dir().join("WinRust-ftp");
    for e in fs::read_dir(&root).into_iter().flatten().flatten() {
        if e.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|a| a > Duration::from_secs(86_400)) { let _ = fs::remove_dir_all(e.path()); }
    }
    let to = root.join(format!("{}-{}", std::process::id(), N.fetch_add(1, Relaxed)));
    let hw = h as isize;
    jobs::spawn(hw, tf!("Открывается {}", "Opening {}", zh: "正在打开 {}", tw: "正在開啟 {}", names[0]), move |p| {
        fs::create_dir_all(&to).map_err(|e| e.to_string())?;
        let v = job_end(with(&site(&dir), |c| fetch(c, &remote(&dir), &names, &to, p)))?;
        if let Some(f) = v.into_iter().next() { post(hw, News::Open(f)); }
        Ok(jobs::JobProduct::None)
    });
}

/// Copies files and folders of this computer into the server folder `to`. A taken name gets " (2)", nothing is replaced.
pub fn upload(h: HWND, from: Vec<PathBuf>, to: PathBuf) {
    if from.is_empty() { return; }
    if from.iter().any(|p| is(p)) { return warn(h, t!("Между серверами FTP копировать нельзя: сначала на компьютер", "Copy to this computer first: not from server to server", zh: "FTP 之间不能直接复制，请先复制到本机", tw: "FTP 之間不能直接複製，請先複製到本機")); }
    if busy(h) { return; }
    let what = tf!("Отправка на {}", "Uploading to {}", zh: "正在上传到 {}", tw: "正在上傳到 {}", site(&to));
    jobs::spawn(h as isize, what, move |p| {
        let mut all = vec![];
        let r = with(&site(&to), |c| {
            all.clear();
            let (base, mut have) = (remote(&to), c.list(&remote(&to))?);
            for f in &from {
                let (name, dir) = (f.file_name().unwrap_or_default().to_string_lossy().into_owned(), f.is_dir());
                let name = free(&have, &name, dir);
                have.push(Item { name: name.clone(), dir, link: false, size: 0, time: 0 });
                jobs::walk(f, PathBuf::from(name), &mut all)?;
            }
            p.total_files.store(all.iter().filter(|a| a.2.is_some()).count() as u64, Relaxed);
            p.total_bytes.store(all.iter().filter_map(|a| a.2).sum(), Relaxed);
            for (src, rel, size) in &all {
                let at = format!("{}/{}", base.trim_end_matches('/'), rel.to_string_lossy().replace('\\', "/"));
                if size.is_none() { c.want(&format!("MKD {at}"))?; continue; }
                if let Err(e) = c.put(src, &at, p) {
                    // half a file is worse than none; the broken connection cannot be asked any more
                    let _ = connect(&site(&to)).and_then(|mut n| n.want(&format!("DELE {at}")));
                    return Err(Fail { code: e.code, text: if e.code == 1 { e.text } else { format!("{}: {}", src.display(), e.text) } });
                }
                p.files.fetch_add(1, Relaxed);
            }
            Ok(())
        });
        job_end(r)?;
        Ok(jobs::JobProduct::None)
    });
}

/// Deletes on the server, after asking: there is no Recycle Bin.
pub fn delete(h: HWND, paths: &[PathBuf]) {
    let Some((dir, names)) = split(paths) else { return };
    if busy(h) { return; }
    let what = if names.len() == 1 { names[0].clone() } else { tf!("{} объектов", "{} items", zh: "{} 个项目", tw: "{} 個項目", names.len()) };
    let q = tf!("Удалить с сервера навсегда: {}?\nКорзины там нет.", "Delete {} from the server for good?\nIt has no Recycle Bin.", zh: "从 FTP 上永久删除 {}？\n那边没有回收站，删了找不回来。", tw: "從 FTP 上永久刪除 {}？\n那邊沒有資源回收筒，刪了找不回來。", what);
    if unsafe { MessageBoxW(h, w(&q).as_ptr(), w("WinRust Commander").as_ptr(), MB_OKCANCEL | MB_ICONWARNING | MB_DEFBUTTON2) } != IDOK { return; }
    jobs::spawn(h as isize, t!("Удаление", "Deleting", zh: "正在删除", tw: "正在刪除").into(), move |p| {
        job_end(with(&site(&dir), |c| {
            let (at, mut all) = (remote(&dir), vec![]);
            for it in picked(c, &at, &names)? { let rel = PathBuf::from("x"); walk(c, &at, it, rel, &mut all, p)?; }
            for (path, _, it) in all.iter().rev() {
                if p.cancelled() { return Err(stopped()); }
                c.want(&format!("{} {path}", if it.dir && !it.link { "RMD" } else { "DELE" }))?;
            }
            Ok(())
        }))?;
        Ok(jobs::JobProduct::None)
    });
}

// ---------- clipboard, keys, menus ----------

/// What Ctrl+C took here, and the clipboard's number then: good as long as nothing else was copied.
static CLIP: Mutex<(u32, Vec<PathBuf>)> = Mutex::new((0, vec![]));

fn clip_number() -> u32 { unsafe { windows_sys::Win32::System::DataExchange::GetClipboardSequenceNumber() } }

pub fn copy(h: HWND, paths: &[PathBuf]) {
    let t: Vec<String> = paths.iter().map(|p| text(p)).collect();
    let _ = sh::clip_text(h, &t.join("\r\n"));
    *lock(&CLIP) = (clip_number(), paths.to_vec());
}

pub fn clip() -> Option<Vec<PathBuf>> { let c = lock(&CLIP); (c.0 == clip_number() && !c.1.is_empty()).then(|| c.1.clone()) }

/// Ctrl+V: files of this computer into a server folder, or server files into a folder. false = nothing to do with FTP.
pub fn paste(h: HWND, dir: &Path) -> bool {
    if is(dir) { upload(h, clip().or_else(|| sh::clip_get().map(|c| c.0)).unwrap_or_default(), dir.to_path_buf()); return true; }
    let Some(v) = clip() else { return false };
    download(h, &v, dir.to_path_buf());
    true
}

fn edit_name() { let (list, ..) = selected(); let i = put(list, LVM_GETNEXTITEM, usize::MAX, LVNI_SELECTED as isize); if i >= 0 { unsafe { SetFocus(list) }; put(list, LVM_EDITLABELW, i as usize, 0); } }

/// The toolbar's cut, copy, paste, rename, delete.
pub fn command(h: HWND, id: usize, dir: &Path, paths: &[PathBuf]) {
    match id { 10 | 11 if !paths.is_empty() => copy(h, paths), 12 => _ = paste(h, dir), 13 => edit_name(), 14 if !paths.is_empty() => delete(h, paths), _ => {} }
}

/// Keys that mean files. false = the key works as everywhere.
pub fn key(h: HWND, vk: u32, ctrl: bool, shift: bool, dir: &Path, paths: &[PathBuf]) -> bool {
    match vk {
        0x2E => if !paths.is_empty() { delete(h, paths) },
        0x44 if ctrl => if !paths.is_empty() { delete(h, paths) },
        0x43 | 0x58 | 0x2D if ctrl => if !paths.is_empty() { copy(h, paths) },
        0x56 if ctrl => _ = paste(h, dir),
        0x2D if shift => _ = paste(h, dir),
        0x4E if ctrl && shift => new_folder(h, dir),
        0x71 => edit_name(),
        0x20 => {} // Peek reads files of this computer
        _ => return false,
    }
    true
}

pub fn menu(h: HWND, dir: &Path, paths: &[PathBuf], at: Option<POINT>) {
    let other = dual::other_folder(h);
    let id = unsafe {
        let m = CreatePopupMenu();
        if paths.is_empty() {
            menu::item(m, 7, "\u{E72C}", t!("Обновить", "Refresh", zh: "刷新", tw: "重新整理"), false);
            menu::item(m, 8, "\u{E77F}", t!("Вставить", "Paste", zh: "粘贴", tw: "貼上"), false);
            menu::item(m, 9, "\u{E8F4}", t!("Новая папка", "New folder", zh: "新建文件夹", tw: "新增資料夾"), false);
            if is_root(dir) { menu::sep(m); menu::item(m, 10, "\u{E74D}", t!("Забыть этот сервер и пароль", "Forget this server and its password", zh: "忘记此 FTP（连同密码）", tw: "忘記此 FTP（連同密碼）"), false); }
        } else {
            if paths.len() == 1 { menu::item(m, 1, "\u{E8E5}", t!("Открыть", "Open", zh: "打开", tw: "開啟"), false); }
            menu::item(m, 2, "\u{E8C8}", t!("Копировать", "Copy", zh: "复制", tw: "複製"), false);
            if let Some(d) = &other { menu::item(m, 3, "\u{E896}", &tf!("Копировать в {}", "Copy to {}", zh: "复制到 {}", tw: "複製到 {}", d.display()), false); }
            menu::item(m, 4, "\u{E896}", t!("Скачать в «Загрузки»", "Download to Downloads", zh: "下载到「下载」文件夹", tw: "下載到「下載」資料夾"), false);
            menu::sep(m);
            if paths.len() == 1 { menu::item(m, 5, "\u{E8AC}", t!("Переименовать", "Rename", zh: "重命名", tw: "重新命名"), false); }
            menu::item(m, 6, "\u{E74D}", t!("Удалить", "Delete", zh: "删除", tw: "刪除"), false);
        }
        menu::track_at(h, m, at)
    };
    match id {
        1 => { let d = ST.with_borrow(|st| st.rows.iter().any(|r| r.dir && st.dir.join(&r.name) == paths[0])); unsafe { activate(h, paths[0].clone(), d) } }
        2 => copy(h, paths),
        3 => if let Some(d) = other { download(h, paths, d) },
        4 => if let Some(d) = sh::known_dir(&windows::Win32::UI::Shell::FOLDERID_Downloads) { download(h, paths, d) },
        5 => edit_name(),
        6 => delete(h, paths),
        7 => reload(h),
        8 => _ = paste(h, dir),
        9 => new_folder(h, dir),
        10 => { forget(&text(dir)); load(h, net::root()); }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typed_addresses() {
        let (p, l) = parse("ftp://192.168.1.20:2121").unwrap();
        assert_eq!((text(&p).as_str(), remote(&p).as_str(), l), ("ftp://192.168.1.20:2121", "/", None));
        assert!(is(&p) && is_root(&p) && !is(Path::new(r"C:\ftp")));
        let (p, l) = parse(" FTP://me:p%40ss@NAS:21/a%20b/../照片/ ").unwrap();
        assert_eq!((text(&p).as_str(), l), ("ftp://nas/a b/照片", Some(("me".into(), "p@ss".into()))), "no password, no climbing in the address");
        assert_eq!(text(&p.join("x.jpg")), "ftp://nas/a b/照片/x.jpg");
        assert_eq!(remote(&p.join("x.jpg")), "/a b/照片/x.jpg");
        for bad in ["ftp://", "ftp://:21", "ftp://h:99999", "http://h", r"C:\x", "ft"] { assert!(parse(bad).is_none(), "{bad}"); }
    }

    #[test]
    fn listing_lines() {
        let i = mlsd_line("Type=file;Size=12;Modify=20261223101500.123;Perm=r; a b.txt").unwrap();
        assert_eq!((i.name.as_str(), i.dir, i.size), ("a b.txt", false, 12));
        assert_eq!(i.time, 116_444_736_000_000_000 + 1_798_020_900 * 10_000_000);
        assert!(mlsd_line("type=cdir; .").is_none());
        assert!(mlsd_line("type=dir;modify=20260101000000; DCIM").unwrap().dir);
        let now = filetime(2026, 1, 10, 0);
        let year = |t: u64| 1601 + (t / 10_000_000 / 86_400) as i64 * 400 / 146_097;
        let i = list_line("drwxrwx---   2 owner group     4096 Dec 23 10:15  two  words", now).unwrap();
        assert_eq!((i.name.as_str(), i.dir, year(i.time)), (" two  words", true, 2025), "a December line read in January is last year's");
        assert_eq!(list_line("-rw-r--r-- 1 u 77 Jul 04 2019 x.pdf", now).map(|i| (i.name, i.size, year(i.time))), Some(("x.pdf".into(), 77, 2019)));
        assert_eq!(list_line("lrwxrwxrwx 1 u g 7 Jan 01 2020 sd -> /mnt/sd", now).map(|i| (i.name, i.link)), Some(("sd".into(), true)));
        assert_eq!(list_line("12-23-25  10:15PM       <DIR>          My Dir", now).map(|i| (i.name, i.dir)), Some(("My Dir".into(), true)));
        assert!(list_line("total 12", now).is_none());
    }

    #[test]
    fn a_login_survives_the_box_and_the_credential_manager() {
        use windows_sys::Win32::Security::Credentials::{CRED_TYPE_GENERIC, CredDeleteW, CredPackAuthenticationBufferW};
        let mut b = vec![0u8; 2048];
        let mut n = b.len() as u32;
        assert_ne!(unsafe { CredPackAuthenticationBufferW(0, w("ftp").as_ptr(), w("p@ss 密码").as_ptr(), b.as_mut_ptr(), &mut n) }, 0);
        let (user, pass) = unsafe { unpack(b.as_ptr(), n) }.unwrap();
        assert_eq!((user.as_str(), pass.as_str()), ("ftp", "p@ss 密码"));
        let site = format!("test-{}.invalid", std::process::id());
        save_login(&site, &Login { user, pass, save: true });
        let l = saved_login(&site);
        unsafe { CredDeleteW(target(&site).as_ptr(), CRED_TYPE_GENERIC, 0) };
        assert_eq!(l.map(|l| (l.user, l.pass)), Some(("ftp".into(), "p@ss 密码".into())));
        assert!(saved_login(&site).is_none());
    }

    #[test]
    fn names_from_a_server_stay_in_their_folder() {
        for bad in ["..", ".", "", "a/b", r"..\x", "C:x", "a\r\nDELE b"] { assert!(!usable(bad), "{bad:?}"); }
        assert_eq!(local_name("a:b?.txt"), "a_b_.txt");
        assert_eq!((local_name("con.txt"), local_name("end. ").as_str()), ("_con.txt".into(), "end._"));
    }
}
