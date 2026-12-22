//! HTML <-> `Note`. A note on disk is one page with its pictures inside: any browser, on any phone, shows it as it is.

use crate::model::*;
use std::fmt::Write;
use std::rc::Rc;

const GENERATOR: &str = "WinRust Notes";
const CSS: &str = "body{font:15px/1.6 'Microsoft YaHei UI','PingFang SC',system-ui,sans-serif;max-width:860px;margin:24px auto;padding:0 16px;white-space:pre-wrap;overflow-wrap:anywhere;color-scheme:light dark}p,h2{margin:0;min-height:1.6em}h2{font-size:1.45em}ul,ol{margin:0;padding-left:1.6em;white-space:normal}li{white-space:pre-wrap}img{max-width:100%;height:auto}table{border-collapse:collapse;white-space:normal}td{border:1px solid #8888;padding:3px 8px;vertical-align:top;white-space:pre-wrap}";

pub fn esc(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars() { match c { '&' => o.push_str("&amp;"), '<' => o.push_str("&lt;"), '>' => o.push_str("&gt;"), '"' => o.push_str("&quot;"), _ => o.push(c) } }
    o
}

fn is_rule(p: &Para) -> bool { let t = p.text(); p.runs.iter().all(|r| r.img.is_none()) && t.chars().count() >= 10 && t.chars().all(|c| c == '─') }
pub fn rule() -> Para { let mut p = Para::default(); p.push(&"─".repeat(40), &Fmt { color: Some(0x999999), ..Default::default() }); p }

/// `refs`: pictures by name (`i/<hash>`) instead of their bytes, for the phone's page.
fn runs(o: &mut String, p: &Para, head: bool, refs: bool) {
    for r in &p.runs {
        if let Some(i) = &r.img {
            let _ = write!(o, "<img width=\"{}\" height=\"{}\" src=\"", i.w / 15, i.h / 15);
            if refs { let _ = write!(o, "i/{}", hash(&i.data)); } else { let _ = write!(o, "data:{};base64,", i.mime); b64(&i.data, o); }
            o.push_str("\">");
            continue;
        }
        let f = &r.fmt;
        let mut css = String::new();
        if let Some(c) = f.color { let _ = write!(css, "color:#{c:06x};"); }
        if let Some(c) = f.mark { let _ = write!(css, "background-color:#{c:06x};"); if f.color.is_none() { css.push_str("color:#1f1f1f;"); } }
        if f.size != 0 && !head { let _ = write!(css, "font-size:{}pt;", f.size as f32 / 2.0); }
        let tags = [(f.b && !head, "b"), (f.i, "i"), (f.u, "u"), (f.s, "s")];
        if let Some(l) = &f.link { let _ = write!(o, "<a href=\"{}\" target=\"_blank\" rel=\"noopener noreferrer\">", esc(l)); }
        if !css.is_empty() { let _ = write!(o, "<span style=\"{css}\">"); }
        for (on, t) in tags { if on { let _ = write!(o, "<{t}>"); } }
        o.push_str(&esc(&r.text).replace('\n', "<br>"));
        for (on, t) in tags.iter().rev() { if *on { let _ = write!(o, "</{t}>"); } }
        if !css.is_empty() { o.push_str("</span>"); }
        if f.link.is_some() { o.push_str("</a>"); }
    }
}

fn para(o: &mut String, p: &Para, tag: &str, refs: bool) {
    if tag == "p" && is_rule(p) { o.push_str("<hr>"); return; }
    let head = tag == "p" && !p.runs.is_empty() && p.runs.iter().all(|r| r.img.is_none() && r.fmt.b && r.fmt.size == HEAD);
    let tag = if head { "h2" } else { tag };
    let _ = write!(o, "<{tag}{}>", ["", " style=\"text-align:center\"", " style=\"text-align:right\""][p.align.min(2) as usize]);
    runs(o, p, head, refs);
    if p.text().ends_with('\n') || p.runs.is_empty() { o.push_str("<br>"); } // a browser drops the last one
    let _ = write!(o, "</{tag}>");
}

