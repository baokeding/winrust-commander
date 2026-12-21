//! The light / dark button of the toolbar: this program's own choice, kept in explorer-theme.txt (commander-theme.txt for
//! WinRust Commander) next to the other settings. No file = the WinRust style everyone shares. Only this process changes:
//! the taskbar and the other WinRust programs keep theirs.

use super::*;
use winrust_common::style::{self, Style};

fn file() -> PathBuf { place_file().with_file_name(if dual::on() { "commander-theme.txt" } else { "explorer-theme.txt" }) }

/// "light" / "dark" -> the style it stands for; anything else follows the shared style.
fn parse(s: &str) -> Option<Style> {
    match s.trim() {
        "light" => Some(Style::Win11Light),
        "dark" => Some(Style::Win11Dark),
        _ => None,
    }
}

/// At start, before any window: the saved choice. The desktop always keeps the shared style.
pub fn init() {
    if env::args().any(|a| a == "--desktop") { return; }
    if let Some(s) = fs::read_to_string(file()).ok().as_deref().and_then(parse) { style::set_local(Some(s)); }
}

/// The glyph of the button: a sun while dark (click = light), a moon while light.
pub fn glyph() -> &'static str { if style::style().light() { "\u{E708}" } else { "\u{E706}" } }

/// The button: the other one of light and dark, saved, and every window of this process repainted in it.
pub unsafe fn toggle(_h: HWND) { unsafe {
    let light = !style::style().light();
    let f = file();
    style::set_local(None);
    if style::style().light() == light {
        let _ = fs::remove_file(&f); // the shared style is already the wanted one: follow it again
    } else {
        style::set_local(Some(if light { Style::Win11Light } else { Style::Win11Dark }));
        let _ = fs::create_dir_all(f.parent().unwrap_or(&f));
        let _ = fs::write(&f, if light { "light" } else { "dark" });
    }
    ui::dark_mode();
    // our own windows only: each repaints on its own thread through the "style changed" message
    unsafe extern "system" fn each(w: HWND, _: LPARAM) -> i32 { unsafe {
        let mut pid = 0;
        GetWindowThreadProcessId(w, &mut pid);
        if pid == windows_sys::Win32::System::Threading::GetCurrentProcessId() {
            PostMessageW(w, style::msg(), 0, 0);
            EnumChildWindows(w, Some(child), 0);
        }
        1
    }}
    unsafe extern "system" fn child(w: HWND, _: LPARAM) -> i32 { unsafe {
        let mut cls = [0u16; 32];
        let n = GetClassNameW(w, cls.as_mut_ptr(), cls.len() as i32).max(0) as usize;
        if String::from_utf16_lossy(&cls[..n]) == "RustExplorer" { PostMessageW(w, style::msg(), 0, 0); }
        1
    }}
    EnumWindows(Some(each), 0);
}}

#[cfg(test)]
mod tests {
    #[test]
    fn saved_choice_is_light_dark_or_nothing() {
        assert_eq!(super::parse("light\n"), Some(super::Style::Win11Light));
        assert_eq!(super::parse("dark"), Some(super::Style::Win11Dark));
        assert_eq!(super::parse(""), None);
        assert_eq!(super::parse("blue"), None);
    }
}
