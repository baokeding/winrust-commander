//! The few registry calls the setup needs, all below HKEY_CURRENT_USER.
use std::ptr::null_mut;
use windows_sys::Win32::System::Registry::*;

fn w(s: &str) -> Vec<u16> { s.encode_utf16().chain([0]).collect() }

/// A text value; None when the key or value is missing or no text.
pub fn get(key: &str, name: &str) -> Option<String> {
    let (k, n, mut len) = (w(key), w(name), 0u32);
    let flags = RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ | RRF_NOEXPAND;
    if unsafe { RegGetValueW(HKEY_CURRENT_USER, k.as_ptr(), n.as_ptr(), flags, null_mut(), null_mut(), &mut len) } != 0 { return None; }
    let mut buf = vec![0u16; len as usize / 2 + 1];
    len = (buf.len() * 2) as u32;
    if unsafe { RegGetValueW(HKEY_CURRENT_USER, k.as_ptr(), n.as_ptr(), flags, null_mut(), buf.as_mut_ptr() as _, &mut len) } != 0 { return None; }
    Some(String::from_utf16_lossy(&buf).trim_end_matches('\0').to_string())
}

pub fn get_number(key: &str, name: &str) -> Option<u32> {
    let (mut v, mut len) = (0u32, 4u32);
    let ok = unsafe { RegGetValueW(HKEY_CURRENT_USER, w(key).as_ptr(), w(name).as_ptr(), RRF_RT_REG_DWORD, null_mut(), &mut v as *mut u32 as _, &mut len) } == 0;
    ok.then_some(v)
}

fn put(key: &str, name: &str, ty: u32, data: *const u8, len: usize) -> Result<(), String> {
    match unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, w(key).as_ptr(), w(name).as_ptr(), ty, data as _, len as u32) } {
        0 => Ok(()),
        e => Err(format!("HKCU\\{key}: {}", std::io::Error::from_raw_os_error(e as i32))),
    }
}

pub fn set(key: &str, name: &str, v: &str) -> Result<(), String> { let v = w(v); put(key, name, REG_SZ, v.as_ptr() as _, v.len() * 2) }
pub fn set_number(key: &str, name: &str, v: u32) -> Result<(), String> { put(key, name, REG_DWORD, &v as *const u32 as _, 4) }

pub fn delete_value(key: &str, name: &str) { unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, w(key).as_ptr(), w(name).as_ptr()) }; }
/// One key; stays when it has subkeys.
pub fn delete_key(key: &str) { unsafe { RegDeleteKeyW(HKEY_CURRENT_USER, w(key).as_ptr()) }; }
/// A key of ours with everything below.
pub fn delete_tree(key: &str) { unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, w(key).as_ptr()) }; }
