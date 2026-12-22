//! Tasks are the lines of the notes that start with ☐ or ☑; "⏰2026-12-23 09:00" in such a line is its reminder. No list
//! of their own: the phone, a browser and any editor show and change the same text.
//! Nothing waits for the next reminder but one entry of the Windows Task Scheduler, which starts `--remind` at that minute.

use crate::{html, model::*, store, tidy, w};
use std::{collections::{HashMap, HashSet}, fs, io, path::{Path, PathBuf}, ptr, sync::Mutex};

/// Minutes since 1970 on the clock on the wall.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub struct Due(pub i64);

const DAY: i64 = 1440;

impl Due {
    pub fn new(y: i64, m: i64, d: i64, h: i64, min: i64) -> Option<Due> {
        if !(1970..=9999).contains(&y) || !(1..=12).contains(&m) || !(0..24).contains(&h) || !(0..60).contains(&min) { return None; }
        let (a, b) = if m > 2 { (y, m - 3) } else { (y - 1, m + 9) }; // days from civil: years start in March
        let days = a * 365 + a / 4 - a / 100 + a / 400 + (b * 153 + 2) / 5 + d - 1 - 719_468;
        let v = Due(days * DAY + h * 60 + min);
        (d >= 1 && v.ymd() == (y, m, d)).then_some(v)
    }
    pub fn ymd(self) -> (i64, i64, i64) {
        let z = self.0.div_euclid(DAY) + 719_468;
        let e = z.div_euclid(146_097);
        let doe = z - e * 146_097;
        let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let m = if mp < 10 { mp + 3 } else { mp - 9 };
        (yoe + e * 400 + (m <= 2) as i64, m, doy - (153 * mp + 2) / 5 + 1)
    }
    pub fn hm(self) -> (i64, i64) { let t = self.0.rem_euclid(DAY); (t / 60, t % 60) }
    pub fn now() -> Due {
        let mut t = unsafe { std::mem::zeroed() };
        unsafe { windows_sys::Win32::System::SystemInformation::GetLocalTime(&mut t) };
        Due::new(t.wYear as i64, t.wMonth as i64, t.wDay as i64, t.wHour as i64, t.wMinute as i64).unwrap_or(Due(0))
    }
    /// "2026-12-23T09:00", as the phone's own picker says it.
    pub fn parse(s: &str) -> Option<Due> { read_mark(&format!("⏰{}", s.replacen('T', " ", 1))).map(|x| x.0) }
    /// `days` after this day, at that hour.
    pub fn at(self, days: i64, hour: i64) -> Due { Due((self.0.div_euclid(DAY) + days) * DAY + hour * 60) }
    /// 0 = Monday.
    pub fn weekday(self) -> i64 { (self.0.div_euclid(DAY) + 3).rem_euclid(7) }
    pub fn mark(self) -> String { let ((y, m, d), (h, n)) = (self.ymd(), self.hm()); format!("⏰{y:04}-{m:02}-{d:02} {h:02}:{n:02}") }
    pub fn short(self) -> String {
        let now = Due::now();
        let ((y, m, d), (h, n)) = (self.ymd(), self.hm());
        match self.0.div_euclid(DAY) - now.0.div_euclid(DAY) {
            0 => format!("{} {h:02}:{n:02}", t!("сегодня", "today", zh: "今天", tw: "今天")),
            1 => format!("{} {h:02}:{n:02}", t!("завтра", "tomorrow", zh: "明天", tw: "明天")),
            _ if y == now.ymd().0 => format!("{m}-{d} {h:02}:{n:02}"),
            _ => format!("{y}-{m}-{d} {h:02}:{n:02}"),
        }
    }
}

/// "⏰2026-12-23 09:00", as strict as a person is not: the year and the time may be missing (this year, 9:00).
fn read_mark(s: &str) -> Option<(Due, &str)> {
    let mut r = s.strip_prefix('⏰')?;
    r = r.strip_prefix('\u{FE0F}').unwrap_or(r).trim_start_matches(' ');
    fn num(s: &str, max: usize) -> Option<(i64, &str)> { let n = s.bytes().take_while(u8::is_ascii_digit).count(); if n == 0 || n > max { None } else { Some((s[..n].parse().ok()?, &s[n..])) } }
    let sep = |s: &'static str| move |r: &str| r.chars().next().filter(|&c| s.contains(c)).map(char::len_utf8);
    let date = sep("-/.");
    let (a, r1) = num(r, 4)?;
    let (b, r2) = num(&r1[date(r1)?..], 2)?;
    let third = date(r2).and_then(|n| num(&r2[n..], 2));
    let (y, m, d, r) = match third { Some((c, r3)) => (a, b, c, r3), None => (Due::now().ymd().0, a, b, r2) };
    let t = r.trim_start_matches(' ');
    let time = num(t, 2).and_then(|(h, x)| { let n = sep(":：")(x)?; let (mi, x) = num(&x[n..], 2)?; Some((h, mi, x)) }).filter(|x| x.0 < 24 && x.1 < 60);
    let (h, mi, rest) = time.unwrap_or((9, 0, r));
    Some((Due::new(y, m, d, h, mi)?, rest))
}

