//! The RichEdit control: what windows-sys leaves out of richedit.h, and the few things a note asks of it.
#![allow(non_snake_case)]

use crate::{model::*, rtf};
use std::ptr;
use windows_sys::Win32::Foundation::{HWND, POINT};
use windows_sys::Win32::UI::Controls::NMHDR;
use windows_sys::Win32::UI::WindowsAndMessaging::SendMessageW;

pub const EM_GETMODIFY: u32 = 0xB8;
pub const EM_SETMODIFY: u32 = 0xB9;
pub const EM_SCROLLCARET: u32 = 0xB7;
pub const EM_EMPTYUNDOBUFFER: u32 = 0xCD;
pub const EM_UNDO: u32 = 0xC7;
const EM_POSFROMCHAR: u32 = 0xD6;
const EM_CHARFROMPOS: u32 = 0xD7;
const EM_EXGETSEL: u32 = 0x434;
pub const EM_EXLIMITTEXT: u32 = 0x435;
const EM_EXSETSEL: u32 = 0x437;
const EM_GETCHARFORMAT: u32 = 0x43A;
const EM_GETPARAFORMAT: u32 = 0x43D;
pub const EM_SETBKGNDCOLOR: u32 = 0x443;
const EM_SETCHARFORMAT: u32 = 0x444;
pub const EM_SETEVENTMASK: u32 = 0x445;
const EM_SETPARAFORMAT: u32 = 0x447;
const EM_STREAMIN: u32 = 0x449;
const EM_STREAMOUT: u32 = 0x44A;
const EM_GETTEXTRANGE: u32 = 0x44B;
const EM_GETTEXTEX: u32 = 0x45E;
pub const EM_REDO: u32 = 0x454;
pub const EM_AUTOURLDETECT: u32 = 0x45B;
pub const ENM_CHANGE: isize = 1;
pub const ENM_SELCHANGE: isize = 0x8_0000;
pub const ENM_LINK: isize = 0x400_0000;
pub const EN_SELCHANGE: u32 = 0x702;
pub const EN_LINK: u32 = 0x70B;
const SF_RTF: usize = 2;
const SF_UTF8: usize = 0x20 | 65001 << 16;
const SFF_SELECTION: usize = 0x8000;

pub const BOLD: u32 = 1;
pub const ITALIC: u32 = 2;
pub const UNDERLINE: u32 = 4;
pub const STRIKE: u32 = 8;
const CFM_SIZE: u32 = 0x8000_0000;
const CFM_COLOR: u32 = 0x4000_0000;
const CFM_FACE: u32 = 0x2000_0000;
const CFM_CHARSET: u32 = 0x800_0000;
const BACK: u32 = 0x400_0000; // CFM_BACKCOLOR, and as an effect: no colour behind the text

#[repr(C)]
#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub struct Range { pub min: i32, pub max: i32 }

#[repr(C)]
#[derive(Clone, Copy)]
struct CharFormat { cbSize: u32, dwMask: u32, dwEffects: u32, yHeight: i32, yOffset: i32, crTextColor: u32, bCharSet: u8, bPitch: u8, face: [u16; 32], wWeight: u16, sSpacing: i16, crBackColor: u32, lcid: u32, reserved: u32, sStyle: i16, wKerning: u16, more: [u8; 4] }

#[repr(C)]
#[derive(Clone, Copy)]
struct ParaFormat { cbSize: u32, dwMask: u32, wNumbering: u16, wEffects: u16, dxStart: i32, dxRight: i32, dxOffset: i32, wAlignment: u16, cTab: i16, tabs: [i32; 32], before: i32, after: i32, line: i32, sStyle: i16, lineRule: u8, outline: u8, shade: [u16; 2], numStart: u16, numStyle: u16, numTab: u16, border: [u16; 3] }

const _: () = assert!(size_of::<CharFormat>() == 116 && size_of::<ParaFormat>() == 188);

