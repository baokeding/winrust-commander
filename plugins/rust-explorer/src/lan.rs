//! What is on the local network, asked directly: every address of the subnet gets a knock on the file-sharing port and a
//! NetBIOS and an mDNS name question, all at once from one thread. About a second, where the shell's Network folder takes
//! up to half a minute and leaves out whatever does not announce itself. Nothing here touches the window.

use std::{collections::HashMap, net::{Ipv4Addr, UdpSocket}, ptr, time::{Duration, Instant}};
use windows_sys::Win32::{NetworkManagement::IpHelper::*, Networking::WinSock::*};

pub const ME: u8 = 0;
pub const SHARE: u8 = 1; // answers on the file-sharing port
pub const PC: u8 = 2;
pub const PRINTER: u8 = 3;
pub const ROUTER: u8 = 4;
pub const OTHER: u8 = 5;

#[derive(Clone, Debug, PartialEq)]
pub struct Host { pub ip: Ipv4Addr, pub mac: u64, pub name: String, pub kind: u8, pub up: bool, pub seen: u64 } // seen: Unix seconds

struct Net { own: Ipv4Addr, prefix: u8, gates: Vec<Ipv4Addr> }

fn v4(a: *const SOCKADDR) -> Option<Ipv4Addr> {
    unsafe { (!a.is_null() && (*a).sa_family == AF_INET).then(|| Ipv4Addr::from(u32::from_be((*(a as *const SOCKADDR_IN)).sin_addr.S_un.S_addr))) }
}

/// The adapters that lead somewhere: up, with a gateway and a real address (no VPN, no virtual switches).
fn nets() -> Vec<Net> {
    let mut buf = vec![0u64; 8 * 1024];
    let mut n = (buf.len() * 8) as u32;
    let flags = GAA_FLAG_INCLUDE_GATEWAYS | GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST | GAA_FLAG_SKIP_DNS_SERVER;
    let mut r = unsafe { GetAdaptersAddresses(AF_INET as u32, flags, ptr::null(), buf.as_mut_ptr() as _, &mut n) };
    if r == 111 { // ERROR_BUFFER_OVERFLOW
        buf.resize(n as usize / 8 + 1, 0);
        r = unsafe { GetAdaptersAddresses(AF_INET as u32, flags, ptr::null(), buf.as_mut_ptr() as _, &mut n) };
    }
    let mut out = vec![];
    if r != 0 { return out; }
    let mut a = buf.as_ptr() as *const IP_ADAPTER_ADDRESSES_LH;
    unsafe {
        while !a.is_null() {
            let (mut g, mut gates) = ((*a).FirstGatewayAddress, vec![]);
            while !g.is_null() { gates.extend(v4((*g).Address.lpSockaddr)); g = (*g).Next; }
            let mut u = (*a).FirstUnicastAddress;
            while !u.is_null() && !gates.is_empty() && (*a).OperStatus == 1 { // IfOperStatusUp
                if let Some(own) = v4((*u).Address.lpSockaddr).filter(|i| !i.is_link_local()) { out.push(Net { own, prefix: (*u).OnLinkPrefixLength, gates: gates.clone() }); }
                u = (*u).Next;
            }
            a = (*a).Next;
        }
    }
    out
}

/// The addresses to ask: the whole subnet up to 1022 hosts, of a bigger one the 254 around our own.
fn hosts(own: Ipv4Addr, prefix: u8) -> Vec<Ipv4Addr> {
    let prefix = if prefix < 22 { 24 } else { prefix };
    if prefix > 30 { return vec![]; }
    let size = 1u32 << (32 - prefix);
    let base = u32::from(own) & !(size - 1);
    (base + 1..base + size - 1).map(Ipv4Addr::from).collect()
}