/// The part of `s` from its ⏰ that belongs to the mark.
pub fn mark_len(s: &str) -> &str { read_mark(s).map_or(&s[..s.chars().next().map_or(0, char::len_utf8)], |(_, r)| &s[..s.len() - r.len()]) }

#[derive(Clone, PartialEq, Debug)]
pub struct Task { pub path: PathBuf, pub k: usize, pub done: bool, pub text: String, pub due: Option<Due> } // k: which of the note's tasks

/// (done, words, reminder) of a line; None: not a task.
pub fn parse(line: &str) -> Option<(bool, String, Option<Due>)> {
    let done = match line.chars().next()? { '☐' => false, '☑' => true, _ => return None };
    let t = &line[3..];
    let Some(i) = t.rfind('⏰') else { return Some((done, t.trim().into(), None)) };
    let m = mark_len(&t[i..]);
    let due = read_mark(m).map(|x| x.0);
    let words = if due.is_some() { format!("{} {}", t[..i].trim(), t[i + m.len()..].trim()) } else { t.into() };
    Some((done, words.trim().into(), due))
}

pub fn find(n: &Note, path: &Path) -> Vec<Task> {
    n.blocks.iter().filter_map(|b| if let Block::Para(p) = b { parse(&p.text()) } else { None }).enumerate()
        .map(|(k, (done, text, due))| Task { path: path.into(), k, done, text, due }).collect()
}

fn elsewhere() -> Vec<PathBuf> { fs::read_to_string(store::config("elsewhere.txt")).unwrap_or_default().lines().map(PathBuf::from).filter(|p| p.is_file()).collect() }

/// A note with tasks outside of the notes folder: its reminders count too.
pub fn remember(p: &Path) {
    if p.parent() == Some(&store::dir()) { return; }
    let mut v = elsewhere();
    if v.iter().any(|x| x == p) { return; }
    v.push(p.into());
    let _ = fs::write(store::config("elsewhere.txt"), v.iter().map(|p| p.to_string_lossy() + "\n").collect::<String>());
}

/// The words of a note's file without its pictures, which are most of it.
fn light(s: &str) -> String {
    let (mut o, mut r) = (String::new(), s);
    while let Some(i) = r.find("src=\"data:") { o.push_str(&r[..i]); r = r[i + 5..].split_once('"').map_or("", |x| x.1); }
    o + r
}

pub type Cache = HashMap<PathBuf, (u64, Vec<Task>)>;

/// All tasks of all notes; files that did not change since the last time are not read again.
pub fn all(cache: &mut Cache) -> Vec<Task> {
    let mut v = vec![];
    let mut keep = HashSet::new();
    for p in store::list(&store::dir()).into_iter().map(|m| m.path).chain(elsewhere()) {
        let ver = store::version(&p);
        let e = cache.entry(p.clone()).or_default();
        if e.0 != ver || ver == 0 {
            let s = fs::read_to_string(&p).unwrap_or_default();
            *e = (ver, if s.contains(['☐', '☑']) { find(&html::read(&light(&s), html::From::Note, &|_| None), &p) } else { vec![] });
        }
        if keep.insert(p) { v.extend(e.1.iter().cloned()); }
    }
    cache.retain(|p, _| keep.contains(p));
    v
}

/// Open ones by their time, then those without, the done last.
pub fn sort(v: &mut [Task]) { v.sort_by_key(|t| (t.done, t.due.is_none(), t.due.map_or(0, |d| if t.done { -d.0 } else { d.0 }))); }

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Op { Done(bool), Due(Option<Due>), Drop }

