//! The clipboard and pictures: what a paste brings, and turning any bitmap into a PNG.

use crate::{html, model::*, w};
use std::{path::{Path, PathBuf}, ptr, rc::Rc, sync::Once};
use windows_sys::Win32::Foundation::{GlobalFree, HGLOBAL, HWND};
use windows_sys::Win32::Graphics::GdiPlus::*;
use windows_sys::Win32::System::{DataExchange::*, Memory::*};
use windows_sys::Win32::UI::Shell::{DROPFILES, DragQueryFileW, HDROP};

const CF_DIB: u32 = 8;
const CF_HDROP: u32 = 15;
const CF_TEXT16: u32 = 13;

fn format(name: &str) -> u32 { unsafe { RegisterClipboardFormatW(w(name).as_ptr()) } }

struct Open;
impl Open {
    fn new(h: HWND) -> Option<Open> {
        for _ in 0..10 { if unsafe { OpenClipboard(h) } != 0 { return Some(Open); } std::thread::sleep(std::time::Duration::from_millis(20)); }
        None
    }
}
impl Drop for Open { fn drop(&mut self) { unsafe { CloseClipboard() }; } }

fn bytes(f: u32) -> Option<Vec<u8>> { unsafe {
    if IsClipboardFormatAvailable(f) == 0 { return None; }
    let g = GetClipboardData(f) as HGLOBAL;
    let p = if g.is_null() { return None } else { GlobalLock(g) };
    if p.is_null() { return None; }
    let v = std::slice::from_raw_parts(p as *const u8, GlobalSize(g)).to_vec();
    GlobalUnlock(g);
    Some(v)
}}

pub enum Pasted { Note(Note), Files(Vec<PathBuf>), Url(String), Native }

/// What to do with the clipboard. `selected`: text is selected, so a pasted address becomes its link.
pub fn read(h: HWND, selected: bool, max_w: u32, dpi: u32) -> Pasted {
    let Some(_open) = Open::new(h) else { return Pasted::Native };
    unsafe {
        if IsClipboardFormatAvailable(CF_HDROP) != 0 {
            let f = files(GetClipboardData(CF_HDROP) as HDROP);
            if !f.is_empty() { return Pasted::Files(f); }
        }
        if selected {
            let t = bytes(CF_TEXT16).map(|b| String::from_utf16_lossy(&b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&c| c != 0).collect::<Vec<_>>())).unwrap_or_default();
            if safe_url(t.trim()) && !t.trim().contains(char::is_whitespace) { return Pasted::Url(t.trim().into()); }
        }
        if IsClipboardFormatAvailable(format("Rich Text Format")) != 0 { return Pasted::Native; } // Word, Excel, another note
        if let Some(b) = bytes(format("HTML Format")) {
            let n = html::read(&fragment(&b), html::From::Web, &|src| local_picture(src));
            if !n.is_empty() { return Pasted::Note(n); }
        }
        let png = bytes(format("PNG")).filter(|d| mime_of(d).is_some()).or_else(|| bytes(CF_DIB).and_then(|d| from_dib(&d)));
        if let Some(n) = png.and_then(|d| picture(d, max_w, dpi)) { return Pasted::Note(n); }
    }
    Pasted::Native
}

/// The copied part of a "HTML Format" block, found by the byte offsets in its header.
fn fragment(b: &[u8]) -> String {
    let head = String::from_utf8_lossy(&b[..b.len().min(400)]).into_owned();
    let n = |k: &str| head.split_once(k).and_then(|(_, r)| r.split(['\r', '\n']).next()).and_then(|v| v.trim().parse::<usize>().ok());
    let part = match (n("StartFragment:"), n("EndFragment:")) { (Some(a), Some(z)) if a < z && z <= b.len() => &b[a..z], _ => b };
    String::from_utf8_lossy(part).trim_end_matches('\0').into()
}

/// A picture chat programs put on the clipboard as a file of their own. Drives only: a `\\server` path would make
/// Windows sign in there on a web page's word.
fn local_picture(src: &str) -> Option<Vec<u8>> {
    let p = crate::web::unpercent(src.strip_prefix("file:///")?);
    let b = p.as_bytes();
    (b.len() > 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && matches!(b[2], b'/' | b'\\')).then(|| load(Path::new(&p))).flatten()
}