type Callback = unsafe extern "system" fn(usize, *mut u8, i32, *mut i32) -> u32;
#[repr(C, packed(4))]
struct EditStream { cookie: usize, error: u32, callback: Callback }

#[repr(C, packed(4))]
pub struct EnLink { pub hdr: NMHDR, pub msg: u32, pub wp: usize, pub lp: isize, pub range: Range }

#[repr(C)]
struct TextRange { range: Range, text: *mut u16 }

unsafe extern "system" fn feed(cookie: usize, buf: *mut u8, n: i32, done: *mut i32) -> u32 { unsafe {
    let s = &mut *(cookie as *mut &[u8]);
    let k = s.len().min(n as usize);
    ptr::copy_nonoverlapping(s.as_ptr(), buf, k);
    *s = &s[k..];
    *done = k as i32;
    0
}}

unsafe extern "system" fn take(cookie: usize, buf: *mut u8, n: i32, done: *mut i32) -> u32 { unsafe {
    (*(cookie as *mut Vec<u8>)).extend_from_slice(std::slice::from_raw_parts(buf, n as usize));
    *done = n;
    0
}}

#[derive(Clone, Copy)]
pub struct Rich { pub h: HWND, pub ink: u32 } // ink: 0xRRGGBB

/// 0xRRGGBB <-> COLORREF
pub fn bgr(c: u32) -> u32 { (c & 255) << 16 | c & 0xFF00 | c >> 16 & 255 }

impl Rich {
    pub fn send(self, m: u32, wp: usize, lp: isize) -> isize { unsafe { SendMessageW(self.h, m, wp, lp) } }

    fn stream_in(self, n: &Note, flags: usize) {
        let s = rtf::write(n, self.ink);
        let mut b = s.as_bytes();
        let mut es = EditStream { cookie: &raw mut b as usize, error: 0, callback: feed };
        self.send(EM_STREAMIN, SF_RTF | flags, &raw mut es as isize);
    }

    /// The whole text; undo starts here.
    pub fn set(self, n: &Note) {
        self.defaults();
        self.stream_in(n, 0);
        self.spacing();
        self.send(EM_EMPTYUNDOBUFFER, 0, 0);
        self.send(EM_SETMODIFY, 0, 0);
        self.select(Range::default());
    }

    pub fn get(self) -> Note {
        let mut o: Vec<u8> = vec![];
        let mut es = EditStream { cookie: &raw mut o as usize, error: 0, callback: take };
        self.send(EM_STREAMOUT, SF_RTF | SF_UTF8, &raw mut es as isize);
        while matches!(o.last(), Some(0 | b'\r' | b'\n')) { o.pop(); } // the control ends its stream with a NUL
        rtf::read(&String::from_utf8_lossy(&o), self.ink)
    }

    /// In place of the selection.
    pub fn insert(self, n: &Note) { self.stream_in(n, SFF_SELECTION); }
    pub fn insert_text(self, t: &str) {
        let w: Vec<u16> = t.encode_utf16().chain([0]).collect();
        self.send(0xC2, 1, w.as_ptr() as isize); // EM_REPLACESEL, can be undone
    }

    fn defaults(self) {
        let mut f: CharFormat = unsafe { std::mem::zeroed() };
        f.cbSize = 116;
        f.dwMask = CFM_SIZE | CFM_COLOR | CFM_FACE | CFM_CHARSET | BOLD | ITALIC | UNDERLINE | STRIKE | BACK;
        f.dwEffects = BACK;
        f.yHeight = SIZE as i32 * 10;
        f.crTextColor = bgr(self.ink);
        f.bCharSet = 134;
        for (d, s) in f.face.iter_mut().zip("Microsoft YaHei UI".encode_utf16()) { *d = s; }
        self.send(EM_SETCHARFORMAT, 0, &raw const f as isize); // SCF_DEFAULT
        if self.len() == 0 { self.send(EM_SETCHARFORMAT, 1, &raw const f as isize); }
    }