pub fn change(n: &mut Note, k: usize, text: &str, op: Op) -> bool {
    let at: Vec<(usize, String)> = n.blocks.iter().enumerate().filter_map(|(i, b)| if let Block::Para(p) = b { parse(&p.text()).map(|x| (i, x.1)) } else { None }).collect();
    // the note may have changed since: the same words elsewhere, or not at all
    let Some(i) = at.get(k).filter(|x| x.1 == text).or_else(|| at.iter().find(|x| x.1 == text)).map(|x| x.0) else { return false };
    let Block::Para(p) = &mut n.blocks[i] else { return false };
    match op {
        Op::Drop => { n.blocks.remove(i); }
        Op::Done(on) => { let c = if on { "☑" } else { "☐" }; let f = p.runs[0].fmt.clone(); tidy::cut(p, 1); if let Some(r) = p.runs.first_mut().filter(|r| r.img.is_none()) { r.text.insert_str(0, c); } else { p.runs.insert(0, Run { text: c.into(), fmt: f, img: None }); } }
        Op::Due(d) => {
            let t = p.text();
            if let Some(i) = t.rfind('⏰') {
                let from = t[..i].trim_end_matches(' ').len();
                let to = i + mark_len(&t[i..]).len();
                let mut at = 0;
                for r in &mut p.runs {
                    let (a, len) = (at, r.text.len());
                    at += len;
                    let (x, y) = (from.clamp(a, at) - a, to.clamp(a, at) - a);
                    r.text.replace_range(x..y, "");
                }
                p.runs.retain(|r| r.img.is_some() || !r.text.is_empty());
            }
            if let Some(d) = d { let f = p.runs.last().map(|r| Fmt { link: None, ..r.fmt.clone() }).unwrap_or_default(); p.push(&format!(" {}", d.mark()), &f); }
        }
    }
    true
}

/// The change made in the file.
pub fn edit(t: &Task, op: Op) -> io::Result<()> {
    let (mut n, ver) = store::load(&t.path)?;
    if !change(&mut n, t.k, &t.text, op) { return Err(io::Error::other(t!("задача не найдена", "the task is not there", zh: "找不到这条任务，可能刚被改过", tw: "找不到這條任務，可能剛被改過"))); }
    store::save(&n, &store::dir(), Some(&t.path), ver).map(|_| ())
}

/// The note that takes tasks made outside of a note.
pub fn inbox() -> PathBuf { store::dir().join(format!("{}{}", inbox_name(), store::EXT)) }
fn inbox_name() -> &'static str { t!("Задачи", "Tasks", zh: "待办", tw: "待辦") }
pub fn line(text: &str, due: Option<Due>) -> Para {
    let mut p = Para::default();
    p.push(&format!("☐ {}{}", text.split_whitespace().collect::<Vec<_>>().join(" "), due.map(|d| format!(" {}", d.mark())).unwrap_or_default()), &Fmt::default());
    p
}
pub fn add(text: &str, due: Option<Due>) -> io::Result<()> {
    let p = inbox();
    let (mut n, ver) = if p.exists() { store::load(&p)? } else {
        let mut t = Para::default();
        t.push(inbox_name(), &Fmt { b: true, size: HEAD, ..Default::default() });
        (Note { blocks: vec![Block::Para(t)] }, 0)
    };
    while n.blocks.len() > 1 && matches!(n.blocks.last(), Some(Block::Para(p)) if p.runs.is_empty()) { n.blocks.pop(); }
    n.blocks.push(Block::Para(line(text, due)));
    store::save(&n, &store::dir(), p.exists().then_some(&p), ver).map(|_| ())
}

/// The change made where the note is open, if it is: the notes window (`ask`), else in the file. For the other processes.
pub fn act(t: &Task, op: Op) -> io::Result<()> { if ask(&message(t, op)) { Ok(()) } else { edit(t, op) } }

fn message(t: &Task, op: Op) -> String {
    let o = match op { Op::Done(x) => format!("x{}", x as u8), Op::Due(d) => format!("r{}", d.map_or(String::new(), |d| d.0.to_string())), Op::Drop => "d".into() };
    format!("t{}\t{o}\t{}\t{}", t.k, t.path.display(), t.text)
}
pub fn unpack(s: &str) -> Option<(Task, Op)> {
    let v: Vec<&str> = s.splitn(4, '\t').collect();
    let [k, o, p, text] = v[..] else { return None };
    let op = match o { "x0" => Op::Done(false), "x1" => Op::Done(true), "d" => Op::Drop, "r" => Op::Due(None), _ => Op::Due(Some(Due(o.strip_prefix('r')?.parse().ok()?))) };
    Some((Task { path: p.into(), k: k.parse().ok()?, done: false, text: text.into(), due: None }, op))
}
fn ask(m: &str) -> bool {
    use windows_sys::Win32::{System::DataExchange::COPYDATASTRUCT, UI::WindowsAndMessaging::{FindWindowW, SMTO_ABORTIFHUNG, SendMessageTimeoutW, WM_COPYDATA}};
    unsafe {
        let h = FindWindowW(w(crate::win::CLASS).as_ptr(), ptr::null());
        if h.is_null() { return false; }
        let d = w(m);
        let c = COPYDATASTRUCT { dwData: 1, cbData: d.len() as u32 * 2, lpData: d.as_ptr() as _ };
        let mut r = 0;
        SendMessageTimeoutW(h, WM_COPYDATA, 0, &raw const c as isize, SMTO_ABORTIFHUNG, 5000, &mut r);
        r == 2
    }
}