pub fn files(d: HDROP) -> Vec<PathBuf> { unsafe {
    (0..DragQueryFileW(d, u32::MAX, ptr::null_mut(), 0)).map(|i| {
        let mut b = vec![0u16; DragQueryFileW(d, i, ptr::null_mut(), 0) as usize + 1];
        let n = DragQueryFileW(d, i, b.as_mut_ptr(), b.len() as u32) as usize;
        PathBuf::from(String::from_utf16_lossy(&b[..n]))
    }).collect()
}}

/// A note of one picture, no wider than the text: its own size on this screen.
pub fn picture(d: Vec<u8>, max_w: u32, dpi: u32) -> Option<Note> {
    let mime = mime_of(&d)?;
    let (pw, ph) = pixels(&d).filter(|p| p.0 > 0 && p.1 > 0)?;
    let w = (pw as u64 * 1440 / dpi.max(96) as u64).clamp(150, max_w.max(1500) as u64);
    let img = Img { mime, w: w as u32, h: (w * ph as u64 / pw as u64).max(15) as u32, data: d };
    Some(Note { blocks: vec![Block::Para(Para { runs: vec![Run { img: Some(Rc::new(img)), ..Default::default() }], ..Default::default() })] })
}

/// A picture file as PNG or JPEG; None when it is not a picture GDI+ knows.
pub fn load(p: &Path) -> Option<Vec<u8>> {
    let ext = p.extension()?.to_string_lossy().to_lowercase();
    if !["png", "jpg", "jpeg", "jfif", "bmp", "gif", "tif", "tiff"].contains(&ext.as_str()) { return None; }
    let d = std::fs::read(p).ok()?;
    if mime_of(&d).is_some() { return Some(d); }
    start();
    let mut b: *mut GpBitmap = ptr::null_mut();
    unsafe { if GdipCreateBitmapFromFile(w(&p.to_string_lossy()).as_ptr(), &mut b) != 0 { return None; } to_png(b) }
}

fn start() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| unsafe {
        let (mut t, mut i): (usize, GdiplusStartupInput) = (0, std::mem::zeroed());
        i.GdiplusVersion = 1;
        GdiplusStartup(&mut t, &i, ptr::null_mut());
    });
}

pub fn from_dib(d: &[u8]) -> Option<Vec<u8>> {
    let u = |i: usize| d.get(i..i + 4).map(|b| u32::from_le_bytes(b.try_into().unwrap()));
    let (size, bits, kind, used) = (u(0)?, u(12)? >> 16, u(16)?, u(32)?);
    let (width, height) = (u(4)? as i32, u(8)? as i32);
    if size < 40 || !matches!(kind, 0 | 3) || !matches!(bits, 1 | 4 | 8 | 16 | 24 | 32) || width <= 0 { return None; }
    let table = if used == 0 && bits <= 8 { 1usize << bits } else { (used as usize).min(256) } * 4;
    let at = size as usize + table + if kind == 3 && size == 40 { 12 } else { 0 };
    let stride = (width as usize).checked_mul(bits as usize)?.div_ceil(32) * 4;
    if d.len() < at.checked_add(stride.checked_mul(height.unsigned_abs() as usize)?)? { return None; } // GDI+ believes the header
    start();
    let mut b: *mut GpBitmap = ptr::null_mut();
    unsafe { if GdipCreateBitmapFromGdiDib(d.as_ptr() as _, d.as_ptr().add(at) as _, &mut b) != 0 { return None; } to_png(b) }
}