    /// Air between the lines; only on the screen, a file does not keep it.
    fn spacing(self) {
        let was = self.selection();
        self.select(Range { min: 0, max: -1 });
        let mut p = para(0x80); // after the paragraph, so that a picture's line does not grow
        p.after = 90;
        self.send(EM_SETPARAFORMAT, 0, &raw const p as isize);
        self.select(was);
    }

    pub fn len(self) -> i32 { self.send(0xE, 0, 0) as i32 }
    pub fn selection(self) -> Range { let mut r = Range::default(); self.send(EM_EXGETSEL, 0, &raw mut r as isize); r }
    pub fn select(self, r: Range) { self.send(EM_EXSETSEL, 0, &raw const r as isize); }

    pub fn text(self, r: Range) -> String {
        if r.max <= r.min { return String::new(); }
        let mut b = vec![0u16; (r.max - r.min) as usize + 2];
        let mut t = TextRange { range: r, text: b.as_mut_ptr() };
        let n = self.send(EM_GETTEXTRANGE, 0, &raw mut t as isize) as usize;
        String::from_utf16_lossy(&b[..n.min(b.len())])
    }

    /// The whole text as the control counts it: a position is an index. (EM_GETTEXTRANGE shortens tables.)
    pub fn raw(self) -> Vec<u16> {
        #[repr(C)]
        struct GetTextEx { cb: u32, flags: u32, codepage: u32, def: *const u8, used: *mut i32 }
        let mut b = vec![0u16; self.end() as usize + 2];
        let g = GetTextEx { cb: b.len() as u32 * 2, flags: 4, codepage: 1200, def: ptr::null(), used: ptr::null_mut() }; // GT_RAWTEXT
        let n = self.send(EM_GETTEXTEX, &raw const g as usize, b.as_mut_ptr() as isize) as usize;
        b.truncate(n);
        b
    }

    fn format(self) -> CharFormat {
        let mut f: CharFormat = unsafe { std::mem::zeroed() };
        f.cbSize = 116;
        self.send(EM_GETCHARFORMAT, 1, &raw mut f as isize);
        f
    }
    /// All of the selection has this effect.
    pub fn has(self, effect: u32) -> bool { let f = self.format(); f.dwMask & effect != 0 && f.dwEffects & effect != 0 }
    pub fn is_head(self) -> bool { let f = self.format(); f.dwMask & CFM_SIZE != 0 && f.yHeight == HEAD as i32 * 10 }
    pub fn marked(self) -> bool { let f = self.format(); f.dwEffects & BACK == 0 && f.dwMask & BACK != 0 }

    fn set_format(self, mask: u32, f: impl Fn(&mut CharFormat)) {
        let mut c: CharFormat = unsafe { std::mem::zeroed() };
        c.cbSize = 116;
        c.dwMask = mask;
        f(&mut c);
        self.send(EM_SETCHARFORMAT, 1, &raw const c as isize);
    }
    pub fn toggle(self, effect: u32) { let on = !self.has(effect); self.set_format(effect, |f| f.dwEffects = if on { effect } else { 0 }); }
    /// Yellow behind the text, with dark letters so that it reads in both themes; or both gone again.
    pub fn toggle_mark(self) {
        let on = !self.marked();
        self.set_format(BACK | CFM_COLOR, |f| { f.dwEffects = if on { 0 } else { BACK }; f.crBackColor = bgr(0xFFF100); f.crTextColor = bgr(if on { rtf::ON_MARK } else { self.ink }); });
    }
    pub fn color(self, c: Option<u32>) { self.set_format(CFM_COLOR, |f| f.crTextColor = bgr(c.unwrap_or(self.ink))); }
    /// The lines of the selection become headings, or text again.
    pub fn toggle_head(self) {
        let on = !self.is_head();
        let was = self.selection();
        self.select(self.lines(was));
        self.set_format(CFM_SIZE | BOLD, |f| { f.yHeight = if on { HEAD } else { SIZE } as i32 * 10; f.dwEffects = if on { BOLD } else { 0 }; });
        self.select(was);
    }