pub fn body(n: &Note, refs: bool) -> String {
    let mut o = String::new();
    let mut open = Kind::Plain;
    let list = |k| match k { Kind::Plain => "", Kind::Bullet => "ul", Kind::Number => "ol" };
    for b in &n.blocks {
        let kind = match b { Block::Para(p) => p.kind, _ => Kind::Plain };
        if kind != open {
            if open != Kind::Plain { let _ = write!(o, "</{}>", list(open)); }
            if kind != Kind::Plain { let _ = write!(o, "<{}>", list(kind)); }
            open = kind;
        }
        match b {
            Block::Para(p) => para(&mut o, p, if kind == Kind::Plain { "p" } else { "li" }, refs),
            Block::Table(t) => {
                o.push_str("<table>");
                for r in &t.rows {
                    o.push_str("<tr>");
                    for (c, cell) in r.iter().enumerate() {
                        match t.widths.get(c) { Some(w) => { let _ = write!(o, "<td style=\"width:{}px\">", w / 15); } None => o.push_str("<td>") }
                        if let [p] = &cell[..] { runs(&mut o, p, false, refs); } else { for p in cell { para(&mut o, p, "p", refs); } }
                        o.push_str("</td>");
                    }
                    o.push_str("</tr>");
                }
                o.push_str("</table>");
            }
        }
    }
    if open != Kind::Plain { let _ = write!(o, "</{}>", list(open)); }
    o
}

/// The file. What the list shows (the snippet) stands in the first bytes, so listing a folder never reads the pictures.
pub fn page(n: &Note, title: &str) -> String {
    let text: Vec<String> = n.paras().map(|p| p.text().split_whitespace().collect::<Vec<_>>().join(" ")).filter(|t| !t.is_empty()).collect();
    let snip: String = text.iter().skip(1).filter(|t| !t.starts_with('─')).map(String::as_str).collect::<Vec<_>>().join(" ").chars().take(80).collect();
    format!("<!DOCTYPE html>\n<html><head><meta charset=\"utf-8\"><meta name=\"generator\" content=\"{GENERATOR}\"><meta name=\"description\" content=\"{}\"><meta name=\"viewport\" content=\"width=device-width,initial-scale=1\"><meta http-equiv=\"Content-Security-Policy\" content=\"default-src 'none';img-src data:;style-src 'unsafe-inline'\"><title>{}</title><style>{CSS}</style></head>\n<body>{}</body></html>\n", esc(&snip), esc(title), body(n, false))
}

/// (title, snippet) from the first bytes of a file; None = not a note of ours.
pub fn head(s: &str) -> Option<(String, String)> {
    let part = |a: &str, z: &str| s.split_once(a).and_then(|(_, r)| r.split_once(z)).map(|(v, _)| unesc(v)).unwrap_or_default();
    s.contains(&format!("name=\"generator\" content=\"{GENERATOR}\"")).then(|| (part("<title>", "</title>"), part("name=\"description\" content=\"", "\"")))
}

/// The words of a page, for the search: tags go, pictures with them.
pub fn plain(s: &str) -> String {
    let mut o = String::new();
    let mut rest = s.split_once("<body>").map_or(s, |x| x.1);
    while let Some(k) = rest.find('<') {
        o.push_str(&rest[..k]);
        let Some(e) = rest[k..].find('>') else { return unesc(&o) };
        if rest[k..].starts_with("</p") || rest[k..].starts_with("</li") || rest[k..].starts_with("</td") { o.push(' '); }
        rest = &rest[k + e + 1..];
    }
    o.push_str(rest);
    unesc(&o)
}

pub fn unesc(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(k) = rest.find('&') {
        o.push_str(&rest[..k]);
        rest = &rest[k..];
        let end = rest.bytes().take(12).position(|b| b == b';');
        let c = end.and_then(|e| match &rest[1..e] {
            "amp" => Some('&'), "lt" => Some('<'), "gt" => Some('>'), "quot" => Some('"'), "apos" => Some('\''), "nbsp" => Some(' '),
            "mdash" => Some('—'), "ndash" => Some('–'), "hellip" => Some('…'), "middot" => Some('·'), "times" => Some('×'), "deg" => Some('°'), "copy" => Some('©'),
            "lsquo" => Some('‘'), "rsquo" => Some('’'), "ldquo" => Some('“'), "rdquo" => Some('”'), "bull" => Some('•'),
            n => n.strip_prefix('#').and_then(|n| match n.strip_prefix(['x', 'X']) { Some(h) => u32::from_str_radix(h, 16).ok(), None => n.parse().ok() }).and_then(char::from_u32),
        });
        match (c, end) {
            (Some(c), Some(e)) => { o.push(if c == '\u{a0}' { ' ' } else { c }); rest = &rest[e + 1..]; }
            _ => { o.push('&'); rest = &rest[1..]; }
        }
    }
    o.push_str(rest);
    o.replace('\u{a0}', " ")
}