/// Which of the TCP ports are open, asked at once; `tick` runs in between.
fn knock(to: &[(Ipv4Addr, u16)], ms: u64, mut tick: impl FnMut()) -> Vec<bool> {
    let mut open = vec![false; to.len()];
    let mut polls: Vec<WSAPOLLFD> = vec![];
    unsafe {
        for (ip, port) in to {
            let s = socket(AF_INET as i32, SOCK_STREAM, IPPROTO_TCP);
            if s != INVALID_SOCKET {
                let mut on = 1u32;
                ioctlsocket(s, FIONBIO, &mut on);
                let mut a: SOCKADDR_IN = std::mem::zeroed();
                (a.sin_family, a.sin_port, a.sin_addr.S_un.S_addr) = (AF_INET, port.to_be(), u32::from(*ip).to_be());
                connect(s, &a as *const _ as *const SOCKADDR, size_of::<SOCKADDR_IN>() as i32);
            }
            polls.push(WSAPOLLFD { fd: s, events: POLLWRNORM, revents: 0 });
        }
        let end = Instant::now() + Duration::from_millis(ms);
        while Instant::now() < end {
            let mut left: Vec<WSAPOLLFD> = polls.iter().filter(|p| p.fd != INVALID_SOCKET).copied().collect();
            if left.is_empty() || WSAPoll(left.as_mut_ptr(), left.len() as u32, 40) < 0 { std::thread::sleep(Duration::from_millis(40)); }
            for l in left.iter().filter(|l| l.revents != 0) {
                let Some(i) = polls.iter().position(|p| p.fd == l.fd) else { continue };
                open[i] = l.revents & (POLLERR | POLLHUP | POLLNVAL) == 0;
                closesocket(l.fd);
                polls[i].fd = INVALID_SOCKET;
            }
            tick();
        }
        for p in polls { if p.fd != INVALID_SOCKET { closesocket(p.fd); } }
    }
    open
}

/// NetBIOS node status: "who are you", in one datagram.
fn netbios_question() -> Vec<u8> {
    let mut q = vec![0, 1, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0x20, b'C', b'K'];
    q.extend([b'A'; 30]);
    q.extend([0, 0, 0x21, 0, 1]);
    q
}

/// The computer's name, and whether it says it shares files.
fn netbios_name(d: &[u8]) -> Option<(String, bool)> {
    let rows: Vec<&[u8]> = d.get(57..)?.chunks_exact(18).take(d[56] as usize).filter(|r| r[16] & 0x80 == 0).collect(); // no group names
    let name = std::str::from_utf8(&rows.iter().find(|r| r[15] == 0)?[..15]).ok()?.trim().to_string();
    (!name.is_empty()).then(|| (name, rows.iter().any(|r| r[15] == 0x20)))
}

/// mDNS: the name behind an address (Macs, Linux, phones that announce themselves).
fn mdns_question(ip: Ipv4Addr) -> Vec<u8> {
    let o = ip.octets();
    let mut q = vec![0, 2, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0];
    for l in [o[3].to_string(), o[2].to_string(), o[1].to_string(), o[0].to_string(), "in-addr".into(), "arpa".into()] { q.push(l.len() as u8); q.extend(l.bytes()); }
    q.extend([0, 0, 12, 0, 1]);
    q
}

/// Where the DNS name at `i` ends.
fn skip_name(d: &[u8], mut i: usize) -> Option<usize> {
    loop {
        match *d.get(i)? { 0 => return Some(i + 1), l if l & 0xC0 != 0 => return Some(i + 2), l => i += 1 + l as usize }
    }
}

/// The first label of the PTR answer: "box1.local" -> "box1".
fn mdns_name(d: &[u8]) -> Option<String> {
    let be = |i: usize| Some(u16::from_be_bytes([*d.get(i)?, *d.get(i + 1)?]));
    if be(6)? == 0 { return None; }
    let mut i = 12;
    for _ in 0..be(4)? { i = skip_name(d, i)? + 4; }
    i = skip_name(d, i)?;
    if be(i)? != 12 { return None; } // PTR
    i += 10;
    for _ in 0..4 { // a name may start as a pointer to one said before
        let l = *d.get(i)? as usize;
        if l & 0xC0 != 0 { i = (l & 0x3F) << 8 | *d.get(i + 1)? as usize; continue; }
        return String::from_utf8(d.get(i + 1..i + 1 + l)?.to_vec()).ok().filter(|s| !s.is_empty());
    }
    None
}

/// The name questions and the answers so far.
struct Asker { sock: Option<UdpSocket>, nb: HashMap<Ipv4Addr, (String, bool)>, md: HashMap<Ipv4Addr, String> }