    pub fn kind(self) -> Kind {
        let mut p = para(0);
        self.send(EM_GETPARAFORMAT, 0, &raw mut p as isize);
        match p.wNumbering { 0 => Kind::Plain, 1 => Kind::Bullet, _ => Kind::Number }
    }
    pub fn toggle_kind(self, k: Kind) {
        let k = if self.kind() == k { Kind::Plain } else { k };
        let mut p = para(0x20 | 0x2000 | 0x4000 | 0x8000 | 1 | 4); // numbering, its style, tab and start, both indents
        p.wNumbering = match k { Kind::Plain => 0, Kind::Bullet => 1, Kind::Number => 2 };
        p.numStart = 1;
        p.numStyle = 0x200; // "1."
        (p.numTab, p.dxOffset) = if k == Kind::Plain { (0, 0) } else { (360, 360) };
        self.send(EM_SETPARAFORMAT, 0, &raw const p as isize);
    }

    /// The selection grown to whole paragraphs (inside a table: of its cell).
    fn lines(self, r: Range) -> Range { grow(&self.raw(), r) }
    fn end(self) -> i32 { let was = self.selection(); self.select(Range { min: 0, max: -1 }); let e = self.selection().max; self.select(was); e }

    /// "☐ " in front of each selected line, or gone where every line has one.
    pub fn toggle_checks(self) {
        let all = self.raw();
        let was = grow(&all, self.selection());
        let t = &all[was.min as usize..was.max as usize];
        let mut starts = vec![0];
        starts.extend(t.iter().enumerate().filter(|c| matches!(*c.1, 13 | 7)).map(|c| c.0 + 1));
        if starts.len() > 1 { starts.retain(|&i| !matches!(t.get(i), Some(0xFFF9 | 0xFFFB))); } // the ends of a table's rows
        let has = |i: usize| matches!(t.get(i), Some(0x2610 | 0x2611));
        let off = starts.iter().all(|&i| has(i));
        for &i in starts.iter().rev() {
            let at = was.min + i as i32;
            if off {
                self.select(Range { min: at, max: at + 1 + (t.get(i + 1) == Some(&32)) as i32 });
                self.insert_text("");
            } else if !has(i) { self.select(Range { min: at, max: at }); self.insert_text("☐ "); }
        }
        if starts.len() == 1 { let e = was.max + if off { -2 } else { 2 }; self.select(Range { min: e.max(was.min), max: e.max(was.min) }); }
    }

    /// Enter in a line with a box: the next line gets one too; in a line of nothing but a box, the box goes.
    pub fn enter_check(self) -> bool {
        let (all, s) = (self.raw(), self.selection());
        let l = grow(&all, s);
        let t = &all[l.min as usize..l.max as usize];
        if s.min != s.max || s.min == l.min || !matches!(t.first(), Some(0x2610 | 0x2611)) || table_at(&all, s.min).is_some() { return false; }
        if t[1..].iter().all(|&c| c == 32) { self.select(l); self.insert_text(""); } else { self.insert_text("\r☐ "); }
        true
    }

