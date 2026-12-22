//! One press tidies a note's layout: the words stay, only spaces, blank lines, list marks, sizes and tables change.

use crate::{html, model::*};

/// Drops the first `n` characters.
pub fn cut(p: &mut Para, mut n: usize) {
    for r in &mut p.runs {
        if n == 0 || r.img.is_some() { break; }
        let k = r.text.chars().count().min(n);
        r.text = r.text.chars().skip(k).collect();
        n -= k;
    }
    p.runs.retain(|r| r.img.is_some() || !r.text.is_empty());
}

fn has_img(p: &Para) -> bool { p.runs.iter().any(|r| r.img.is_some()) }
fn blank(p: &Para) -> bool { !has_img(p) && p.text().trim().is_empty() }
fn is_check(t: &str) -> bool { t.starts_with(['☐', '☑']) }

fn trim(p: &mut Para) {
    for r in &mut p.runs { if r.img.is_none() { r.text = r.text.replace('\u{a0}', " "); } }
    if p.runs.first().is_some_and(|r| r.img.is_none()) { let t = p.text(); cut(p, t.chars().take_while(|c| c.is_whitespace()).count()); }
    while let Some(r) = p.runs.last_mut().filter(|r| r.img.is_none()) {
        r.text.truncate(r.text.trim_end().len());
        if r.text.is_empty() { p.runs.pop(); } else { break; }
    }
}

/// "3. x", "3、x", "(3) x" -> (3, characters to drop); a number like 1.08 is none.
fn number(t: &str) -> Option<(u32, usize)> {
    let open = t.starts_with(['(', '（']) as usize;
    let d: String = t.chars().skip(open).take_while(char::is_ascii_digit).collect();
    if d.is_empty() || d.len() > 3 { return None; }
    let mut rest = t.chars().skip(open + d.len());
    let c = rest.next()?;
    if !(if open == 1 { matches!(c, ')' | '）') } else { matches!(c, '.' | '、' | ')' | '）' | '．') }) { return None; }
    let after: String = rest.collect();
    if c == '.' && after.starts_with(|c: char| c.is_ascii_digit()) || after.trim().is_empty() { return None; }
    Some((d.parse().ok()?, open + d.len() + 1 + after.chars().take_while(|c| c.is_whitespace()).count()))
}

fn head(p: &mut Para) {
    p.kind = Kind::Plain;
    for r in &mut p.runs { if r.img.is_none() { (r.fmt.size, r.fmt.b) = (HEAD, true); } }
}

/// What the start of a line stands for, typed by hand or pasted from a chat.
fn marks(p: &mut Para) {
    if p.kind != Kind::Plain || has_img(p) { return; }
    let t = p.text();
    if t.chars().count() >= 3 && ['-', '—', '=', '*', '_', '─'].iter().any(|&c| t.chars().all(|x| x == c)) { *p = html::rule(); return; }
    for (m, to) in [("[ ]", "☐"), ("[]", "☐"), ("□", "☐"), ("☐", "☐"), ("[x]", "☑"), ("[X]", "☑"), ("✓", "☑"), ("✔", "☑"), ("√", "☑"), ("☑", "☑"), ("☒", "☑")] {
        // "- [ ] x" too
        let lead = if t.starts_with("- ") && t[2..].starts_with(m) { 2 } else { 0 };
        let Some(rest) = t[lead..].strip_prefix(m) else { continue };
        if m == "√" && !rest.starts_with(' ') { continue; } // a square root
        cut(p, lead + m.chars().count() + rest.chars().take_while(|c| c.is_whitespace()).count());
        let fmt = p.runs.first().map(|r| r.fmt.clone()).filter(|f| f.link.is_none()).unwrap_or_default();
        p.runs.insert(0, Run { text: format!("{to} "), fmt: Fmt { u: false, s: false, ..fmt }, img: None });
        let runs = std::mem::take(&mut p.runs);
        for r in runs { if r.img.is_some() { p.runs.push(r); } else { p.push(&r.text, &r.fmt); } }
        return;
    }
    let n = t.chars().take_while(|&c| c == '#').count();
    if (1..=4).contains(&n) && t[n..].starts_with(' ') { cut(p, n); trim(p); return head(p); }
    let dot = if t.starts_with("- ") || t.starts_with("* ") || t.starts_with("– ") { 2 } else if t.starts_with(['•', '●', '▪', '·', '◆', '■']) { 1 } else { 0 };
    if dot > 0 { cut(p, dot); trim(p); p.kind = Kind::Bullet; return; }
    let c = t.chars().take_while(|c| "一二三四五六七八九十".contains(*c)).count();
    if c > 0 && t.chars().nth(c) == Some('、') && t.chars().count() <= 30 && !t.ends_with(['。', '；', '，', ';', ',']) { head(p); }
}

