//! RTF <-> `Note`. Reads what RichEdit streams out as UTF-8 (`\urtf1`), writes 7-bit RTF it streams in.

use crate::model::*;
use std::fmt::Write;
use std::rc::Rc;

/// Letters on a highlight without a colour of their own: dark in both themes, and no colour in the file.
pub const ON_MARK: u32 = 0x202020;

fn esc(out: &mut String, s: &str) {
    for c in s.chars() {
        match c {
            '\\' | '{' | '}' => { out.push('\\'); out.push(c); }
            '\n' => out.push_str("\\line "),
            '\t' => out.push_str("\\tab "),
            ' '..='~' => out.push(c),
            _ if (c as u32) < 32 => {}
            _ => for u in c.encode_utf16(&mut [0; 2]) { let _ = write!(out, "\\u{}?", *u as i16); },
        }
    }
}

struct Colors(Vec<u32>);
impl Colors {
    fn id(&mut self, c: u32) -> usize { self.0.iter().position(|&x| x == c).unwrap_or_else(|| { self.0.push(c); self.0.len() - 1 }) + 1 }
}

fn put_runs(out: &mut String, p: &Para, col: &mut Colors, ink: u32) {
    for r in &p.runs {
        let f = &r.fmt;
        out.push_str("{\\f0");
        let _ = write!(out, "\\fs{}\\cf{}", if f.size == 0 { SIZE } else { f.size }, col.id(f.color.unwrap_or(if f.mark.is_some() { ON_MARK } else { ink })));
        if let Some(m) = f.mark { let _ = write!(out, "\\highlight{}", col.id(m)); }
        for (on, w) in [(f.b, "\\b"), (f.i, "\\i"), (f.u, "\\ul"), (f.s, "\\strike")] { if on { out.push_str(w); } }
        out.push(' ');
        if let Some(i) = &r.img {
            let (pw, ph) = pixels(&i.data).unwrap_or((1, 1));
            let blip = if i.mime == "image/png" { "png" } else { "jpeg" };
            let _ = write!(out, "{{\\pict\\{blip}blip\\picw{pw}\\pich{ph}\\picwgoal{}\\pichgoal{} ", i.w, i.h);
            out.reserve(i.data.len() * 2);
            for b in &i.data { for n in [b >> 4, b & 15] { out.push(b"0123456789abcdef"[n as usize] as char); } }
            out.push('}');
        } else if let Some(l) = f.link.as_ref().filter(|l| ***l != *r.text) {
            out.push_str("{\\field{\\*\\fldinst HYPERLINK \"");
            esc(out, l);
            out.push_str("\"}{\\fldrslt ");
            esc(out, &r.text);
            out.push_str("}}");
        } else {
            esc(out, &r.text); // an address standing for itself: RichEdit finds it
        }
        out.push('}');
    }
}