/// Where the markup comes from: our own file or page (spaces count, looks are kept), or a web page on the clipboard.
#[derive(Clone, Copy, PartialEq)]
pub enum From { Note, Web }

type Attrs<'a> = Vec<(String, &'a str)>;

/// Next tag at `s[0] == '<'`: name (with '/' for an end tag), attributes, length.
fn tag(s: &str) -> Option<(String, Attrs<'_>, usize)> {
    let b = s.as_bytes();
    let mut i = 1;
    if b.get(i) == Some(&b'/') { i += 1; }
    if !b.get(i)?.is_ascii_alphabetic() { return None; }
    while i < b.len() && !matches!(b[i], b'>' | b'/' | b' ' | b'\t' | b'\r' | b'\n') { i += 1; }
    let name = s[1..i].to_ascii_lowercase();
    let mut at = vec![];
    loop {
        while i < b.len() && (b[i].is_ascii_whitespace() || b[i] == b'/') { i += 1; }
        if i >= b.len() || b[i] == b'>' { break; }
        let a = i;
        while i < b.len() && !matches!(b[i], b'=' | b'>' | b'/') && !b[i].is_ascii_whitespace() { i += 1; }
        if i == a { i += 1; continue; } // a stray '='
        let key = s[a..i].to_ascii_lowercase();
        while i < b.len() && b[i].is_ascii_whitespace() { i += 1; }
        let mut val = "";
        if b.get(i) == Some(&b'=') {
            i += 1;
            while i < b.len() && b[i].is_ascii_whitespace() { i += 1; }
            match b.get(i) {
                Some(&q @ (b'"' | b'\'')) => {
                    let e = s[i + 1..].find(q as char).map_or(s.len(), |e| i + 1 + e);
                    val = &s[i + 1..e];
                    i = (e + 1).min(s.len());
                }
                _ => { let a = i; while i < b.len() && b[i] != b'>' && !b[i].is_ascii_whitespace() { i += 1; } val = &s[a..i]; }
            }
        }
        at.push((key, val));
    }
    Some((name, at, (i + 1).min(s.len())))
}

fn color(v: &str) -> Option<u32> {
    let v = v.trim();
    if let Some(h) = v.strip_prefix('#') {
        return match h.len() { 6 => u32::from_str_radix(h, 16).ok(), 3 => u32::from_str_radix(h, 16).ok().map(|n| ((n >> 8 & 15) * 0x110000) | ((n >> 4 & 15) * 0x1100) | ((n & 15) * 0x11)), _ => None };
    }
    let p: Vec<u32> = v.strip_prefix("rgb(")?.strip_suffix(')')?.split(',').filter_map(|n| n.trim().parse().ok()).collect();
    match p[..] { [r, g, b] if r < 256 && g < 256 && b < 256 => Some(r << 16 | g << 8 | b), _ => None }
}

fn style(css: &str, f: &mut Fmt, from: From) {
    for (k, v) in unesc(css).split(';').filter_map(|d| d.split_once(':')) {
        let (k, v) = (k.trim().to_ascii_lowercase(), v.trim().to_ascii_lowercase());
        match k.as_str() {
            "font-weight" => f.b = v.starts_with("bold") || v.parse::<u32>().is_ok_and(|n| n >= 600),
            "font-style" => f.i = v == "italic",
            "text-decoration" | "text-decoration-line" => { f.u |= v.contains("underline") && f.link.is_none(); f.s |= v.contains("line-through"); }
            _ if from == From::Web => {} // a page's colours and sizes fit that page
            "color" => f.color = color(&v).filter(|&c| c != 0 && c != 0xFFFFFF && c != 0x1F1F1F),
            "background-color" | "background" => f.mark = color(&v),
            "font-size" => {
                let half = v.strip_suffix("pt").and_then(|n| n.trim().parse::<f32>().ok()).map(|n| n * 2.0);
                if let Some(h) = half { f.size = if h as u16 == SIZE { 0 } else { h.clamp(8.0, 400.0) as u16 }; }
            }
            _ => {}
        }
    }
}

struct Builder<'a> {
    note: Note, cur: Para, block: bool, from: From, space: bool,
    lists: Vec<Kind>, tables: usize, table: Table, cell: Option<Vec<Para>>, span: Vec<(usize, usize)>, // (column, rows left) taken from above
    image: &'a dyn Fn(&str) -> Option<Vec<u8>>,
}

