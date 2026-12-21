//! "Network" (网上邻居) in the left pane: the computers on the local network, then the shared folders of one of them.
//! Two virtual levels, "Network" and "Network\PC"; a share is a real path (\\PC\share) and is opened as one.
//! Computers come from the shell's Network folder (network discovery), plus the servers of mapped drives and of the
//! UNC folders visited before, so a PC still shows when discovery is off.

use super::*;
use windows::{
    Win32::{
        System::Com::CoTaskMemFree,
        UI::Shell::{BHID_EnumItems, FOLDERID_NetworkFolder, IEnumShellItems, IShellItem, KF_FLAG_DEFAULT, SHGetKnownFolderItem, SIGDN_DESKTOPABSOLUTEPARSING},
    },
};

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
    let mut u = PathBuf::from(format!(r"\\{}\{}\", l[0], l[1]));
    for x in &l[2..] { u.push(x); }
    Some(u)
}

/// Up from a share's root (\\PC\share\) goes to the PC's list of shares.
pub fn up_from_share(p: &Path) -> Option<PathBuf> {
    let s = p.to_string_lossy();
    let rest = s.strip_prefix(r"\\")?;
    let parts: Vec<&str> = rest.split('\\').filter(|x| !x.is_empty()).collect();
    (parts.len() == 2 && !rest.starts_with(r"?\") && !rest.starts_with(r".\")).then(|| root().join(parts[0]))
}

/// The server of a UNC path: \\PC\share\x -> PC (not \\?\ or \\.\ device paths, nor WSL).
fn server_of(s: &str) -> Option<String> {
    let rest = s.strip_prefix(r"\\")?;
    if rest.starts_with('?') || rest.starts_with('.') { return None; }
    let name = rest.split('\\').next()?.trim();
    (!name.is_empty() && !name.eq_ignore_ascii_case("wsl.localhost") && !name.eq_ignore_ascii_case("wsl$")).then(|| name.to_string())
}

unsafe fn parsing_name(it: &IShellItem) -> Option<String> { unsafe {
    let p = it.GetDisplayName(SIGDN_DESKTOPABSOLUTEPARSING).ok()?;
    let s = p.to_string().ok();
    CoTaskMemFree(Some(p.0 as *const _));
    s
}}

/// The parsing names of a shell folder's children (None = it cannot be opened).
unsafe fn children(parent: &IShellItem) -> Option<Vec<String>> { unsafe {
    let en: IEnumShellItems = parent.BindToHandler(None, &BHID_EnumItems).ok()?;
    let mut out = vec![];
    loop {
        let mut got = [None];
        let mut n = 0;
        if en.Next(&mut got, Some(&mut n)).is_err() || n == 0 { break; }
        if let Some(it) = got[0].take() && let Some(s) = parsing_name(&it) { out.push(s); }
    }
    Some(out)
}}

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

/// The computers: network discovery, mapped drives and visited UNC folders, each name once, sorted.
fn computers() -> Vec<String> {
    let mut all: Vec<String> = vec![];
    unsafe {
        if let Ok(net) = SHGetKnownFolderItem::<IShellItem>(&FOLDERID_NetworkFolder, KF_FLAG_DEFAULT, None) {
            all.extend(children(&net).unwrap_or_default().iter().filter_map(|s| server_of(s)));
        }
    }
    all.extend(mapped_servers());
    all.extend(recent::visited_unc().iter().filter_map(|s| server_of(s)));
    let mut seen = std::collections::HashSet::new();
    all.retain(|s| seen.insert(s.to_uppercase()));
    all.sort_by_key(|s| s.to_lowercase());
    all
}

/// The shared folders of `pc`, as `net view \\pc` lists them (disk shares, no hidden admin shares such as C$).
fn shares(pc: &str) -> Option<Vec<String>> {
    use windows_sys::Win32::NetworkManagement::WNet::{NETRESOURCEW, RESOURCE_GLOBALNET, RESOURCETYPE_DISK, RESOURCEUSAGE_ALL, WNetCloseEnum, WNetEnumResourceW, WNetOpenEnumW};
    let remote = w(&format!(r"\\{pc}"));
    let mut start: NETRESOURCEW = unsafe { std::mem::zeroed() };
    start.dwScope = RESOURCE_GLOBALNET;
    start.dwType = RESOURCETYPE_DISK;
    start.lpRemoteName = remote.as_ptr() as *mut u16;
    let mut en = ptr::null_mut();
    if unsafe { WNetOpenEnumW(RESOURCE_GLOBALNET, RESOURCETYPE_DISK, RESOURCEUSAGE_ALL, &start, &mut en) } != 0 { return None; }
    let mut out = vec![];
    let mut buf = vec![0u64; 16 * 1024 / 8]; // NETRESOURCEW entries plus their strings, 8-aligned
    loop {
        let (mut count, mut size) = (u32::MAX, (buf.len() * 8) as u32);
        let r = unsafe { WNetEnumResourceW(en, &mut count, buf.as_mut_ptr() as *mut _, &mut size) };
        if r != 0 { break; } // ERROR_NO_MORE_ITEMS or a failure
        let items = unsafe { std::slice::from_raw_parts(buf.as_ptr() as *const NETRESOURCEW, count as usize) };
        for it in items {
            if it.lpRemoteName.is_null() { continue; }
            let full = unsafe { String::from_utf16_lossy(std::slice::from_raw_parts(it.lpRemoteName, (0..).take_while(|&i| *it.lpRemoteName.add(i) != 0).count())) };
            if let Some(name) = full.rsplit('\\').next().filter(|n| !n.is_empty() && !n.ends_with('$')) { out.push(name.to_string()); }
        }
    }
    unsafe { WNetCloseEnum(en) };
    out.sort_by_key(|s| s.to_lowercase());
    Some(out)
}

/// The rows of a virtual level (all folders). None = the PC cannot be reached.
pub fn rows(dir: &Path) -> Option<Vec<String>> {
    match levels(dir)?.as_slice() {
        [] => Some(computers()),
        [pc] => shares(pc),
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
        println!("computers: {:?}", computers());
        println!("shares: {:?}", shares(&pc));
        assert!(shares(&pc).is_some_and(|s| !s.is_empty()));
    }

    #[test]
    fn servers_of_unc_paths() {
        assert_eq!(server_of(r"\\NAS\docs").as_deref(), Some("NAS"));
        assert_eq!(server_of(r"\\192.168.1.100\share\x").as_deref(), Some("192.168.1.100"));
        assert_eq!(server_of(r"\\?\C:\x"), None);
        assert_eq!(server_of(r"\\wsl.localhost\Ubuntu"), None);
        assert_eq!(server_of(r"C:\x"), None);
    }
}