    /// The lines that are tasks, in the order of `tasks::find`: those outside of tables.
    pub fn checks(self) -> Vec<Range> {
        let all = self.raw();
        let (mut v, mut at, mut table) = (vec![], 0, false);
        while at <= all.len() {
            let end = all[at..].iter().position(|&c| c == 13).map_or(all.len(), |i| at + i);
            match all.get(at) { Some(0xFFF9) => table = true, Some(0x2610 | 0x2611) if !table => v.push(Range { min: at as i32, max: end as i32 }), _ => {} }
            if all[at..end].contains(&0xFFFB) { table = false; }
            at = end + 1;
        }
        v
    }
    /// The task line the caret is in, as an index of `checks`; a line without a box gets one. None: an empty line or a table.
    pub fn check_here(self) -> Option<usize> {
        let (all, s) = (self.raw(), self.selection());
        let l = grow(&all, Range { min: s.min, max: s.min });
        if table_at(&all, l.min).is_some() || String::from_utf16_lossy(&all[l.min as usize..l.max as usize]).trim().is_empty() { return None; }
        if !matches!(all.get(l.min as usize), Some(0x2610 | 0x2611)) { self.select(Range { min: l.min, max: l.min }); self.insert_text("☐ "); }
        self.checks().iter().position(|r| r.min == l.min)
    }
    pub fn line_text(self, r: Range) -> String { String::from_utf16_lossy(&self.raw()[r.min as usize..r.max as usize]) }

    pub fn set_done(self, l: Range, done: bool) {
        self.select(Range { min: l.min, max: l.min + 1 });
        self.insert_text(if done { "☑" } else { "☐" });
    }
    pub fn set_due(self, l: Range, due: &str) {
        let t = self.raw();
        let mut end = l.max;
        if let Some(i) = t[l.min as usize..l.max as usize].iter().rposition(|&c| c == 0x23F0) {
            // only the mark and its date; words after it stay
            let s = String::from_utf16_lossy(&t[l.min as usize + i..l.max as usize]);
            let n = crate::tasks::mark_len(&s).encode_utf16_len();
            let mut a = l.min + i as i32;
            if a > l.min && t[a as usize - 1] == 32 { a -= 1; }
            self.select(Range { min: a, max: l.min + i as i32 + n });
            self.insert_text("");
            end -= l.min + i as i32 + n - a;
        }
        if !due.is_empty() { self.select(Range { min: end, max: end }); self.insert_text(&format!(" {due}")); }
    }
    pub fn drop_line(self, l: Range) {
        let last = l.max >= self.raw().len() as i32;
        self.select(if last { Range { min: (l.min - 1).max(0), max: l.max } } else { Range { min: l.min, max: l.max + 1 } });
        self.insert_text("");
    }

    /// The table around the caret: (its index in the note, its range, row, column).
    pub fn table_here(self) -> Option<(usize, Range, usize, usize)> { table_at(&self.raw(), self.selection().min) }
    /// Another table in its place, or none; undo brings the old one back.
    pub fn put_table(self, r: Range, t: Option<Table>) {
        self.select(r);
        self.insert_text("");
        if let Some(t) = t { self.insert(&Note { blocks: vec![Block::Table(t)] }); }
    }
    /// The whole text exchanged, unlike `set` so that undo brings the old one back.
    pub fn exchange(self, n: &Note) {
        let at = self.selection().min;
        self.select(Range { min: 0, max: -1 });
        // the last line of an insertion takes the paragraph it lands in: a list needs a line after it
        let mut n = n.clone();
        if matches!(n.blocks.last(), Some(Block::Para(p)) if p.kind != Kind::Plain) { n.blocks.push(Block::Para(Para::default())); }
        self.insert(&n); // one step for undo
        let at = at.min(self.end());
        self.select(Range { min: at, max: at });
    }

    /// A click on ☐ or ☑ turns it over.
    pub fn click_check(self, x: i32, y: i32) -> bool {
        let p = POINT { x, y };
        let near = self.send(EM_CHARFROMPOS, 0, &raw const p as isize) as i32;
        for at in [near, near - 1] {
            if at < 0 { continue; }
            let new = match self.text(Range { min: at, max: at + 1 }).as_str() { "☐" => "☑", "☑" => "☐", _ => continue };
            let pos = |i: i32| { let mut q = POINT { x: 0, y: 0 }; self.send(EM_POSFROMCHAR, &raw mut q as usize, i as isize); q };
            let (a, b) = (pos(at), pos(at + 1));
            if b.y != a.y || x < a.x || x >= b.x { continue; }
            let was = self.selection();
            self.select(Range { min: at, max: at + 1 });
            self.insert_text(new);
            self.select(was);
            return true;
        }
        false
    }
}