// --- reminders ---

fn shown_file() -> PathBuf { store::config("reminded.txt") }
fn id(t: &Task) -> String { format!("{}\t{}", t.due.map_or(0, |d| d.0), t.text) }
fn shown() -> HashSet<String> { fs::read_to_string(shown_file()).unwrap_or_default().lines().map(str::to_string).collect() }

/// Reminders whose time has come and that were not shown yet.
pub fn due_now() -> Vec<Task> {
    let (now, seen) = (Due::now(), shown());
    let mut v = all(&mut Cache::new());
    v.retain(|t| !t.done && t.due.is_some_and(|d| d <= now) && !seen.contains(&id(t)));
    v.sort_by_key(|t| t.due);
    v
}
pub fn mark_shown(v: &[Task]) {
    let there: HashSet<String> = all(&mut Cache::new()).iter().map(id).collect();
    let mut s: Vec<String> = shown().into_iter().filter(|x| there.contains(x)).collect();
    s.extend(v.iter().map(id));
    let _ = fs::write(shown_file(), s.join("\n"));
}

/// Sets the scheduler to the next reminder, or takes its entry away when there is none.
pub fn schedule() -> io::Result<()> {
    static SEEN: Mutex<Option<Cache>> = Mutex::new(None);
    let mut seen_files = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    let (now, seen) = (Due::now(), shown());
    let next = all(seen_files.get_or_insert_default()).iter().filter(|t| !t.done && !seen.contains(&id(t))).filter_map(|t| t.due).min().map(|d| d.max(Due(now.0 + 1)));
    let file = store::config("next.txt");
    let exe = std::env::current_exe()?;
    let was = fs::read_to_string(&file).unwrap_or_default();
    let new = next.map(|d| format!("{}\n{}", d.0, exe.display())).unwrap_or_default();
    if was == new { return Ok(()); }
    if std::env::var_os("WINRUST_NOTES_DIR").is_none() { // a test leaves the scheduler alone
        match next {
            Some(d) => {
                let x = store::config("task.xml");
                fs::write(&x, xml(d, &exe).encode_utf16().fold(vec![0xFF, 0xFE], |mut v, c| { v.extend(c.to_le_bytes()); v }))?;
                let r = schtasks(&["/Create", "/F", "/TN", NAME, "/XML", &x.to_string_lossy()]);
                let _ = fs::remove_file(&x);
                r?;
            }
            None => { let _ = schtasks(&["/Delete", "/F", "/TN", NAME]); }
        }
    }
    if new.is_empty() { let _ = fs::remove_file(&file); Ok(()) } else { fs::write(&file, new) }
}

const NAME: &str = "WinRust Notes reminder";

/// Runs also on battery, and as soon as possible when the computer was off at that minute.
fn xml(d: Due, exe: &Path) -> String {
    let ((y, m, day), (h, n)) = (d.ymd(), d.hm());
    format!("<?xml version=\"1.0\" encoding=\"UTF-16\"?><Task version=\"1.2\" xmlns=\"http://schemas.microsoft.com/windows/2004/02/mit/task\"><Triggers><TimeTrigger><StartBoundary>{y:04}-{m:02}-{day:02}T{h:02}:{n:02}:00</StartBoundary></TimeTrigger></Triggers><Principals><Principal><LogonType>InteractiveToken</LogonType><RunLevel>LeastPrivilege</RunLevel></Principal></Principals><Settings><MultipleInstancesPolicy>Parallel</MultipleInstancesPolicy><DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries><StopIfGoingOnBatteries>false</StopIfGoingOnBatteries><StartWhenAvailable>true</StartWhenAvailable><ExecutionTimeLimit>PT0S</ExecutionTimeLimit><Priority>5</Priority></Settings><Actions><Exec><Command>{}</Command><Arguments>--remind</Arguments></Exec></Actions></Task>", html::esc(&exe.to_string_lossy()))
}