/// The cells of a line of text: between tabs, or a row as Markdown writes it.
fn cells(p: &Para) -> Option<(bool, Vec<Vec<Para>>)> {
    if p.kind != Kind::Plain || has_img(p) { return None; }
    let t = p.text();
    let pipe = t.starts_with('|') && t.ends_with('|') && t.chars().filter(|&c| c == '|').count() > 2;
    if !pipe && !t.trim().contains('\t') { return None; }
    let mut v = vec![Para::default()];
    for r in &p.runs {
        for (i, s) in r.text.split(if pipe { '|' } else { '\t' }).enumerate() {
            if i > 0 { v.push(Para::default()); }
            v.last_mut().unwrap().push(s, &Fmt { size: 0, ..r.fmt.clone() });
        }
    }
    if pipe { v.pop(); v.remove(0); }
    v.iter_mut().for_each(trim);
    Some((pipe, v.into_iter().map(|p| vec![p]).collect()))
}

pub fn tidy(n: &mut Note) {
    let mut paras: Vec<Block> = std::mem::take(&mut n.blocks);
    for b in &mut paras {
        match b {
            Block::Para(p) => {
                trim(p);
                // text pasted from elsewhere brings every size there is: a line is a heading or it is text
                let big = !blank(p) && !has_img(p) && p.runs.iter().all(|r| r.fmt.size >= 28) && p.text().chars().count() <= 60;
                for r in &mut p.runs { r.fmt.size = 0; }
                if big { head(p); } else { marks(p); }
            }
            Block::Table(t) => {
                let cols = t.rows.iter().map(Vec::len).max().unwrap_or(0);
                for r in &mut t.rows {
                    r.resize(cols, vec![Para::default()]);
                    for c in r {
                        for p in c.iter_mut() { trim(p); for r in &mut p.runs { r.fmt.size = 0; } }
                        while c.len() > 1 && blank(&c[c.len() - 1]) { c.pop(); }
                    }
                }
                t.rows.retain(|r| !r.iter().flatten().all(blank));
                let sum: u32 = t.widths.iter().sum();
                if sum > 9600 { for w in &mut t.widths { *w = (*w as u64 * 9600 / sum as u64) as u32; } }
            }
        }
    }
    paras.retain(|b| !matches!(b, Block::Table(t) if t.rows.is_empty()));

    // 1. 2. 3. in a row, blank lines between them or not
    let at: Vec<usize> = (0..paras.len()).filter(|&i| !matches!(&paras[i], Block::Para(p) if blank(p))).collect();
    let num = |i: usize| match &paras[i] { Block::Para(p) if p.kind == Kind::Plain && !has_img(p) && p.runs.iter().all(|r| r.fmt.size == 0) => number(&p.text()), _ => None };
    let mut list: Vec<(usize, usize)> = vec![];
    let mut k = 0;
    while k < at.len() {
        let mut e = k;
        while e < at.len() && num(at[e]).is_some_and(|x| x.0 as usize == e - k + 1) { e += 1; }
        if e - k >= 2 { list.extend(at[k..e].iter().map(|&i| (i, num(i).unwrap().1))); }
        k = e.max(k + 1);
    }
    for (i, c) in list { if let Block::Para(p) = &mut paras[i] { cut(p, c); p.kind = Kind::Number; } }

    // lines of cells become a table; blank lines: none at the ends or inside a list, else one
    let mut it = paras.into_iter().peekable();
    let mut gap = false;
    while let Some(b) = it.next() {
        if matches!(&b, Block::Para(p) if blank(p)) { gap = true; continue; }
        if let Block::Para(p) = &b && let Some((pipe, first)) = cells(p) {
            let mut rows = vec![first];
            while let Some(Block::Para(q)) = it.peek() {
                match cells(q) { Some((x, c)) if x == pipe && c.len() == rows[0].len() => { rows.push(c); it.next(); } _ => break }
            }
            if rows.len() >= 2 {
                rows.retain(|r| !r.iter().flatten().all(|p| { let t = p.text(); t.contains('-') && t.chars().all(|c| matches!(c, '-' | ':' | ' ')) }));
                add(&mut n.blocks, Block::Table(Table { rows, widths: vec![] }), &mut gap);
                continue;
            }
            add(&mut n.blocks, b, &mut gap);
            continue;
        }
        add(&mut n.blocks, b, &mut gap);
    }
    // the first line is the title
    if let Some(Block::Para(p)) = n.blocks.first_mut() {
        let t = p.text();
        if p.kind == Kind::Plain && !has_img(p) && !is_check(&t) && !t.starts_with('─') && t.chars().count() <= 40 { head(p); }
    }
}