impl Builder<'_> {
    fn end(&mut self) {
        let own = self.block && self.from == From::Note;
        self.block = false;
        self.space = false;
        let kind = self.lists.last().copied().unwrap_or_default();
        let mut p = std::mem::take(&mut self.cur);
        // the last <br> of a block only holds it open
        if let Some(r) = p.runs.last_mut().filter(|r| r.text.ends_with('\n')) { r.text.pop(); }
        p.runs.retain(|r| r.img.is_some() || !r.text.is_empty());
        if self.from == From::Web { if let Some(r) = p.runs.last_mut().filter(|r| r.img.is_none()) { r.text.truncate(r.text.trim_end_matches(' ').len()); } }
        if p.runs.is_empty() && !own { return; }
        match &mut self.cell { Some(c) => c.push(p), None => { p.kind = kind; self.note.blocks.push(Block::Para(p)); } }
    }
    fn text(&mut self, t: &str, f: &Fmt) {
        if self.tables > 0 && self.cell.is_none() { return; }
        // a line feed inside a paragraph is one the phone's browser typed; between blocks it is only the file's layout
        if self.from == From::Note { return self.cur.push(&t.replace('\r', "").replace('\n', if self.block || self.cell.is_some() { "\n" } else { "" }), f); }
        let mut o = String::new();
        for c in t.chars() {
            if matches!(c, ' ' | '\t' | '\r' | '\n') {
                if !self.space && !(self.cur.runs.is_empty() && o.is_empty()) { o.push(' '); }
                self.space = true;
            } else { o.push(c); self.space = false; }
        }
        self.cur.push(&o, f);
    }
    fn end_cell(&mut self, cols: usize, rows: usize) {
        self.block = false;
        self.end();
        let Some(mut c) = self.cell.take() else { return };
        if c.is_empty() { c.push(Para::default()); }
        let Some(row) = self.table.rows.last_mut() else { return };
        let at = row.len();
        row.push(c);
        for _ in 1..cols.clamp(1, 60) { row.push(vec![Para::default()]); }
        if rows > 1 { for k in 0..cols.clamp(1, 60) { self.span.push((at + k, rows)); } }
    }
    fn fill_spans(&mut self) {
        let Some(row) = self.table.rows.last_mut() else { return };
        while self.span.iter().any(|&(c, n)| c == row.len() && n > 0) { row.push(vec![Para::default()]); }
    }
}

