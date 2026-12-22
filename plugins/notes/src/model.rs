//! A note between its two forms: RTF (what the RichEdit control speaks) and HTML (what is on disk and on the phone).
//! Whatever has no place here does not survive a save, so a note never carries scripts or remote content.

use std::rc::Rc;

/// Half points: 11 pt text, 16 pt headings. A run of size 0 has the default size.
pub const SIZE: u16 = 22;
pub const HEAD: u16 = 32;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Kind { #[default] Plain, Bullet, Number }

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Img {
    pub mime: &'static str,
    pub data: Vec<u8>,
    pub w: u32, // shown size in twips (1/1440 inch)
    pub h: u32,
}

#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Fmt {
    pub b: bool,
    pub i: bool,
    pub u: bool,
    pub s: bool,
    pub color: Option<u32>, // 0xRRGGBB
    pub mark: Option<u32>,
    pub size: u16,
    pub link: Option<Rc<str>>,
}

#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Run { pub text: String, pub fmt: Fmt, pub img: Option<Rc<Img>> }

#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Para { pub kind: Kind, pub align: u8, pub runs: Vec<Run> } // align: 0 left, 1 center, 2 right

#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Table { pub rows: Vec<Vec<Vec<Para>>>, pub widths: Vec<u32> } // widths in twips, may be empty

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Block { Para(Para), Table(Table) }

#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Note { pub blocks: Vec<Block> }

impl Para {
    pub fn push(&mut self, text: &str, fmt: &Fmt) {
        if text.is_empty() { return; }
        match self.runs.last_mut() {
            Some(r) if r.img.is_none() && r.fmt == *fmt => r.text.push_str(text),
            _ => self.runs.push(Run { text: text.into(), fmt: fmt.clone(), img: None }),
        }
    }
    pub fn text(&self) -> String { self.runs.iter().map(|r| r.text.as_str()).collect() }
}

impl Note {
    pub fn paras(&self) -> impl Iterator<Item = &Para> {
        self.blocks.iter().flat_map(|b| match b {
            Block::Para(p) => vec![p],
            Block::Table(t) => t.rows.iter().flatten().flatten().collect(),
        })
    }
    pub fn text(&self) -> String { self.paras().map(|p| p.text() + "\n").collect() }
    pub fn images(&self) -> impl Iterator<Item = &Rc<Img>> { self.paras().flat_map(|p| p.runs.iter().filter_map(|r| r.img.as_ref())) }
    pub fn is_empty(&self) -> bool { self.images().next().is_none() && self.text().trim().is_empty() }
}

/// The picture formats a note holds as they are, by their first bytes.
pub fn mime_of(d: &[u8]) -> Option<&'static str> {
    if d.starts_with(b"\x89PNG\r\n\x1a\n") { Some("image/png") } else if d.starts_with(&[0xFF, 0xD8, 0xFF]) { Some("image/jpeg") } else { None }
}

/// Pixel size of a PNG or JPEG, from its header.
pub fn pixels(d: &[u8]) -> Option<(u32, u32)> {
    if mime_of(d)? == "image/png" {
        let at = |i: usize| d.get(i..i + 4).map(|b| u32::from_be_bytes(b.try_into().unwrap()));
        return Some((at(16)?, at(20)?));
    }
    let mut i = 2;
    loop {
        if *d.get(i)? != 0xFF { return None; }
        let m = *d.get(i + 1)?;
        if m == 0xFF { i += 1; continue; }
        let len = u16::from_be_bytes([*d.get(i + 2)?, *d.get(i + 3)?]) as usize;
        if (0xC0..=0xCF).contains(&m) && !matches!(m, 0xC4 | 0xC8 | 0xCC) {
            let two = |k: usize| Some(u16::from_be_bytes([*d.get(k)?, *d.get(k + 1)?]) as u32);
            return Some((two(i + 7)?, two(i + 5)?));
        }
        i += 2 + len.max(2);
    }
}

/// Addresses a click may open; everything else is kept as plain text.
pub fn safe_url(u: &str) -> bool {
    let l = u.trim().to_ascii_lowercase();
    !u.contains(['"', '\r', '\n']) && ["http://", "https://", "mailto:", "ftp://", "tel:", "file:///"].iter().any(|p| l.starts_with(p) && l.len() > p.len())
}