fn add(v: &mut Vec<Block>, b: Block, gap: &mut bool) {
    let item = |b: &Block| match b { Block::Para(p) if p.kind != Kind::Plain => Some(p.kind), Block::Para(p) if is_check(&p.text()) => Some(Kind::Plain), _ => None };
    let same = v.last().is_some_and(|l| item(l).is_some() && item(l) == item(&b));
    if *gap && !same && !v.is_empty() { v.push(Block::Para(Para::default())); }
    *gap = false;
    v.push(b);
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Grid { RowAbove, RowBelow, ColLeft, ColRight, DropRow, DropCol }

/// false: nothing of the table is left.
pub fn grid(t: &mut Table, r: usize, c: usize, op: Grid) -> bool {
    let cols = t.rows.iter().map(Vec::len).max().unwrap_or(0);
    for x in &mut t.rows { x.resize(cols, vec![Para::default()]); }
    let (r, c) = (r.min(t.rows.len().saturating_sub(1)), c.min(cols.saturating_sub(1)));
    let empty = || vec![Para::default()];
    match op {
        Grid::RowAbove | Grid::RowBelow => t.rows.insert(r + (op == Grid::RowBelow) as usize, vec![empty(); cols]),
        Grid::DropRow => { t.rows.remove(r); }
        Grid::ColLeft | Grid::ColRight => {
            let at = c + (op == Grid::ColRight) as usize;
            for x in &mut t.rows { x.insert(at, empty()); }
            if t.widths.len() == cols {
                let sum: u32 = t.widths.iter().sum();
                t.widths.insert(at, t.widths[c]);
                let now: u32 = t.widths.iter().sum();
                if now > sum.max(9000) { for w in &mut t.widths { *w = (*w as u64 * sum.max(9000) as u64 / now as u64) as u32; } }
            }
        }
        Grid::DropCol => {
            for x in &mut t.rows { x.remove(c); }
            if t.widths.len() == cols { t.widths.remove(c); }
        }
    }
    t.rows.first().is_some_and(|r| !r.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn note(lines: &[&str]) -> Note {
        Note { blocks: lines.iter().map(|l| { let mut p = Para::default(); p.push(l, &Fmt::default()); Block::Para(p) }).collect() }
    }
    fn after(lines: &[&str]) -> String { let mut n = note(lines); tidy(&mut n); let one = n.clone(); tidy(&mut n); assert_eq!(n, one, "a second press changes nothing"); html::body(&n, false) }

    #[test]
    fn a_messy_note() {
        assert_eq!(after(&["", "  \u{3000}采购清单 ", "", "", "", "- 灯具", "", "• 开关", "", "1.08 × CFM", "1. 量尺寸", "2、报价", "", "3) 下单", "[ ] 付款", "- [x] 收货", "", "√2 是无理数", "", ""]),
            "<h2>采购清单</h2><p><br></p><ul><li>灯具</li><li>开关</li></ul><p><br></p><p>1.08 × CFM</p><ol><li>量尺寸</li><li>报价</li><li>下单</li></ol><p>☐ 付款</p><p>☑ 收货</p><p><br></p><p>√2 是无理数</p>");
    }
    #[test]
    fn words_stay() {
        assert!(after(&["标题", "2. 只有一条", "-5 °C", "a  b"]).contains("<p>2. 只有一条</p><p>-5 °C</p><p>a  b</p>"));
        assert!(after(&["标题", "一、概述", "一、这是一句很普通的话，结尾有句号。"]).starts_with("<h2>标题</h2><h2>一、概述</h2><p>一、"));
        assert_eq!(after(&[]), "");
    }
    #[test]
    fn lines_with_tabs_become_a_table() {
        let mut n = note(&["价格", "名称\t数量", "灯\t3", "", "| a | b |", "|---|:-:|", "| 1 | 2 |", "x\ty"]);
        tidy(&mut n);
        let t: Vec<&Table> = n.blocks.iter().filter_map(|b| if let Block::Table(t) = b { Some(t) } else { None }).collect();
        assert_eq!(t.len(), 2);
        assert_eq!(t.iter().map(|t| (t.rows.len(), t.rows[0].len())).collect::<Vec<_>>(), [(2, 2), (2, 2)]);
        assert_eq!(t[1].rows[1][1][0].text(), "2");
        assert!(n.text().contains("x\ty"));
    }
    #[test]
    fn rows_and_columns() {
        let cell = |s: &str| { let mut p = Para::default(); p.push(s, &Fmt::default()); vec![p] };
        let mut t = Table { rows: vec![vec![cell("a"), cell("b")], vec![cell("c"), cell("d")]], widths: vec![1000, 2000] };
        let show = |t: &Table| t.rows.iter().map(|r| r.iter().map(|c| c[0].text() + ",").collect::<String>() + ";").collect::<String>();
        grid(&mut t, 0, 1, Grid::RowBelow);
        grid(&mut t, 0, 0, Grid::ColRight);
        assert_eq!((show(&t).as_str(), t.widths.len()), ("a,,b,;,,,;c,,d,;", 3));
        grid(&mut t, 1, 0, Grid::DropRow);
        assert!(grid(&mut t, 0, 1, Grid::DropCol));
        assert_eq!(show(&t), "a,b,;c,d,;");
        grid(&mut t, 0, 0, Grid::DropCol);
        assert!(!grid(&mut t, 0, 0, Grid::DropCol));
    }
}