/// `image`: the bytes behind a picture that is not a `data:` one (a name on the phone's page, a local file); None leaves it out.
pub fn read(src: &str, from: From, image: &dyn Fn(&str) -> Option<Vec<u8>>) -> Note {
    let mut b = Builder { note: Note::default(), cur: Para::default(), block: false, from, space: false, lists: vec![], tables: 0, table: Table::default(), cell: None, span: vec![], image };
    let mut open: Vec<(String, Fmt)> = vec![]; // elements that change the look, with the look before them
    let (mut f, mut i, mut spans) = (Fmt::default(), 0, (1, 1));
    while i < src.len() {
        let rest = &src[i..];
        if !rest.starts_with('<') {
            let e = rest.find('<').unwrap_or(rest.len());
            b.text(&unesc(&rest[..e]), &f);
            i += e;
            continue;
        }
        if rest.starts_with("<!--") { i += rest.find("-->").map_or(rest.len(), |e| e + 3); continue; }
        if rest.starts_with("<!") || rest.starts_with("<?") { i += rest.find('>').map_or(rest.len(), |e| e + 1); continue; }
        let Some((name, at, len)) = tag(rest) else { b.text("<", &f); i += 1; continue };
        i += len;
        let attr = |k: &str| at.iter().find(|a| a.0 == k).map(|a| a.1);
        match name.as_str() {
            "script" | "style" | "head" | "title" | "noscript" | "svg" | "template" | "iframe" | "object" | "textarea" | "select" => {
                // the lookup is ASCII-only, so byte positions stay those of `src`
                let end = format!("</{name}");
                let tail = &src.as_bytes()[i..];
                let k = tail.windows(end.len()).position(|w| w.eq_ignore_ascii_case(end.as_bytes()));
                i = k.map_or(src.len(), |k| i + k + src[i + k..].find('>').map_or(0, |e| e + 1).max(end.len())).min(src.len());
                continue;
            }
            "br" => { b.cur.push("\n", &f); b.space = true; }
            "hr" => { b.end(); if b.cell.is_none() { b.note.blocks.push(Block::Para(rule())); } }
            "img" => {
                let src = attr("src").map(unesc).unwrap_or_default();
                let data = match src.strip_prefix("data:").and_then(|d| d.split_once(";base64,")) { Some((_, d)) => Some(unb64(d)), None => (b.image)(&src) };
                if let Some((m, d)) = data.and_then(|d| Some((mime_of(&d)?, d))) {
                    let px = pixels(&d).unwrap_or((100, 100));
                    let n = |k: &str| attr(k).and_then(|v| v.trim_end_matches("px").parse::<f32>().ok()).map(|v| v as u32).filter(|&v| v > 0 && v < 20000);
                    let (w, h) = match (n("width"), n("height")) {
                        (Some(w), Some(h)) => (w, h),
                        (Some(w), None) => (w, (w as u64 * px.1 as u64 / px.0.max(1) as u64) as u32),
                        _ => { let w = px.0.clamp(1, 640); (w, (w as u64 * px.1 as u64 / px.0.max(1) as u64) as u32) }
                    };
                    b.cur.runs.push(Run { img: Some(Rc::new(Img { mime: m, data: d, w: w.max(1) * 15, h: h.max(1) * 15 })), ..Default::default() });
                    b.space = false;
                }
            }
            "ul" | "ol" => { b.end(); b.lists.push(if name == "ul" { Kind::Bullet } else { Kind::Number }); }
            "/ul" | "/ol" => { b.block = false; b.end(); b.lists.pop(); }
            "table" => { b.end(); b.tables += 1; if b.tables == 1 { b.table = Table::default(); b.span.clear(); } }
            "/table" if b.tables > 0 => {
                b.tables -= 1;
                if b.tables == 0 {
                    b.end_cell(spans.0, spans.1);
                    let mut t = std::mem::take(&mut b.table);
                    t.rows.retain(|r| !r.is_empty());
                    if t.widths.len() != t.rows.iter().map(Vec::len).max().unwrap_or(0) { t.widths.clear(); }
                    if !t.rows.is_empty() { b.note.blocks.push(Block::Table(t)); }
                }
            }
            "tr" if b.tables == 1 => { b.end_cell(spans.0, spans.1); for s in &mut b.span { s.1 = s.1.saturating_sub(1); } b.table.rows.push(vec![]); b.fill_spans(); }
            "td" | "th" if b.tables == 1 => {
                b.end_cell(spans.0, spans.1);
                if b.table.rows.is_empty() { b.table.rows.push(vec![]); }
                b.fill_spans();
                let n = |k: &str| attr(k).and_then(|v| v.trim().parse::<usize>().ok()).unwrap_or(1);
                spans = (n("colspan"), n("rowspan"));
                let w = attr("style").and_then(|s| s.strip_prefix("width:")).and_then(|s| s.split("px").next()).and_then(|s| s.parse::<f32>().ok());
                if b.table.rows.len() == 1 { if let Some(w) = w { b.table.widths.push(w as u32 * 15); } }
                b.cell = Some(vec![]);
            }
            "/td" | "/th" if b.tables == 1 => b.end_cell(spans.0, spans.1),
            "p" | "div" | "li" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "blockquote" | "pre" | "section" | "article" | "header" | "footer" | "dt" | "dd" | "tr" | "figure" => {
                b.block = false;
                b.end();
                b.block = true;
                let head = matches!(name.as_str(), "h1" | "h2" | "h3");
                open.push((name, f.clone()));
                if head { f.b = true; f.size = HEAD; }
                if let Some(s) = attr("style") {
                    if !head { style(s, &mut f, from); }
                    if s.contains("text-align:center") || s.contains("text-align: center") { b.cur.align = 1; }
                    if s.contains("text-align:right") || s.contains("text-align: right") { b.cur.align = 2; }
                }
            }
            "b" | "strong" | "i" | "em" | "u" | "ins" | "s" | "del" | "strike" | "a" | "span" | "font" | "mark" | "code" => {
                open.push((name.clone(), f.clone()));
                match name.as_str() {
                    "b" | "strong" => f.b = true,
                    "i" | "em" => f.i = true,
                    "u" | "ins" => f.u = f.link.is_none(),
                    "s" | "del" | "strike" => f.s = true,
                    "mark" => f.mark = Some(0xFFF100),
                    "a" => f.link = attr("href").map(unesc).filter(|u| safe_url(u)).map(|u| u.trim().into()),
                    _ => {}
                }
                if let Some(s) = attr("style") { style(s, &mut f, from); }
                if let Some(c) = attr("color").and_then(color).filter(|_| from == From::Note) { f.color = Some(c); }
            }
            _ => if let Some(n) = name.strip_prefix('/') {
                if let Some(k) = open.iter().rposition(|o| o.0 == n) {
                    f = open[k].1.clone();
                    open.truncate(k);
                    if !matches!(n, "b" | "strong" | "i" | "em" | "u" | "ins" | "s" | "del" | "strike" | "a" | "span" | "font" | "mark" | "code") { b.end(); }
                }
            },
        }
    }
    b.block = false;
    b.end();
    b.note
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rtf::tests::sample;

    fn note(s: &str) -> Note { read(s, From::Note, &|_| None) }
    fn web(s: &str) -> Note { read(s, From::Web, &|_| None) }

    #[test]
    fn html_keeps_everything() {
        let n = sample();
        assert_eq!(note(&page(&n, "x")), n);
    }

    #[test]
    fn the_phone_gets_names_and_gives_them_back() {
        let n = sample();
        let pic = n.images().next().unwrap().data.clone();
        let sent = body(&n, true);
        assert!(!sent.contains("data:"));
        assert_eq!(read(&sent, From::Note, &|s| (s == format!("i/{}", hash(&pic))).then(|| pic.clone())), n);
    }

    #[test]
    fn head_and_words_without_the_pictures() {
        let p = page(&sample(), "a<b");
        let (t, snip) = head(&p[..1200]).unwrap();
        assert_eq!(t, "a<b");
        assert!(snip.starts_with("看 https://example.com/a?b=1&c=2"));
        let w = plain(&p);
        assert!(w.contains("显热") && w.contains("10.6 kW") && !w.contains("base64"));
        assert!(head("<html><title>x</title>").is_none());
    }

    #[test]
    fn nothing_active_survives() {
        let n = note("<p onclick=\"x()\">a<script>alert('</p>')</script><a href=\"javascript:x\">b</a><img src=x onerror=y><iframe src=z>q</iframe></p>");
        let p = page(&n, "<t>");
        assert_eq!(n.text(), "ab\n");
        for bad in ["script>", "onclick", "onerror", "javascript", "iframe", "<t>"] { assert!(!p.contains(bad), "{bad}"); }
    }

    #[test]
    fn a_web_page_loses_its_layout_not_its_links() {
        let n = web("<html><body>\r\n<!--StartFragment--><div><h1>T</h1>\n  <p>one  <strong>two</strong>\n three <a href='https://a.b/?x=1&amp;y=2'>go</a></p><div></div></div><!--EndFragment--></body></html>");
        assert_eq!(n.text(), "T\none two three go\n");
        let Block::Para(p) = &n.blocks[1] else { panic!() };
        assert_eq!(p.runs.last().unwrap().fmt.link.as_deref(), Some("https://a.b/?x=1&y=2"));
    }

    #[test]
    fn what_a_phone_types() {
        let n = note("<p>一</p><div>二&nbsp;&nbsp;三</div><div><br></div><div>四<br>五</div>");
        assert_eq!(n.text(), "一\n二  三\n\n四\n五\n");
        assert_eq!(n.blocks.len(), 4);
    }

    #[test]
    fn merged_cells_keep_the_columns() {
        let n = web("<table><tr><td rowspan=2>a</td><td colspan=2>b</td></tr><tr><td>c</td><td>d</td></tr></table>");
        let Block::Table(t) = &n.blocks[0] else { panic!() };
        let rows: Vec<Vec<String>> = t.rows.iter().map(|r| r.iter().map(|c| c.iter().map(Para::text).collect()).collect()).collect();
        assert_eq!(rows, [["a", "b", ""], ["", "c", "d"]]);
    }

    #[test]
    fn broken_input_does_not_panic() {
        let p = page(&sample(), "x");
        for k in (0..p.len()).filter(|&k| p.is_char_boundary(k)).step_by(5) { note(&p[..k]); web(&p[k..]); }
        note("<<a <p =x='<td></table></ul></p>&&#xffffffff;&#;");
    }
}