/// Addresses typed as plain text become links (the phone types them; on the computer RichEdit finds them itself).
pub fn linkify(n: &mut Note) {
    let each = |p: &mut Para| {
        for r in std::mem::take(&mut p.runs) {
            if r.img.is_some() || r.fmt.link.is_some() { p.runs.push(r); continue; }
            let mut rest = r.text.as_str();
            while let Some(k) = [rest.find("https://"), rest.find("http://")].into_iter().flatten().min() {
                let len = rest[k..].bytes().take_while(|c| c.is_ascii_graphic() && !b"<>\"'`{}|\\^".contains(c)).count();
                let u = rest[k..k + len].trim_end_matches(['.', ',', ';', ':', '!', '?', ')', ']']);
                p.push(&rest[..k], &r.fmt);
                p.push(u, &Fmt { link: safe_url(u).then(|| u.into()), ..r.fmt.clone() });
                rest = &rest[k + u.len().max(1)..];
            }
            p.push(rest, &r.fmt);
        }
    };
    for b in &mut n.blocks {
        match b { Block::Para(p) => each(p), Block::Table(t) => t.rows.iter_mut().flatten().flatten().for_each(each) }
    }
}

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

pub fn b64(d: &[u8], out: &mut String) {
    out.reserve(d.len().div_ceil(3) * 4);
    for c in d.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for k in 0..4 { out.push(if k > c.len() { '=' } else { B64[(n >> (18 - 6 * k)) as usize & 63] as char }); }
    }
}

pub fn unb64(s: &str) -> Vec<u8> {
    let (mut out, mut acc, mut bits) = (Vec::with_capacity(s.len() / 4 * 3), 0u32, 0);
    for c in s.bytes() {
        let v = match c { b'A'..=b'Z' => c - b'A', b'a'..=b'z' => c - b'a' + 26, b'0'..=b'9' => c - b'0' + 52, b'+' | b'-' => 62, b'/' | b'_' => 63, _ => continue };
        acc = acc << 6 | v as u32;
        bits += 6;
        if bits >= 8 { bits -= 8; out.push((acc >> bits) as u8); acc &= (1 << bits) - 1; }
    }
    out
}

/// A picture's name on the phone's page: its content (FNV-1a), so an unchanged picture is never sent back.
pub fn hash(d: &[u8]) -> String {
    let h = d.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, &b| (h ^ b as u64).wrapping_mul(0x100_0000_01b3));
    format!("{h:016x}{:x}", d.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn base64_both_ways() {
        for n in 0..20u8 {
            let d: Vec<u8> = (0..n).map(|i| i.wrapping_mul(77)).collect();
            let mut s = String::new();
            b64(&d, &mut s);
            assert_eq!(s.len() % 4, 0);
            assert_eq!(unb64(&s), d);
        }
        let mut s = String::new();
        b64(b"Ma", &mut s);
        assert_eq!(s, "TWE=");
    }
    #[test]
    fn typed_addresses_become_links() {
        let mut p = Para::default();
        p.push("看https://a.b/c?d=1，和 http://x.y.", &Fmt::default());
        let mut n = Note { blocks: vec![Block::Para(p)] };
        linkify(&mut n);
        let Block::Para(p) = &n.blocks[0] else { panic!() };
        let v: Vec<(&str, bool)> = p.runs.iter().map(|r| (r.text.as_str(), r.fmt.link.is_some())).collect();
        assert_eq!(v, [("看", false), ("https://a.b/c?d=1", true), ("，和 ", false), ("http://x.y", true), (".", false)]);
        let mut p = Para::default();
        p.push("http:// https://", &Fmt::default());
        linkify(&mut Note { blocks: vec![Block::Para(p)] }); // ends
    }
    #[test]
    fn only_harmless_addresses() {
        assert!(safe_url("https://a.b/c?d=1"));
        assert!(!safe_url("javascript:alert(1)"));
        assert!(!safe_url("file://server/share/x")); // would send the sign-in to that server
        assert!(!safe_url("https://a\"b"));
    }
}