impl Asker {
    fn new(own: Ipv4Addr) -> Asker {
        let sock = UdpSocket::bind((own, 0)).ok().filter(|s| s.set_nonblocking(true).is_ok());
        Asker { sock, nb: HashMap::new(), md: HashMap::new() }
    }
    fn ask(&self, to: &[Ipv4Addr]) {
        let Some(s) = &self.sock else { return };
        let q = netbios_question();
        for &ip in to { let _ = s.send_to(&q, (ip, 137)); let _ = s.send_to(&mdns_question(ip), (ip, 5353)); }
    }
    fn listen(&mut self) {
        let Some(s) = &self.sock else { return };
        let mut b = [0u8; 2048];
        for _ in 0..4096 {
            match s.recv_from(&mut b) {
                Ok((n, std::net::SocketAddr::V4(a))) if a.port() == 137 => if let Some(x) = netbios_name(&b[..n]) { self.nb.insert(*a.ip(), x); },
                Ok((n, std::net::SocketAddr::V4(a))) => if let Some(x) = mdns_name(&b[..n]) { self.md.insert(*a.ip(), x); },
                Ok(_) => {}
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => break,
                Err(_) => {} // a "port unreachable" from somebody who has no such service
            }
        }
    }
    /// A file server by the name Windows knows it by; anybody else by the name its owner gave it.
    fn name(&self, ip: Ipv4Addr) -> String {
        match (self.nb.get(&ip), self.md.get(&ip)) { (Some((n, true)), _) | (Some((n, _)), None) => n.clone(), (_, Some(n)) => n.clone(), _ => String::new() }
    }
}

/// Who answered on the wire (a firewall can hide a computer's ports, not its network card): address -> (row, sure).
fn neighbours() -> HashMap<Ipv4Addr, (MIB_IPNET_ROW2, bool)> {
    let mut out = HashMap::new();
    let mut t: *mut MIB_IPNET_TABLE2 = ptr::null_mut();
    unsafe {
        if GetIpNetTable2(AF_INET, &mut t) != 0 { return out; }
        for r in std::slice::from_raw_parts((*t).Table.as_ptr(), (*t).NumEntries as usize) {
            if r.State < NlnsProbe || r.PhysicalAddressLength != 6 || r.PhysicalAddress[..6] == [0; 6] { continue; }
            out.insert(Ipv4Addr::from(u32::from_be(r.Address.Ipv4.sin_addr.S_un.S_addr)), (*r, r.State == NlnsReachable));
        }
        FreeMibTable(t as _);
    }
    out
}

fn mac(r: &MIB_IPNET_ROW2) -> u64 { r.PhysicalAddress[..6].iter().fold(0, |m, &b| m << 8 | b as u64) }

/// An entry left over from before says nothing about now: ask the card itself again.
fn still_there(r: &MIB_IPNET_ROW2) -> bool {
    let mut q: MIB_IPNET_ROW2 = unsafe { std::mem::zeroed() };
    (q.Address, q.InterfaceIndex, q.InterfaceLuid) = (r.Address, r.InterfaceIndex, r.InterfaceLuid);
    unsafe { ResolveIpNetEntry2(&mut q, ptr::null()) == 0 }
}

pub fn unix() -> u64 { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs()) }