fn schtasks(a: &[&str]) -> io::Result<()> {
    use std::os::windows::process::CommandExt;
    let exe = PathBuf::from(std::env::var_os("SystemRoot").unwrap_or_default()).join(r"System32\schtasks.exe");
    let o = std::process::Command::new(exe).args(a).creation_flags(0x0800_0000).output()?; // no console window
    if o.status.success() { Ok(()) } else { Err(io::Error::other(format!("schtasks {}", o.status))) }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn due(s: &str) -> Due { read_mark(&format!("⏰{s}")).unwrap().0 }

    #[test]
    fn dates() {
        assert_eq!(Due::new(1970, 1, 1, 0, 0), Some(Due(0)));
        assert_eq!(Due::new(2026, 12, 23, 9, 5).unwrap().mark(), "⏰2026-12-23 09:05");
        assert_eq!(Due::new(2028, 2, 29, 0, 0).unwrap().at(1, 9).mark(), "⏰2028-03-01 09:00");
        assert_eq!((Due::new(2027, 2, 29, 0, 0), Due::new(2026, 12, 31, 23, 59).map(|d| Due(d.0 + 1).ymd())), (None, Some((2027, 1, 1))));
        assert_eq!(Due::new(2026, 12, 22, 0, 0).unwrap().weekday(), 1); // a Tuesday
        assert_eq!(due("2026-1-2"), due(" 2026/01/02 09:00"));
        assert_eq!(due("12-23 8:30").hm(), (8, 30));
        assert!(read_mark("⏰99-99").is_none());
    }

    #[test]
    fn lines_are_tasks() {
        assert_eq!(parse("☐ 买灯 ⏰2026-12-23 09:00 两个"), Some((false, "买灯 两个".into(), Some(due("2026-12-23 09:00")))));
        assert_eq!(parse("☑ x ⏰ 明天"), Some((true, "x ⏰ 明天".into(), None)));
        assert_eq!(parse("买灯"), None);
        assert_eq!(unpack(&message(&Task { path: "C:\\a b".into(), k: 3, done: false, text: "x\ty".into(), due: None }, Op::Due(Some(Due(5))))[1..]).map(|x| (x.0.k, x.0.text, x.1)), Some((3, "x\ty".into(), Op::Due(Some(Due(5))))));
    }

    #[test]
    fn a_change_keeps_the_rest_of_the_line() {
        let src = "<h2>T</h2><p>☐ <b>买</b>灯 ⏰2026-12-23 09:00</p><p>☐ b</p><p>☑ b</p>";
        let go = |k, t: &str, op| { let mut n = html::read(src, html::From::Note, &|_| None); let ok = change(&mut n, k, t, op); (ok, html::body(&n, false)) };
        assert_eq!(go(0, "买灯", Op::Done(true)).1, src.replacen('☐', "☑", 1));
        assert_eq!(go(0, "买灯", Op::Due(None)).1, src.replace(" ⏰2026-12-23 09:00", ""));
        assert_eq!(go(0, "买灯", Op::Due(Some(due("2027-1-1 8:00")))).1, src.replace("2026-12-23 09:00", "2027-01-01 08:00"));
        assert_eq!(go(2, "b", Op::Drop).1, src.replace("<p>☑ b</p>", ""));
        assert!(go(7, "买灯", Op::Drop).0); // moved
        assert!(!go(0, "别的", Op::Drop).0);
        assert_eq!(light("a<img src=\"data:image/png;base64,xx\" w>b"), "a<img  w>b");
    }

    /// The Task Scheduler takes our entry and starts it in its minute. Waits up to two: cargo test -p winrust-notes scheduler -- --ignored
    #[test]
    #[ignore]
    fn scheduler() {
        let (name, x) = ("WinRust Notes test", std::env::temp_dir().join("winrust-notes-test.xml"));
        let exe = Path::new(r"C:\Windows\System32\whoami.exe"); // fails on `--remind` with 1 and does nothing else
        fs::write(&x, xml(Due(Due::now().0 + 1), exe).encode_utf16().fold(vec![0xFF, 0xFE], |mut v, c| { v.extend(c.to_le_bytes()); v })).unwrap();
        let made = schtasks(&["/Create", "/F", "/TN", name, "/XML", &x.to_string_lossy()]);
        let _ = fs::remove_file(&x);
        made.unwrap();
        let ran = (0..70).any(|_| {
            std::thread::sleep(std::time::Duration::from_secs(1));
            let o = std::process::Command::new("powershell").args(["-NoProfile", "-Command", "(Get-ScheduledTaskInfo -TaskName 'WinRust Notes test').LastTaskResult"]).output().unwrap();
            String::from_utf8_lossy(&o.stdout).trim() == "1"
        });
        schtasks(&["/Delete", "/F", "/TN", name]).unwrap();
        assert!(ran);
    }
}