unsafe fn to_png(b: *mut GpBitmap) -> Option<Vec<u8>> { unsafe {
    let id = windows_sys::core::GUID::from_u128(0x557cf406_1a04_11d3_9a73_0000f81ef32e);
    static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let f = std::env::temp_dir().join(format!("winrust-note-{}-{}.png", std::process::id(), N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
    let ok = GdipSaveImageToFile(b as *mut GpImage, w(&f.to_string_lossy()).as_ptr(), &id, ptr::null()) == 0;
    GdipDisposeImage(b as *mut GpImage);
    let d = std::fs::read(&f).ok();
    let _ = std::fs::remove_file(&f);
    d.filter(|d| ok && mime_of(d).is_some())
}}

fn put(h: HWND, f: u32, d: &[u8]) { unsafe {
    let Some(_open) = Open::new(h) else { return };
    EmptyClipboard();
    let g = GlobalAlloc(GMEM_MOVEABLE, d.len());
    if g.is_null() { return; }
    ptr::copy_nonoverlapping(d.as_ptr(), GlobalLock(g) as *mut u8, d.len());
    GlobalUnlock(g);
    if SetClipboardData(f, g).is_null() { GlobalFree(g); }
}}

pub fn put_text(h: HWND, t: &str) { put(h, CF_TEXT16, &w(t).iter().flat_map(|c| c.to_le_bytes()).collect::<Vec<u8>>()); }

/// The file itself: pasted into a chat or a folder it arrives as a file.
pub fn put_file(h: HWND, p: &Path) {
    let mut d = vec![0u8; size_of::<DROPFILES>()];
    d[0] = size_of::<DROPFILES>() as u8;
    d[16] = 1; // fWide
    d.extend(p.to_string_lossy().encode_utf16().chain([0, 0]).flat_map(|c| c.to_le_bytes()));
    put(h, CF_HDROP, &d);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_screenshot_becomes_a_png() {
        let mut d: Vec<u8> = [40u32, 3, 2, 1 | 32 << 16, 0, 0, 0, 0, 0, 0].iter().flat_map(|n| n.to_le_bytes()).collect();
        assert!(from_dib(&d).is_none()); // shorter than its header says
        d.extend([200u8; 3 * 2 * 4]);
        assert_eq!(pixels(&from_dib(&d).unwrap()), Some((3, 2)));
    }
    #[test]
    fn the_fragment_of_a_web_copy() {
        let s = "Version:0.9\r\nStartHTML:0000000060\r\nStartFragment:XXXX\r\nEndFragment:YYYY\r\n<html><b>x</b></html>";
        let a = s.find("<b>").unwrap();
        let s = s.replace("XXXX", &format!("{a:04}")).replace("YYYY", &format!("{:04}", a + 8));
        assert_eq!(fragment(s.as_bytes()), "<b>x</b>");
        assert_eq!(local_picture("file://server/a.png"), None);
        assert_eq!(local_picture("file:////server/a.png"), None);
    }

    /// Own window station = own clipboard: the user's is not touched. Alone, as it moves the whole process:
    /// cargo test -p winrust-notes clipboard -- --ignored
    #[test]
    #[ignore]
    fn clipboard() { unsafe {
        use windows_sys::Win32::System::StationsAndDesktops::{CreateWindowStationW, SetProcessWindowStation};
        let ws = CreateWindowStationW(ptr::null(), 0, 0x37F, ptr::null());
        assert!(!ws.is_null() && SetProcessWindowStation(ws) != 0);
        let none = ptr::null_mut();
        let mut dib: Vec<u8> = [40u32, 30, 20, 1 | 32 << 16, 0, 0, 0, 0, 0, 0].iter().flat_map(|n| n.to_le_bytes()).collect();
        dib.extend([90u8; 30 * 20 * 4]);
        put(none, CF_DIB, &dib);
        let Pasted::Note(n) = read(none, false, 9000, 96) else { panic!("picture") };
        let i = n.images().next().unwrap();
        assert_eq!((pixels(&i.data), i.w, i.h), (Some((30, 20)), 450, 300));
        put(none, format("HTML Format"), "<!--StartFragment--><p>看<b>粗</b> <a href='https://a.b/'>网址</a></p>".as_bytes());
        let Pasted::Note(n) = read(none, false, 9000, 96) else { panic!("web page") };
        assert_eq!(n.text().trim(), "看粗 网址");
        put_text(none, " https://a.b/c ");
        assert!(matches!(read(none, true, 9000, 96), Pasted::Url(u) if u == "https://a.b/c"));
        assert!(matches!(read(none, false, 9000, 96), Pasted::Native));
        put_file(none, Path::new(r"C:\图 1.png"));
        assert!(matches!(read(none, false, 9000, 96), Pasted::Files(f) if f == [PathBuf::from(r"C:\图 1.png")]));
    } }
}