/// Everybody on our subnets. `early` gets those who answered in the first second; the result is checked and complete.
pub fn scan(mut early: impl FnMut(Vec<Host>)) -> Vec<Host> {
    let mut all: Vec<Host> = vec![];
    for net in nets() {
        if all.iter().any(|h| h.ip == net.own) { continue; } // a second adapter in the same network
        let ips: Vec<Ipv4Addr> = hosts(net.own, net.prefix).into_iter().filter(|i| *i != net.own).collect();
        let mut asker = Asker::new(net.own);
        asker.ask(&ips);
        let (start, mut again) = (Instant::now(), false);
        let to: Vec<_> = ips.iter().map(|&i| (i, 445)).collect();
        let smb = knock(&to, 1000, || {
            // the first datagram is often lost while the card's address is still being asked for
            if !again && start.elapsed().as_millis() > 350 { again = true; asker.ask(&ips); }
            asker.listen();
        });
        let mut open: HashMap<Ipv4Addr, Vec<u16>> = ips.iter().zip(smb).filter(|x| x.1).map(|x| (*x.0, vec![445])).collect();
        let seen = unix();
        let near = neighbours();
        let make = |ip: Ipv4Addr, open: &HashMap<Ipv4Addr, Vec<u16>>, asker: &Asker| {
            let (ports, name) = (open.get(&ip).cloned().unwrap_or_default(), asker.name(ip));
            let has = |p: &[u16]| p.iter().any(|p| ports.contains(p));
            let kind = if net.gates.contains(&ip) { ROUTER } else if has(&[445]) { SHARE } else if has(&[9100, 515]) { PRINTER }
                else if has(&[139, 135, 3389, 22]) || asker.nb.contains_key(&ip) { PC } else { OTHER };
            Host { ip, mac: near.get(&ip).map_or(0, |r| mac(&r.0)), name, kind, up: true, seen }
        };
        let answered = |ip: &Ipv4Addr, open: &HashMap<Ipv4Addr, Vec<u16>>, a: &Asker| open.contains_key(ip) || a.nb.contains_key(ip) || a.md.contains_key(ip);
        let me = Host { ip: net.own, mac: 0, name: std::env::var("COMPUTERNAME").unwrap_or_default(), kind: ME, up: true, seen };
        all.push(me);
        let known = all.len();
        let mut live: Vec<Ipv4Addr> = ips.iter().copied().filter(|i| near.contains_key(i) || answered(i, &open, &asker)).collect();
        all.extend(live.iter().filter(|i| near.get(i).is_some_and(|r| r.1) || answered(i, &open, &asker)).map(|&i| make(i, &open, &asker)));
        early(all.clone());
        // a closer look at those who are there, and at those who only may be
        let to: Vec<_> = live.iter().flat_map(|&i| [445, 139, 135, 3389, 22, 9100, 515].map(|p| (i, p))).collect();
        let gone: Vec<Ipv4Addr> = std::thread::scope(|s| {
            let doubt: Vec<_> = live.iter().filter(|i| !answered(i, &open, &asker)).filter_map(|i| near.get(i).filter(|r| !r.1).map(|r| (*i, r.0))).collect();
            let asked: Vec<_> = doubt.into_iter().map(|(i, r)| (i, s.spawn(move || still_there(&r)))).collect();
            asker.ask(&live);
            for (t, yes) in to.iter().zip(knock(&to, 1200, || asker.listen())) { if yes { open.entry(t.0).or_default().push(t.1); } }
            asked.into_iter().filter_map(|(i, t)| (!t.join().unwrap_or(true)).then_some(i)).collect()
        });
        live.retain(|i| answered(i, &open, &asker) || !gone.contains(i));
        all.truncate(known);
        all.extend(live.iter().map(|&i| make(i, &open, &asker)));
    }
    all
}

/// Whether the file-sharing port answers.
pub fn answers(ip: Ipv4Addr) -> bool { std::net::TcpStream::connect_timeout(&(ip, 445).into(), Duration::from_millis(1500)).is_ok() }

const KEEP: u64 = 30 * 86400;

/// What was known plus what was just found. The network card tells who is who when an address moves; a name once learnt
/// stays when its owner does not answer this time. Computers that are off stay for a month, other devices go.
pub fn merge(old: Vec<Host>, mut found: Vec<Host>, now: u64, done: bool) -> Vec<Host> {
    for f in &mut found {
        let Some(o) = old.iter().find(|o| o.mac != 0 && o.mac == f.mac) else { continue };
        if f.name.is_empty() { f.name = o.name.clone(); }
        if !done || (f.kind == OTHER && matches!(o.kind, SHARE | PC)) { f.kind = f.kind.min(if o.kind == ME { PC } else { o.kind }); }
    }
    for mut o in old {
        let same = |f: &Host| f.ip == o.ip || (f.mac != 0 && f.mac == o.mac) || (!o.name.is_empty() && matches!(o.kind, SHARE | PC) && f.name.eq_ignore_ascii_case(&o.name));
        if found.iter().any(same) || o.kind == ME { continue; }
        if done { o.up = false; }
        if !done || (matches!(o.kind, SHARE | PC) && now.saturating_sub(o.seen) < KEEP) { found.push(o); }
    }
    found
}

