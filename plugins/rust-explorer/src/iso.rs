//! A disc image (.iso) opens as a drive: Windows' own virtual CD drive reads it, nothing is installed and nothing stays
//! running. "Eject" in the drive's menu takes it out again; a restart does too.
use crate::*;
use std::time::{Duration, Instant};
use windows_sys::Win32::Storage::{FileSystem::{CreateFileW, FILE_SHARE_READ, FILE_SHARE_WRITE, GetDriveTypeW, GetLogicalDrives, OPEN_EXISTING, QueryDosDeviceW}, Vhd::*};
use windows_sys::Win32::System::{IO::DeviceIoControl, Ioctl::{IOCTL_STORAGE_GET_DEVICE_NUMBER, STORAGE_DEVICE_NUMBER}};

pub const WM_ISO: u32 = WM_APP + 16; // worker -> window: wp = Box<Result<PathBuf, String>>

pub fn is(p: &Path) -> bool { p.extension().is_some_and(|e| e.eq_ignore_ascii_case("iso")) && p.is_file() }

/// Mounts the image on a thread of its own (a big one on a slow disk takes seconds), then the window goes there.
pub fn open(h: HWND, p: PathBuf) {
    let h = h as isize;
    std::thread::spawn(move || {
        let news = Box::into_raw(Box::new(mount(&p).map_err(|code| {
            let why = std::io::Error::from_raw_os_error(code as i32);
            tf!("Не удалось подключить образ {}: {}", "Couldn't mount {}: {}", zh: "无法挂载 {}：{}", tw: "無法掛載 {}：{}", p.file_name().unwrap_or_default().to_string_lossy(), why)
        })));
        if unsafe { PostMessageW(h as HWND, WM_ISO, news as usize, 0) } == 0 { drop(unsafe { Box::from_raw(news) }); }
    });
}

pub unsafe fn done(h: HWND, wp: WPARAM) {
    match *unsafe { Box::from_raw(wp as *mut Result<PathBuf, String>) } {
        Ok(root) => unsafe { activate(h, root, true) }, // the drive list hears of the new drive from Windows
        Err(e) => warn(h, &e),
    }
}

/// The drive the image is in; one that is mounted already is not mounted twice.
fn mount(p: &Path) -> Result<PathBuf, u32> {
    let kind = VIRTUAL_STORAGE_TYPE { DeviceId: VIRTUAL_STORAGE_TYPE_DEVICE_ISO, VendorId: VIRTUAL_STORAGE_TYPE_VENDOR_MICROSOFT };
    let mut disk: HANDLE = ptr::null_mut();
    let e = unsafe { OpenVirtualDisk(&kind, w(&p.to_string_lossy()).as_ptr(), VIRTUAL_DISK_ACCESS_READ, OPEN_VIRTUAL_DISK_FLAG_NONE, ptr::null(), &mut disk) };
    if e != 0 { return Err(e); }
    let found = device(disk).or_else(|_| {
        // permanent: the drive stays when this program closes
        let flags = ATTACH_VIRTUAL_DISK_FLAG_READ_ONLY | ATTACH_VIRTUAL_DISK_FLAG_PERMANENT_LIFETIME;
        match unsafe { AttachVirtualDisk(disk, ptr::null_mut(), flags, 0, ptr::null(), ptr::null()) } { 0 => device(disk), e => Err(e) }
    });
    unsafe { CloseHandle(disk) };
    let (device, end) = (found?, Instant::now() + Duration::from_secs(10));
    loop { // the letter comes a moment after the drive
        if let Some(root) = letter(&device) { return Ok(root); }
        if Instant::now() > end { return Err(ERROR_NOT_READY); }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// `\\.\CDROM1` as Windows names it inside: `\Device\CDROM1`. An error: not mounted.
fn device(disk: HANDLE) -> Result<String, u32> {
    let mut buf = [0u16; 260];
    let mut bytes = size_of_val(&buf) as u32;
    match unsafe { GetVirtualDiskPhysicalPath(disk, &mut bytes, buf.as_mut_ptr()) } {
        0 => Ok(inside(&wstr(buf.as_ptr()))),
        e => Err(e),
    }
}

fn inside(path: &str) -> String { path.replacen(r"\\.\", r"\Device\", 1) }

fn letter(device: &str) -> Option<PathBuf> {
    let mask = unsafe { GetLogicalDrives() };
    (0..26u8).filter(|i| mask & (1 << i) != 0).map(|i| format!("{}:", (b'A' + i) as char)).find(|d| {
        let mut buf = [0u16; 260];
        if unsafe { QueryDosDeviceW(w(d).as_ptr(), buf.as_mut_ptr(), buf.len() as u32) } != 0 { return wstr(buf.as_ptr()).eq_ignore_ascii_case(device); }
        // refused to a process with few rights: ask the CD drives for their numbers
        (unsafe { GetDriveTypeW(w(&format!(r"{d}\")).as_ptr()) }) == 5 && number(d).is_some_and(|n| format!(r"\Device\CDROM{n}").eq_ignore_ascii_case(device))
    }).map(|d| PathBuf::from(d + r"\"))
}

fn number(drive: &str) -> Option<u32> {
    unsafe {
        let f = CreateFileW(w(&format!(r"\\.\{drive}")).as_ptr(), 0, FILE_SHARE_READ | FILE_SHARE_WRITE, ptr::null(), OPEN_EXISTING, 0, ptr::null_mut());
        if f == INVALID_HANDLE_VALUE { return None; }
        let (mut out, mut got): (STORAGE_DEVICE_NUMBER, u32) = (std::mem::zeroed(), 0);
        let ok = DeviceIoControl(f, IOCTL_STORAGE_GET_DEVICE_NUMBER, ptr::null(), 0, (&raw mut out).cast(), size_of_val(&out) as u32, &mut got, ptr::null_mut());
        CloseHandle(f);
        (ok != 0).then_some(out.DeviceNumber)
    }
}

#[test]
fn a_damaged_image_is_an_error_and_names_match() {
    let f = env::temp_dir().join(format!("rx-iso-{}.iso", std::process::id()));
    fs::write(&f, b"not a disc").unwrap();
    assert!(is(&f) && !is(Path::new(r"C:\Windows")));
    assert!(mount(&f).is_err());
    let _ = fs::remove_file(&f);
    assert_eq!(inside(r"\\.\CDROM1"), r"\Device\CDROM1");
}