trait Utf16Len { fn encode_utf16_len(&self) -> i32; }
impl Utf16Len for str { fn encode_utf16_len(&self) -> i32 { self.encode_utf16().count() as i32 } }

fn grow(all: &[u16], r: Range) -> Range {
    let (a, b) = ((r.min as usize).min(all.len()), (r.max as usize).min(all.len()));
    let min = all[..a].iter().rposition(|&c| matches!(c, 13 | 7)).map_or(0, |i| i + 1);
    let b = if b > a && matches!(all[b - 1], 13 | 7) { b - 1 } else { b };
    let max = all[b..].iter().position(|&c| matches!(c, 13 | 7)).map_or(all.len(), |i| b + i);
    Range { min: min as i32, max: max.max(min) as i32 }
}

/// Rows stand in the raw text as FFF9 CR cell 7 cell 7 FFFB CR; rows with nothing between them are one table.
fn table_at(all: &[u16], at: i32) -> Option<(usize, Range, usize, usize)> {
    let at = at as usize;
    let (mut i, mut k) = (0, 0);
    while i < all.len() {
        if all[i] != 0xFFF9 { i += 1; continue; }
        let (from, mut row, mut found) = (i, 0, None);
        while all.get(i) == Some(&0xFFF9) {
            let end = all[i..].iter().position(|&c| c == 0xFFFB).map_or(all.len(), |e| (i + e + 2).min(all.len()));
            if (i..end).contains(&at) { found = Some((row, all[i..at].iter().filter(|&&c| c == 7).count())); }
            row += 1;
            i = end;
        }
        if let Some((r, c)) = found { return Some((k, Range { min: from as i32, max: i as i32 }, r, c)); }
        k += 1;
    }
    None
}