pub fn to_text(v: &[Host]) -> String {
    v.iter().map(|h| format!("{}\t{:x}\t{}\t{}\t{}\t{}\n", h.ip, h.mac, h.kind, h.up as u8, h.seen, h.name)).collect()
}

pub fn from_text(s: &str) -> Vec<Host> {
    s.lines().filter_map(|l| {
        let c: Vec<&str> = l.splitn(6, '\t').collect();
        Some(Host { ip: c.first()?.parse().ok()?, mac: u64::from_str_radix(c.get(1)?, 16).ok()?, kind: c.get(2)?.parse().ok()?, up: *c.get(3)? == "1", seen: c.get(4)?.parse().ok()?, name: c.get(5)?.to_string() })
    }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn h(ip: u8, mac: u64, name: &str, kind: u8) -> Host { Host { ip: Ipv4Addr::new(192, 168, 1, ip), mac, name: name.into(), kind, up: true, seen: 100 } }

    #[test]
    fn subnets_are_asked_whole_unless_huge() {
        let own = Ipv4Addr::new(192, 168, 1, 69);
        let v = hosts(own, 24);
        assert_eq!((v.len(), v[0], v[253]), (254, Ipv4Addr::new(192, 168, 1, 1), Ipv4Addr::new(192, 168, 1, 254)));
        assert_eq!(hosts(own, 23).len(), 510);
        assert_eq!(hosts(own, 16), v);
        assert!(hosts(own, 32).is_empty());
    }

    #[test]
    fn names_from_answers() {
        let mut d = vec![0u8; 56];
        d.push(3);
        for (n, t, g) in [("GROUP", 0u8, 0x84u8), ("ANN", 0, 4), ("ANN", 0x20, 4)] { d.extend(format!("{n:<15}").bytes()); d.extend([t, g, 0]); }
        assert_eq!(netbios_name(&d), Some(("ANN".into(), true)));
        assert_eq!(netbios_name(&d[..40]), None);
        // question echoed, answer name as a pointer to it
        let mut m = mdns_question(Ipv4Addr::new(192, 168, 1, 178));
        m[7] = 1;
        m.extend([0xC0, 12, 0, 12, 0, 1, 0, 0, 0, 10, 0, 12, 4]);
        m.extend(b"box1\x05local\0");
        assert_eq!(mdns_name(&m).as_deref(), Some("box1"));
        for cut in 0..m.len() { let _ = mdns_name(&m[..cut]); } // a broken answer is no crash
        assert_eq!(mdns_name(&mdns_question(Ipv4Addr::LOCALHOST)), None);
    }

    #[test]
    fn computers_are_remembered_and_devices_are_not() {
        let old = vec![h(36, 1, "ANN", SHARE), h(50, 2, "mac", PC), h(60, 3, "", OTHER), h(70, 4, "old", SHARE)];
        // ANN moved to another address and did not say its name; the rest is silent
        let v = merge(old.clone(), vec![h(40, 1, "", SHARE)], 200, true);
        assert_eq!(v.iter().map(|x| (x.ip.octets()[3], x.name.as_str(), x.up)).collect::<Vec<_>>(), [(40, "ANN", true), (50, "mac", false), (70, "old", false)]);
        assert_eq!(merge(old.clone(), vec![], 100 + KEEP, true), []);
        assert_eq!(merge(old.clone(), vec![h(36, 1, "ANN", SHARE)], 200, false).len(), 4); // half-way nothing disappears
        assert_eq!(from_text(&to_text(&old)), old);
    }

    /// cargo test -p rust-explorer real_network -- --ignored --nocapture
    #[test]
    #[ignore]
    fn real_network() {
        let t = Instant::now();
        let v = scan(|v| println!("early {} after {:?}", v.len(), t.elapsed()));
        println!("{} after {:?}\n{}", v.len(), t.elapsed(), to_text(&v));
        assert!(!v.is_empty());
    }
}