/// `ink` is the colour of text without a colour of its own (the theme's). The last paragraph gets no `\par`: the control
/// ends every text with one, and an inserted piece stays inside the line it lands in.
pub fn write(n: &Note, ink: u32) -> String {
    let (mut o, mut col) = (String::new(), Colors(vec![ink]));
    let mut prev = None;
    for (k, b) in n.blocks.iter().enumerate() {
        match b {
            Block::Para(p) => {
                if prev != Some((p.kind, p.align)) {
                    o.push_str("\\pard\\sa90"); // a little air, as Rich::spacing
                    o.push_str(["", "\\qc", "\\qr"][p.align.min(2) as usize]);
                    match p.kind {
                        Kind::Plain => {}
                        Kind::Bullet => o.push_str("{\\pntext\\f1\\'B7\\tab}{\\*\\pn\\pnlvlblt\\pnf1\\pnindent0{\\pntxtb\\'B7}}\\fi-360\\li360"),
                        Kind::Number => o.push_str("{\\pntext\\f0 1.\\tab}{\\*\\pn\\pnlvlbody\\pnf0\\pnindent0\\pnstart1\\pndec{\\pntxta.}}\\fi-360\\li360"),
                    }
                    o.push(' ');
                } else if p.kind != Kind::Plain {
                    o.push_str(if p.kind == Kind::Bullet { "{\\pntext\\f1\\'B7\\tab}" } else { "{\\pntext\\f0 1.\\tab}" });
                }
                prev = Some((p.kind, p.align));
                put_runs(&mut o, p, &mut col, ink);
                if k + 1 < n.blocks.len() { let _ = writeln!(o, "\\f0\\fs{SIZE}\\cf1\\par"); }
            }
            Block::Table(t) => {
                prev = None;
                let line = col.id(0x808080); // seen in both themes
                let cols = t.rows.iter().map(Vec::len).max().unwrap_or(0);
                for r in &t.rows {
                    o.push_str("\\trowd\\trgaph80\\trpaddl80\\trpaddr80\\trpaddfl3\\trpaddfr3");
                    let mut x = 0;
                    for c in 0..cols {
                        x += t.widths.get(c).copied().filter(|&w| w > 100).unwrap_or(9000 / cols.max(4) as u32);
                        for side in ["t", "l", "b", "r"] { let _ = write!(o, "\\clbrdr{side}\\brdrw10\\brdrs\\brdrcf{line}"); }
                        let _ = write!(o, "\\cellx{x}");
                    }
                    o.push_str("\\pard\\intbl ");
                    for c in 0..cols {
                        for (i, p) in r.get(c).into_iter().flatten().enumerate() {
                            if i > 0 { o.push_str("\\par "); }
                            put_runs(&mut o, p, &mut col, ink);
                        }
                        o.push_str("\\cell ");
                    }
                    o.push_str("\\row\n");
                }
                o.push_str("\\pard ");
            }
        }
    }
    let mut head = String::from("{\\rtf1\\ansi\\deff0\\uc1{\\fonttbl{\\f0\\fnil\\fcharset134 Microsoft YaHei UI;}{\\f1\\fnil\\fcharset2 Symbol;}}{\\colortbl ;");
    for c in &col.0 { let _ = write!(head, "\\red{}\\green{}\\blue{};", c >> 16 & 255, c >> 8 & 255, c & 255); }
    head.push('}');
    let _ = write!(head, "\\f0\\fs{SIZE}\\cf1 ");
    head + &o + "}"
}

#[derive(Clone, Copy, PartialEq)]
enum Dest { Body, Skip, Colors, Inst, Pict }

#[derive(Clone)]
struct State { fmt: Fmt, dest: Dest, uc: usize, field: bool, pict: bool }

#[derive(Default)]
struct Reader { note: Note, cur: Para, cell: Vec<Para>, row: Vec<Vec<Para>>, table: Table, edges: Vec<u32>, intbl: bool }

impl Reader {
    fn end_table(&mut self) {
        if !self.table.rows.is_empty() { self.note.blocks.push(Block::Table(std::mem::take(&mut self.table))); }
    }
    fn end_para(&mut self) {
        let next = Para { kind: self.cur.kind, align: self.cur.align, runs: vec![] };
        let p = std::mem::replace(&mut self.cur, next);
        if self.intbl { self.cell.push(p); } else { self.end_table(); self.note.blocks.push(Block::Para(p)); }
    }
    fn end_cell(&mut self) { self.intbl = true; self.end_para(); let c = std::mem::take(&mut self.cell); self.row.push(c); }
    fn end_row(&mut self) {
        let mut at = 0;
        let w: Vec<u32> = self.edges.iter().map(|&e| { let w = e.saturating_sub(at); at = e; w }).collect();
        if self.table.rows.is_empty() { self.table.widths = w; }
        self.table.rows.push(std::mem::take(&mut self.row));
        self.intbl = false;
    }
}