fn para(mask: u32) -> ParaFormat { let mut p: ParaFormat = unsafe { std::mem::zeroed() }; p.cbSize = 188; p.dwMask = mask; p }

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{rtf::tests::sample, w};
    use std::rc::Rc;
    use windows_sys::Win32::{System::LibraryLoader::LoadLibraryW, UI::WindowsAndMessaging::{CreateWindowExW, ES_MULTILINE, WS_POPUP}};

    /// One test at a time: the control mixes up texts read on several threads at once (the program has one).
    static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());

    /// The control itself, never shown.
    fn rich(ink: u32) -> Rich { unsafe {
        LoadLibraryW(w("Msftedit.dll").as_ptr());
        let h = CreateWindowExW(0, w("RICHEDIT50W").as_ptr(), ptr::null(), WS_POPUP | ES_MULTILINE as u32, 0, 0, 800, 600, ptr::null_mut(), ptr::null_mut(), ptr::null_mut(), ptr::null());
        assert!(!h.is_null());
        let r = Rich { h, ink };
        r.send(EM_EXLIMITTEXT, 0, i32::MAX as isize);
        r.send(EM_AUTOURLDETECT, 1, 0);
        r
    }}

    /// A picture GDI+ made: the control drops one it cannot decode.
    fn real_png() -> Vec<u8> { png_of(40, 30) }
    fn png_of(w: u32, h: u32) -> Vec<u8> {
        let mut d: Vec<u8> = [40u32, w, h, 1 | 32 << 16, 0, 0, 0, 0, 0, 0].iter().flat_map(|n| n.to_le_bytes()).collect();
        d.extend((0..w * h * 4).map(|i| (i * 7 % 251) as u8));
        crate::clip::from_dib(&d).unwrap()
    }

    #[test]
    fn a_note_comes_back_from_the_control_as_it_went_in() {
        let _one = ONE.lock();
        for ink in [0x1F1F1F, 0xEEEEEE] {
            let r = rich(ink);
            let mut n = sample();
            for b in &mut n.blocks { if let Block::Para(p) = b { for x in &mut p.runs { if let Some(i) = &x.img { x.img = Some(Rc::new(Img { data: real_png(), w: 600, h: 450, ..(**i).clone() })); } } } }
            r.set(&n);
            let one = r.get();
            assert_eq!(one.text(), n.text());
            assert_eq!(one.blocks.len(), n.blocks.len(), "{:#?}", one.blocks);
            for (k, (a, b)) in one.blocks.iter().zip(&n.blocks).enumerate() {
                let strip = |b: &Block| match b { Block::Para(p) => Block::Para(Para { runs: p.runs.iter().map(|r| Run { img: None, ..r.clone() }).collect(), ..p.clone() }), t => t.clone() };
                if k != 6 && !matches!(b, Block::Table(_)) { assert_eq!(strip(a), strip(b), "block {k}"); }
            }
            let (i, j) = (one.images().next().unwrap().clone(), n.images().next().unwrap().clone());
            assert_eq!((pixels(&i.data), i.w, i.h), (pixels(&j.data), j.w, j.h));
            // saved and opened again and again: nothing grows, nothing drifts
            let mut last = one;
            for _ in 0..3 { r.set(&last); let again = r.get(); assert_eq!(again, last); last = again; }
        }
    }

    #[test]
    fn the_buttons() {
        let _one = ONE.lock();
        let r = rich(0x1F1F1F);
        r.set(&Note::default());
        assert!(r.get().is_empty());
        r.insert_text("a\rb");
        r.select(Range { min: 0, max: -1 });
        r.toggle(BOLD);
        assert!(r.has(BOLD));
        r.toggle(BOLD);
        assert!(!r.has(BOLD));
        r.toggle_checks();
        assert_eq!(r.get().text(), "☐ a\n☐ b\n");
        r.select(Range { min: 0, max: -1 });
        r.toggle_checks();
        assert_eq!(r.get().text(), "a\nb\n");
        r.select(Range { min: 0, max: -1 });
        r.toggle_kind(Kind::Number);
        assert!(r.get().paras().all(|p| p.kind == Kind::Number));
        r.toggle_kind(Kind::Number);
        assert!(r.get().paras().all(|p| p.kind == Kind::Plain));
        r.select(Range { min: 3, max: 3 });
        r.toggle_head();
        let n = r.get();
        let Block::Para(p) = &n.blocks[1] else { panic!() };
        assert!(p.runs[0].fmt.b && p.runs[0].fmt.size == HEAD);
        assert!(crate::html::body(&n, false).contains("<h2>b</h2>"));
        r.select(Range { min: 0, max: 1 });
        r.toggle_mark();
        assert!(r.marked());
        r.toggle_mark();
        assert_eq!(crate::html::body(&r.get(), false), "<p>a</p><h2>b</h2>");
    }

    #[test]
    fn pictures_keep_their_size() {
        let _one = ONE.lock();
        for (pw, ph, w, h) in [(900, 420, 9000, 4200), (1920, 1080, 10545, 5925), (333, 777, 4995, 11655), (3000, 200, 12000, 795)] {
            let r = rich(0xEEEEEE);
            let i = Img { mime: "image/png", w, h, data: png_of(pw, ph) };
            r.set(&Note { blocks: vec![Block::Para(Para { runs: vec![Run { img: Some(Rc::new(i)), ..Default::default() }], ..Default::default() })] });
            for _ in 0..4 {
                let n = r.get();
                let i = n.images().next().unwrap().clone();
                assert!(i.w.abs_diff(w) <= 15 && i.h.abs_diff(h) <= 15, "{w}x{h} became {}x{}", i.w, i.h);
                r.set(&n);
            }
        }
    }

    #[test]
    fn tables_and_tasks_in_the_control() {
        let _one = ONE.lock();
        use crate::tidy::{Grid, grid, tidy};
        let r = rich(0x1F1F1F);
        let cell = |s: &str| { let mut p = Para::default(); p.push(s, &Fmt::default()); vec![p] };
        let line = |s: &str| Block::Para(cell(s).remove(0));
        let n = Note { blocks: vec![line("题"), Block::Table(Table { rows: vec![vec![cell("☐ a"), cell("b")], vec![cell("c"), cell("d")]], widths: vec![2000, 3000] }), line("☐ 一 ⏰2026-12-30 09:00 后"), line("中"), line("☑ 二")] };
        r.set(&n);
        let c = r.checks();
        assert_eq!(c.iter().map(|&x| r.line_text(x)).collect::<Vec<_>>(), ["☐ 一 ⏰2026-12-30 09:00 后", "☑ 二"]);
        r.set_due(c[0], "⏰2027-01-01 08:00");
        assert_eq!(r.line_text(r.checks()[0]), "☐ 一 后 ⏰2027-01-01 08:00");
        r.set_due(r.checks()[0], "");
        r.set_done(r.checks()[0], true);
        assert_eq!(r.line_text(r.checks()[0]), "☑ 一 后");
        r.drop_line(r.checks()[1]);
        r.drop_line(r.checks()[0]);
        assert_eq!(r.get().text(), "题\n☐ a\nb\nc\nd\n中\n");
        // the caret in "d"
        let d = r.raw().iter().position(|&c| c == 'd' as u16).unwrap() as i32;
        r.select(Range { min: d, max: d });
        let (k, at, row, col) = r.table_here().unwrap();
        assert_eq!((k, row, col), (0, 1, 1));
        let Block::Table(mut t) = r.get().blocks[1].clone() else { panic!() };
        grid(&mut t, row, col, Grid::RowBelow);
        r.put_table(at, Some(t));
        let g = r.get();
        assert!(matches!(&g.blocks[1], Block::Table(t) if t.rows.len() == 3 && t.widths == [2000, 3000]), "{:?}", g.blocks);
        assert_eq!((g.blocks.len(), g.text().as_str()), (3, "题\n☐ a\nb\nc\nd\n\n\n中\n"));
        r.send(EM_UNDO, 0, 0);
        r.send(EM_UNDO, 0, 0);
        assert!(matches!(&r.get().blocks[1], Block::Table(t) if t.rows.len() == 2));
        r.select(Range { min: d, max: d });
        r.put_table(r.table_here().unwrap().1, None);
        assert_eq!(r.get().text(), "题\n中\n");
        // tidy, and back
        r.set(&Note { blocks: vec![line("题目"), line(""), line(""), line("- 一"), line("- 二"), line("x\ty"), line("1\t2"), line("完")] });
        let before = r.get();
        let mut n = r.get();
        tidy(&mut n);
        r.exchange(&n);
        assert_eq!(crate::html::body(&r.get(), false).replace(" style=\"width:150px\"", ""), crate::html::body(&n, false));
        r.send(EM_UNDO, 0, 0);
        assert_eq!(r.get(), before);
        r.set(&Note { blocks: vec![line("- 一"), line("- 二")] });
        let mut n = r.get();
        tidy(&mut n);
        r.exchange(&n);
        assert_eq!(crate::html::body(&r.get(), false), "<ul><li>一</li><li>二</li></ul><p><br></p>");
        // Enter
        r.set(&Note { blocks: vec![line("☐ a")] });
        r.select(Range { min: 3, max: 3 });
        assert!(r.enter_check());
        assert_eq!(r.get().text(), "☐ a\n☐ \n");
        assert!(r.enter_check());
        assert_eq!(r.get().text(), "☐ a\n\n");
        assert!(!r.enter_check());
        r.insert_text("b");
        assert_eq!(r.check_here(), Some(1));
    }
}