/// `ink`: the theme's text colour, which means "no colour". So do black and white: they come with text pasted from other
/// programs and would vanish in the other theme.
pub fn read(src: &str, ink: u32) -> Note {
    let s = src.as_bytes();
    let mut r = Reader::default();
    let mut st = State { fmt: Fmt::default(), dest: Dest::Body, uc: 1, field: false, pict: false };
    let mut stack: Vec<State> = vec![];
    let mut colors: Vec<Option<u32>> = vec![];
    let (mut rgb, mut rgb_set) = (0u32, false);
    let mut urls: Vec<String> = vec![];
    let (mut hex, mut mime, mut size, mut scale) = (Vec::<u8>::new(), None, (0u32, 0u32), (100u32, 100u32));
    let mut hi: Option<u16> = None; // first half of a surrogate pair
    let mut bytes: Vec<u8> = vec![]; // \'hh bytes, UTF-8 in this stream
    let (mut i, mut star, mut skip) = (0, false, 0usize);
    macro_rules! text { ($t:expr) => {{ let t: &str = $t; match st.dest {
        Dest::Body => r.cur.push(t, &st.fmt),
        Dest::Inst => if let Some(u) = urls.last_mut() { u.push_str(t) },
        _ => {}
    } }}; }
    while i < s.len() {
        if !bytes.is_empty() && !s[i..].starts_with(b"\\'") { let t = String::from_utf8_lossy(&bytes).into_owned(); bytes.clear(); text!(&t); }
        match s[i] {
            b'{' => { stack.push(st.clone()); st.field = false; st.pict = false; star = false; i += 1; }
            b'}' => {
                if st.pict {
                    let data = std::mem::take(&mut hex);
                    if let Some(m) = mime.take().filter(|_| mime_of(&data).is_some()) {
                        let px = pixels(&data).unwrap_or((1, 1));
                        let w = if size.0 == 0 { px.0 * 15 } else { size.0 } * scale.0 / 100;
                        let h = if size.1 == 0 { px.1 * 15 } else { size.1 } * scale.1 / 100;
                        r.cur.runs.push(Run { text: String::new(), fmt: Fmt::default(), img: Some(Rc::new(Img { mime: m, data, w: w.max(15), h: h.max(15) })) });
                    }
                }
                if st.field { urls.pop(); }
                if let Some(p) = stack.pop() { st = p; }
                star = false;
                i += 1;
            }
            b'\\' => {
                i += 1;
                let Some(&c) = s.get(i) else { break };
                if c == b'\'' {
                    let h = s.get(i + 1..i + 3).and_then(|h| std::str::from_utf8(h).ok()).and_then(|h| u8::from_str_radix(h, 16).ok());
                    i = (i + 3).min(s.len());
                    if skip > 0 { skip -= 1; } else if let Some(b) = h { bytes.push(b); }
                    continue;
                }
                if !c.is_ascii_alphabetic() {
                    i += 1;
                    match c {
                        b'*' => star = true,
                        b'~' => text!(" "),
                        b'_' => text!("-"),
                        b'\\' | b'{' | b'}' => if skip > 0 { skip -= 1 } else { text!(&src[i - 1..i]) },
                        b'\r' | b'\n' => if st.dest == Dest::Body { r.end_para() },
                        _ => {}
                    }
                    continue;
                }
                let a = i;
                while i < s.len() && s[i].is_ascii_alphabetic() { i += 1; }
                let word = &src[a..i];
                let d = i;
                if s.get(i) == Some(&b'-') { i += 1; }
                while i < s.len() && s[i].is_ascii_digit() { i += 1; }
                let num: Option<i32> = src[d..i].parse().ok();
                if s.get(i) == Some(&b' ') { i += 1; }
                let on = num != Some(0);
                let n = num.unwrap_or(0).max(0) as u32;
                if std::mem::take(&mut star) && !matches!(word, "fldinst" | "pn") { st.dest = Dest::Skip; }
                match word {
                    "fonttbl" | "stylesheet" | "info" | "pntext" | "pntxta" | "pntxtb" | "header" | "footer" => st.dest = Dest::Skip,
                    "colortbl" => st.dest = Dest::Colors,
                    "red" => { rgb = rgb & 0x00FFFF | (n & 255) << 16; rgb_set = true; }
                    "green" => { rgb = rgb & 0xFF00FF | (n & 255) << 8; rgb_set = true; }
                    "blue" => { rgb = rgb & 0xFFFF00 | n & 255; rgb_set = true; }
                    // paragraph numbering: its own group, of which only the kind matters
                    "pnlvlblt" => { r.cur.kind = Kind::Bullet; st.dest = Dest::Skip; }
                    "pnlvlbody" => { r.cur.kind = Kind::Number; st.dest = Dest::Skip; }
                    _ if st.dest == Dest::Skip => {}
                    "field" => { st.field = true; urls.push(String::new()); }
                    "fldinst" => st.dest = Dest::Inst,
                    "fldrslt" => {
                        let u = urls.last().map(|u| u.trim().trim_start_matches("HYPERLINK").trim().trim_matches('"').to_string()).unwrap_or_default();
                        st.fmt.link = safe_url(&u).then(|| u.into());
                    }
                    "pict" => { st.dest = Dest::Pict; st.pict = true; hex.clear(); mime = None; size = (0, 0); scale = (100, 100); }
                    "pngblip" => mime = Some("image/png"),
                    "jpegblip" => mime = Some("image/jpeg"),
                    "picwgoal" => size.0 = n,
                    "pichgoal" => size.1 = n,
                    "picscalex" => scale.0 = n.max(1),
                    "picscaley" => scale.1 = n.max(1),
                    "uc" => st.uc = n as usize,
                    "u" => {
                        skip = st.uc;
                        let u = num.unwrap_or(0) as u16;
                        match (hi.take(), u) {
                            (_, 0xD800..=0xDBFF) => hi = Some(u),
                            (Some(h), _) => text!(&String::from_utf16_lossy(&[h, u])),
                            _ => text!(&String::from_utf16_lossy(&[u])),
                        }
                        continue; // keeps `skip` for the stand-in that follows
                    }
                    "par" => r.end_para(),
                    "line" => text!("\n"),
                    "tab" => text!("\t"),
                    "emdash" => text!("—"),
                    "endash" => text!("–"),
                    "lquote" => text!("‘"),
                    "rquote" => text!("’"),
                    "ldblquote" => text!("“"),
                    "rdblquote" => text!("”"),
                    "bullet" => text!("•"),
                    "pard" => { r.cur.kind = Kind::Plain; r.cur.align = 0; r.intbl = false; }
                    "ql" => r.cur.align = 0,
                    "qc" => r.cur.align = 1,
                    "qr" => r.cur.align = 2,
                    "trowd" => { if !r.cur.runs.is_empty() && !r.intbl { r.end_para(); } r.edges.clear(); }
                    "cellx" => r.edges.push(n),
                    "intbl" => r.intbl = true,
                    "cell" => r.end_cell(),
                    "row" => r.end_row(),
                    "plain" => { let l = st.fmt.link.take(); st.fmt = Fmt { link: l, ..Default::default() }; }
                    "b" => st.fmt.b = on,
                    "i" => st.fmt.i = on,
                    "ul" => st.fmt.u = on && st.fmt.link.is_none(), // a link is underlined anyway
                    "ulnone" => st.fmt.u = false,
                    "strike" => st.fmt.s = on,
                    "fs" => st.fmt.size = if n == SIZE as u32 { 0 } else { n.min(400) as u16 },
                    "cf" => st.fmt.color = colors.get(n as usize).copied().flatten().filter(|&c| c != ink && c != ON_MARK && c != 0 && c != 0xFFFFFF && st.fmt.link.is_none()),
                    "highlight" => st.fmt.mark = colors.get(n as usize).copied().flatten(),
                    _ => {}
                }
                skip = 0;
            }
            b'\r' | b'\n' => i += 1,
            c => {
                match st.dest {
                    Dest::Colors => if c == b';' { colors.push(rgb_set.then_some(rgb)); (rgb, rgb_set) = (0, false); },
                    Dest::Pict => {
                        let v = |c: u8| (c as char).to_digit(16).map(|d| d as u8);
                        if let (Some(a), Some(b)) = (v(c), s.get(i + 1).and_then(|&c| v(c))) { hex.push(a << 4 | b); i += 2; continue; }
                    }
                    Dest::Skip => {}
                    _ => {
                        if skip > 0 { skip -= 1; i += src[i..].chars().next().map_or(1, char::len_utf8); continue; }
                        let a = i;
                        while i < s.len() && !matches!(s[i], b'\\' | b'{' | b'}' | b'\r' | b'\n') { i += 1; }
                        text!(&src[a..i]);
                        continue;
                    }
                }
                i += 1;
            }
        }
    }
    if !r.cur.runs.is_empty() { r.end_para(); }
    r.end_table();
    r.note
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn png() -> Vec<u8> {
        let mut d = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x02\0\0\0\x03".to_vec();
        d.extend([8, 2, 0, 0, 0, 1, 2, 3, 4]);
        d
    }

    /// One note with everything a note can hold.
    pub fn sample() -> Note {
        let run = |t: &str, f: Fmt| Run { text: t.into(), fmt: f, img: None };
        let d = Fmt::default;
        let p = |kind, runs| Block::Para(Para { kind, align: 0, runs });
        let cell = |t: &str| vec![Para { runs: vec![run(t, d())], ..Default::default() }];
        Note { blocks: vec![
            p(Kind::Plain, vec![run("显热 = 1.08 × CFM {a\\b}", Fmt { b: true, size: HEAD, ..d() })]),
            p(Kind::Plain, vec![run("看 ", d()), run("https://example.com/a?b=1&c=2", Fmt { link: Some("https://example.com/a?b=1&c=2".into()), ..d() }), run(" 和 ", d()), run("说明", Fmt { link: Some("https://x.com/".into()), ..d() }), run(" 😊", d())]),
            p(Kind::Plain, vec![]),
            p(Kind::Bullet, vec![run("一", Fmt { i: true, u: true, s: true, ..d() })]),
            p(Kind::Bullet, vec![run("二", Fmt { color: Some(0xD13438), mark: Some(0xFFF100), ..d() })]),
            p(Kind::Number, vec![run("a\tb", d())]),
            p(Kind::Plain, vec![Run { img: Some(Rc::new(Img { mime: "image/png", data: png(), w: 1500, h: 2250 })), ..Default::default() }]),
            Block::Table(Table { rows: vec![vec![cell("潜热"), cell("10.6 kW")], vec![cell("总"), cell("26.5")]], widths: vec![1500, 3000] }),
            p(Kind::Plain, vec![run("完", d())]),
        ] }
    }

    #[test]
    fn rtf_keeps_everything() {
        let n = sample();
        let mut got = read(&write(&n, 0x1F1F1F), 0x1F1F1F);
        // an address standing for itself is found again by RichEdit, not by this reader
        if let Block::Para(p) = &mut got.blocks[1] {
            assert_eq!(p.text(), "看 https://example.com/a?b=1&c=2 和 说明 😊");
            got.blocks[1] = n.blocks[1].clone();
        }
        assert_eq!(got, n);
    }

    #[test]
    fn reads_what_richedit_writes() {
        let n = read(concat!("{\\urtf1\\ansi\\ansicpg65535\\deff0\\nouicompat{\\fonttbl{\\f0\\fnil\\fcharset134 Microsoft YaHei UI;}}\r\n{\\colortbl ;\\red255\\green0\\blue0;}\r\n",
            "{\\*\\generator Riched20 10.0.26100}\\viewkind4\\uc1 \r\n\\pard\\f0\\fs22\\lang2052 显热 \\b bold\\b0  \\cf1 red\\cf0  {{\\field{\\*\\fldinst{HYPERLINK https://e.com/a?b=1 }}{\\fldrslt{https://e.com/a?b=1\\ul0\\cf0}}}}\\f0\\fs22\\par\r\n",
            "\r\n\\pard{\\pntext\\f4\\'C2\\'B7\\tab}{\\*\\pn\\pnlvlblt\\pnf4\\pnindent0{\\pntxtb\\'C2\\'B7}}\\fi-360\\li360 item\\par\r\n}"), 0);
        assert_eq!(n.text(), "显热 bold red https://e.com/a?b=1\nitem\n");
        let Block::Para(p) = &n.blocks[0] else { panic!() };
        assert_eq!(p.runs[1].fmt, Fmt { b: true, ..Default::default() });
        assert_eq!(p.runs[3].fmt.color, Some(0xFF0000));
        assert_eq!(p.runs[5].fmt.link.as_deref(), Some("https://e.com/a?b=1"));
        assert!(matches!(&n.blocks[1], Block::Para(p) if p.kind == Kind::Bullet));
    }

    #[test]
    fn broken_input_does_not_panic() {
        let full = write(&sample(), 0);
        for k in (0..full.len()).step_by(7) { read(&full[..k], 0); }
        read("}}}\\u\\'\\'g{\\pict zz}\\cell\\row\\cellx-5\\cf99", 0);
    }
}
