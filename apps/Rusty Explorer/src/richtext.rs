//! Formatted notes: HTML (what the calendar services keep) to the RTF of the edit box (RichEdit) and
//! back. No UI here. What the box can't hold is named in `Doc::lost`, so that the user is told before
//! a change to the notes drops it.
use std::fmt::Write;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Style {
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strike: bool,
    /// Larger than the rest (a heading).
    pub big: bool,
    /// 0xRRGGBB; None = the color of text.
    pub color: Option<u32>,
    pub link: String,
}
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Image {
    /// As in the HTML: `cid:<content id>`, `data:...`; empty for one that is new.
    pub src: String,
    pub alt: String,
    /// Pixels at 96 DPI.
    pub w: i32,
    pub h: i32,
    /// The PNG or JPEG file.
    pub data: Vec<u8>,
}
#[derive(Clone, Debug, PartialEq)]
pub enum Piece {
    Text(String, Style),
    Image(Image),
}
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum List {
    #[default]
    None,
    Bullet,
    Number,
}
/// A line or paragraph.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Block {
    pub list: List,
    pub pieces: Vec<Piece>,
}
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Doc {
    pub blocks: Vec<Block>,
    pub lost: Vec<&'static str>,
}

impl Block {
    fn text(&mut self, s: &str, st: &Style) {
        if s.is_empty() {
            return;
        }
        if let Some(Piece::Text(t, last)) = self.pieces.last_mut() {
            if last == st {
                t.push_str(s);
                return;
            }
        }
        self.pieces.push(Piece::Text(s.into(), st.clone()));
    }
}
impl Doc {
    pub fn plain(text: &str) -> Doc {
        let blocks = text
            .lines()
            .map(|l| {
                let mut b = Block::default();
                b.text(l, &Style::default());
                b
            })
            .collect();
        Doc { blocks, lost: vec![] }
    }
    pub fn images(&self) -> impl Iterator<Item = &Image> {
        self.blocks.iter().flat_map(|b| &b.pieces).filter_map(|p| if let Piece::Image(i) = p { Some(i) } else { None })
    }
    pub fn images_mut(&mut self) -> impl Iterator<Item = &mut Image> {
        self.blocks.iter_mut().flat_map(|b| &mut b.pieces).filter_map(|p| if let Piece::Image(i) = p { Some(i) } else { None })
    }
    fn lose(&mut self, what: &'static str) {
        if !self.lost.contains(&what) {
            self.lost.push(what);
        }
    }
    /// The words alone.
    pub fn to_plain(&self) -> String {
        let mut out = String::new();
        let mut n = 0;
        for b in &self.blocks {
            n = if b.list == List::Number { n + 1 } else { 0 };
            match b.list {
                List::Bullet => out.push_str("\u{2022} "),
                List::Number => _ = write!(out, "{n}. "),
                List::None => {}
            }
            for p in &b.pieces {
                if let Piece::Text(t, _) = p {
                    out.push_str(&t.replace('\u{a0}', " "));
                }
            }
            out.push('\n');
        }
        out.trim_end().to_string()
    }
}

// ------------------------------------------------------------------ HTML
fn entity(s: &str) -> Option<char> {
    if let Some(n) = s.strip_prefix('#') {
        let v = match n.strip_prefix(['x', 'X']) {
            Some(h) => u32::from_str_radix(h, 16).ok()?,
            None => n.parse().ok()?,
        };
        return char::from_u32(v).filter(|&c| c != '\0');
    }
    Some(match s {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        "nbsp" => '\u{a0}',
        "ndash" => '\u{2013}',
        "mdash" => '\u{2014}',
        "hellip" => '\u{2026}',
        "lsquo" => '\u{2018}',
        "rsquo" => '\u{2019}',
        "ldquo" => '\u{201c}',
        "rdquo" => '\u{201d}',
        "laquo" => '\u{ab}',
        "raquo" => '\u{bb}',
        "bull" => '\u{2022}',
        "middot" => '\u{b7}',
        "copy" => '\u{a9}',
        "reg" => '\u{ae}',
        "trade" => '\u{2122}',
        "euro" => '\u{20ac}',
        "pound" => '\u{a3}',
        "deg" => '\u{b0}',
        "iexcl" => '\u{a1}',
        "iquest" => '\u{bf}',
        "aacute" => 'á',
        "eacute" => 'é',
        "iacute" => 'í',
        "oacute" => 'ó',
        "uacute" => 'ú',
        "ntilde" => 'ñ',
        "uuml" => 'ü',
        "ouml" => 'ö',
        "auml" => 'ä',
        "Aacute" => 'Á',
        "Eacute" => 'É',
        "Iacute" => 'Í',
        "Oacute" => 'Ó',
        "Uacute" => 'Ú',
        "Ntilde" => 'Ñ',
        "Uuml" => 'Ü',
        "Ouml" => 'Ö',
        "Auml" => 'Ä',
        "szlig" => 'ß',
        "ccedil" => 'ç',
        "agrave" => 'à',
        "egrave" => 'è',
        "ecirc" => 'ê',
        "acirc" => 'â',
        "ocirc" => 'ô',
        _ => return None,
    })
}
fn unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i + 1..];
        let end = rest.bytes().take(12).position(|b| b == b';');
        match end.and_then(|e| entity(&rest[..e]).map(|c| (c, e))) {
            Some((c, e)) => {
                out.push(c);
                rest = &rest[e + 1..];
            }
            None => out.push('&'),
        }
    }
    out + rest
}
fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// A tag's name and attributes (names in lower case), from what is between `<` and `>`.
fn tag(s: &str) -> (String, Vec<(String, String)>) {
    let s = s.trim().trim_end_matches('/');
    let cut = s.find(|c: char| c.is_whitespace()).unwrap_or(s.len());
    let name = s[..cut].to_ascii_lowercase();
    let mut attrs = vec![];
    let mut r = s[cut..].trim_start();
    while !r.is_empty() {
        let e = r.find(|c: char| c == '=' || c.is_whitespace()).unwrap_or(r.len());
        let key = r[..e].to_ascii_lowercase();
        r = r[e..].trim_start();
        let mut val = String::new();
        if let Some(x) = r.strip_prefix('=') {
            let x = x.trim_start();
            let (v, rest) = match x.chars().next() {
                Some(q @ ('"' | '\'')) => x[1..].split_once(q).unwrap_or((&x[1..], "")),
                _ => x.split_at(x.find(|c: char| c.is_whitespace()).unwrap_or(x.len())),
            };
            val = unescape(v);
            r = rest.trim_start();
        }
        if !key.is_empty() {
            attrs.push((key, val));
        }
    }
    (name, attrs)
}

/// A CSS color. Black and white are the color of text: they'd be unreadable in one of the modes.
fn color(s: &str) -> Option<u32> {
    let s = s.trim().to_ascii_lowercase();
    let v = if let Some(h) = s.strip_prefix('#') {
        let h: String = if h.len() == 3 { h.chars().flat_map(|c| [c, c]).collect() } else { h.into() };
        u32::from_str_radix(h.get(..6)?, 16).ok()?
    } else if let Some(r) = s.strip_prefix("rgb") {
        let n: Vec<u32> = r.trim_start_matches('a').trim_matches(['(', ')']).split([',', ' ', '/']).filter(|x| !x.is_empty()).map_while(|x| x.trim_matches([')', '(']).parse::<f32>().ok().map(|v| v.clamp(0.0, 255.0) as u32)).collect();
        (*n.first()? << 16) | (*n.get(1)? << 8) | *n.get(2)?
    } else {
        match s.as_str() {
            "red" => 0xFF0000,
            "green" => 0x008000,
            "blue" => 0x0000FF,
            "orange" => 0xFFA500,
            "purple" => 0x800080,
            "gray" | "grey" => 0x808080,
            "yellow" => 0xFFFF00,
            "navy" => 0x000080,
            "teal" => 0x008080,
            "maroon" => 0x800000,
            _ => return None,
        }
    };
    let y = ((v >> 16) * 299 + (v >> 8 & 255) * 587 + (v & 255) * 114) / 1000;
    let gray = (v >> 16).abs_diff(v >> 8 & 255) < 16 && (v >> 8 & 255).abs_diff(v & 255) < 16;
    (!(gray && !(70..=200).contains(&y))).then_some(v)
}
fn css(st: &mut Style, css: &str) {
    for d in css.split(';') {
        let Some((k, v)) = d.split_once(':') else { continue };
        let v = v.trim().trim_end_matches("!important").trim().to_ascii_lowercase();
        match k.trim().to_ascii_lowercase().as_str() {
            "font-weight" => st.bold = v.starts_with("bold") || v.parse::<u32>().is_ok_and(|n| n >= 600),
            "font-style" => st.italic = v == "italic" || v == "oblique",
            "text-decoration" | "text-decoration-line" => {
                st.underline |= v.contains("underline");
                st.strike |= v.contains("line-through");
                if v == "none" {
                    st.underline = false;
                    st.strike = false;
                }
            }
            "color" => st.color = color(&v),
            "font-size" => {
                let n = |u: &str| v.strip_suffix(u).and_then(|x| x.trim().parse::<f32>().ok());
                if let Some(pt) = n("pt").or(n("px").map(|p| p * 0.75)) {
                    st.big = pt >= 14.0;
                }
            }
            _ => {}
        }
    }
}

pub fn from_html(html: &str) -> Doc {
    let mut d = Doc::default();
    let mut cur = Block::default();
    // open tags with the style each one replaced, and open lists
    let mut open: Vec<(String, Style)> = vec![];
    let mut lists: Vec<List> = vec![];
    let mut st = Style::default();
    let mut cell = false;
    let mut pre = 0;
    let mut rest = html;
    fn flush(d: &mut Doc, cur: &mut Block, always: bool) {
        if always || !cur.pieces.is_empty() {
            // spaces at the end of a line aren't there
            if let Some(Piece::Text(t, _)) = cur.pieces.last_mut() {
                t.truncate(t.trim_end_matches(' ').len());
            }
            d.blocks.push(std::mem::take(cur));
        }
    }
    while !rest.is_empty() {
        let (text, after) = match rest.find('<') {
            Some(i) => (&rest[..i], Some(&rest[i + 1..])),
            None => (rest, None),
        };
        if !text.is_empty() {
            let mut raw = String::new();
            for c in text.chars() {
                if pre > 0 && c == '\n' {
                    cur.text(&unescape(&std::mem::take(&mut raw)), &st);
                    flush(&mut d, &mut cur, true);
                } else if pre == 0 && matches!(c, ' ' | '\t' | '\r' | '\n') {
                    // spaces join, and none starts a line
                    let after_space = match raw.chars().last() {
                        Some(l) => l == ' ',
                        None => match cur.pieces.last() {
                            Some(Piece::Text(t, _)) => t.ends_with([' ', '\t']),
                            Some(_) => false,
                            None => true,
                        },
                    };
                    if !after_space {
                        raw.push(' ');
                    }
                } else if c != '\r' {
                    raw.push(c);
                }
            }
            cur.text(&unescape(&raw), &st);
        }
        let Some(r) = after else { break };
        if let Some(c) = r.strip_prefix("!--") {
            rest = c.split_once("-->").map_or("", |x| x.1);
            continue;
        }
        // the end of the tag, not a > in an attribute
        let mut quote = None;
        let end = r.char_indices().find(|&(_, c)| {
            match (quote, c) {
                (None, '>') => return true,
                (None, '"' | '\'') => quote = Some(c),
                (Some(q), c) if q == c => quote = None,
                _ => {}
            }
            false
        });
        let Some((e, _)) = end else { break };
        let inside = &r[..e];
        rest = &r[e + 1..];
        if inside.starts_with(['!', '?']) {
            continue;
        }
        let block = |n: &str| matches!(n, "p" | "div" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "li" | "ul" | "ol" | "tr" | "table" | "blockquote" | "pre" | "section" | "article" | "header" | "footer" | "center" | "body" | "address");
        if let Some(n) = inside.strip_prefix('/') {
            let n = n.trim().to_ascii_lowercase();
            if block(&n) {
                flush(&mut d, &mut cur, false);
            }
            if matches!(n.as_str(), "ul" | "ol") {
                lists.pop();
            }
            if n == "pre" {
                pre = 0.max(pre - 1);
            }
            if let Some(i) = open.iter().rposition(|o| o.0 == n) {
                st = open[i].1.clone();
                open.truncate(i);
            }
            continue;
        }
        let (n, attrs) = tag(inside);
        let at = |k: &str| attrs.iter().find(|a| a.0 == k).map_or("", |a| a.1.as_str());
        if matches!(n.as_str(), "style" | "script" | "title" | "xml" | "template") && !inside.ends_with('/') {
            // what these hold isn't text
            let close = format!("</{n}");
            let low = rest.to_ascii_lowercase();
            rest = low.find(&close).map_or("", |i| &rest[i..]);
            continue;
        }
        if block(&n) {
            flush(&mut d, &mut cur, false);
        }
        match n.as_str() {
            "br" => {
                flush(&mut d, &mut cur, true);
                continue;
            }
            "hr" => {
                flush(&mut d, &mut cur, false);
                cur.text(&"\u{2014}".repeat(12), &Style::default());
                flush(&mut d, &mut cur, true);
                continue;
            }
            "img" => {
                let px = |k| at(k).trim_end_matches("px").parse::<f32>().unwrap_or(0.0) as i32;
                let im = Image { src: at("src").into(), alt: at("alt").into(), w: px("width"), h: px("height"), data: vec![] };
                cur.pieces.push(Piece::Image(im));
                continue;
            }
            "meta" | "link" | "input" | "col" | "wbr" | "base" | "area" | "source" => continue,
            "ul" => lists.push(List::Bullet),
            "ol" => lists.push(List::Number),
            "li" => cur.list = lists.last().copied().unwrap_or(List::Bullet),
            "tr" => cell = false,
            "td" | "th" => {
                d.lose("tables");
                if cell {
                    cur.text("\t", &Style::default());
                }
                cell = true;
            }
            "iframe" | "video" | "object" | "form" => d.lose(tr!("embedded content")),
            "pre" => pre += 1,
            _ => {}
        }
        open.push((n.clone(), st.clone()));
        match n.as_str() {
            "b" | "strong" | "th" => st.bold = true,
            "i" | "em" | "cite" => st.italic = true,
            "u" | "ins" => st.underline = true,
            "s" | "strike" | "del" => st.strike = true,
            "h1" | "h2" | "h3" => {
                st.bold = true;
                st.big = true;
            }
            "h4" | "h5" | "h6" => st.bold = true,
            "a" => {
                let h = at("href").trim();
                let low = h.to_ascii_lowercase();
                if ["http://", "https://", "mailto:", "tel:"].iter().any(|p| low.starts_with(p)) {
                    st.link = h.to_string();
                }
            }
            "font" => st.color = color(at("color")).or(st.color),
            _ => {}
        }
        if !at("style").is_empty() {
            css(&mut st, at("style"));
        }
    }
    flush(&mut d, &mut cur, false);
    while d.blocks.last().is_some_and(|b| b.pieces.is_empty()) {
        d.blocks.pop();
    }
    d
}

pub fn to_html(d: &Doc) -> String {
    let mut out = String::new();
    let mut list = List::None;
    let close = |l: List| match l {
        List::Bullet => "</ul>",
        List::Number => "</ol>",
        List::None => "",
    };
    for b in &d.blocks {
        if b.list != list {
            out.push_str(close(list));
            out.push_str(match b.list {
                List::Bullet => "<ul>",
                List::Number => "<ol>",
                List::None => "",
            });
            list = b.list;
        }
        let t = if list == List::None { "div" } else { "li" };
        _ = write!(out, "<{t}>");
        if b.pieces.is_empty() && list == List::None {
            out.push_str("<br>");
        }
        for p in &b.pieces {
            match p {
                Piece::Text(s, st) => run(&mut out, s, st),
                Piece::Image(i) => {
                    _ = write!(out, "<img src=\"{}\" alt=\"{}\"", escape(&i.src), escape(&i.alt));
                    if i.w > 0 && i.h > 0 {
                        _ = write!(out, " width=\"{}\" height=\"{}\"", i.w, i.h);
                    }
                    out.push('>');
                }
            }
        }
        _ = write!(out, "</{t}>");
    }
    out + close(list)
}
fn run(out: &mut String, s: &str, st: &Style) {
    let mut ends = String::new();
    let mut put = |on: bool, a: String, z: &str| {
        if on {
            out.push_str(&a);
            ends.insert_str(0, z);
        }
    };
    put(!st.link.is_empty(), format!("<a href=\"{}\">", escape(&st.link)), "</a>");
    put(st.bold, "<b>".into(), "</b>");
    put(st.italic, "<i>".into(), "</i>");
    put(st.underline, "<u>".into(), "</u>");
    put(st.strike, "<s>".into(), "</s>");
    let mut css = String::new();
    if let Some(c) = st.color {
        _ = write!(css, "color:#{c:06x};");
    }
    if st.big {
        css.push_str("font-size:16pt;");
    }
    put(!css.is_empty(), format!("<span style=\"{css}\">"), "</span>");
    // spaces that HTML would join
    let text = escape(s).replace('\t', "\u{a0}\u{a0}\u{a0}\u{a0}").replace("  ", " \u{a0}").replace('\u{a0}', "&nbsp;");
    let text = match text.strip_prefix(' ') {
        Some(r) if out.ends_with("<div>") || out.ends_with("<li>") => format!("&nbsp;{r}"),
        _ => text,
    };
    out.push_str(&if st.link.is_empty() { linked(&text) } else { text });
    out.push_str(&ends);
}
/// Addresses typed in the text become links.
fn linked(t: &str) -> String {
    let mut out = String::new();
    let mut rest = t;
    while let Some(i) = [rest.find("https://"), rest.find("http://")].into_iter().flatten().min() {
        let url = &rest[i..];
        let end = url.find(|c: char| c.is_whitespace() || c == '<').unwrap_or(url.len());
        let end = [url.find("&nbsp;"), url.find("&quot;"), url.find("&lt;"), url.find("&gt;")].into_iter().flatten().min().map_or(end, |e| e.min(end));
        let u = url[..end].trim_end_matches(['.', ',', ')', ';', ':', '!', '?']);
        _ = write!(out, "{}<a href=\"{u}\">{u}</a>", &rest[..i]);
        rest = &url[u.len()..];
    }
    out + rest
}

// ------------------------------------------------------------------ RTF
const FONT: i32 = 20;
const BIG: i32 = 32;

fn rtf_text(out: &mut String, s: &str) {
    for c in s.chars() {
        match c {
            '\\' | '{' | '}' => {
                out.push('\\');
                out.push(c);
            }
            '\t' => out.push_str("\\tab "),
            ' '..='~' => out.push(c),
            '\0'..='\u{1f}' => {}
            _ => {
                for u in c.encode_utf16(&mut [0; 2]) {
                    _ = write!(out, "\\u{}?", *u as i16);
                }
            }
        }
    }
}
/// `text` is the color of text, `accent` of links (0xRRGGBB); pictures are at most `wide` pixels.
pub fn to_rtf(d: &Doc, text: u32, accent: u32, wide: i32) -> String {
    let mut colors = vec![text, accent];
    let mut body = String::new();
    let last = d.blocks.len().saturating_sub(1);
    for (i, b) in d.blocks.iter().enumerate() {
        body.push_str("\\pard");
        body.push_str(match b.list {
            List::Bullet => "{\\pntext\\f0\\'b7\\tab}{\\*\\pn\\pnlvlblt\\pnf0\\pnindent0{\\pntxtb\\'b7}}\\fi-300\\li300",
            List::Number => "{\\pntext\\f0 1.\\tab}{\\*\\pn\\pnlvlbody\\pnf0\\pnindent0\\pnstart1\\pndec{\\pntxta.}}\\fi-300\\li300",
            List::None => "",
        });
        _ = write!(body, "\\f0\\fs{FONT}\\cf1 ");
        for p in &b.pieces {
            match p {
                Piece::Text(s, st) => {
                    let link = !st.link.is_empty();
                    if link {
                        let url: String = st.link.chars().filter(|c| !c.is_control()).map(|c| match c {
                            '"' => "%22".into(),
                            '\\' => "%5C".into(),
                            '{' => "%7B".into(),
                            '}' => "%7D".into(),
                            c => c.to_string(),
                        }).collect();
                        body.push_str("{\\field{\\*\\fldinst{HYPERLINK \"");
                        rtf_text(&mut body, &url);
                        body.push_str("\"}}{\\fldrslt");
                    }
                    let c = if link { accent } else { st.color.unwrap_or(text) };
                    let ci = colors.iter().position(|&x| x == c).unwrap_or_else(|| {
                        colors.push(c);
                        colors.len() - 1
                    });
                    _ = write!(body, "{{\\f0\\fs{}\\cf{}", if st.big { BIG } else { FONT }, ci + 1);
                    for (on, w) in [(st.bold, "\\b"), (st.italic, "\\i"), (st.underline || link, "\\ul"), (st.strike, "\\strike")] {
                        if on {
                            body.push_str(w);
                        }
                    }
                    body.push(' ');
                    rtf_text(&mut body, s);
                    body.push('}');
                    if link {
                        body.push_str("}}");
                    }
                }
                Piece::Image(im) if !im.data.is_empty() && im.w > 0 && im.h > 0 => {
                    let kind = if im.data.starts_with(&[0xFF, 0xD8]) { "jpegblip" } else { "pngblip" };
                    let (w, h) = if im.w > wide { (wide, (im.h as i64 * wide as i64 / im.w as i64).max(1) as i32) } else { (im.w, im.h) };
                    _ = write!(body, "{{\\pict\\{kind}\\picw{}\\pich{}\\picwgoal{}\\pichgoal{} ", im.w, im.h, w * 15, h * 15);
                    im.data.iter().for_each(|b| _ = write!(body, "{b:02x}"));
                    body.push('}');
                }
                Piece::Image(im) => {
                    body.push_str("{\\i [");
                    rtf_text(&mut body, if im.alt.is_empty() { "picture" } else { &im.alt });
                    body.push_str("]}");
                }
            }
        }
        if i != last {
            body.push_str("\\par\n");
        }
    }
    let table: String = colors.iter().map(|c| format!("\\red{}\\green{}\\blue{};", c >> 16, c >> 8 & 255, c & 255)).collect();
    format!("{{\\rtf1\\ansi\\deff0\\uc1{{\\fonttbl{{\\f0\\fnil Segoe UI;}}}}{{\\colortbl ;{table}}}{body}}}")
}

#[derive(Clone, Copy, PartialEq)]
enum Dest {
    Text,
    Skip,
    Colors,
    /// The numbering of a paragraph.
    Pn,
    Inst,
    Pict,
}
#[derive(Clone)]
struct State {
    st: Style,
    dest: Dest,
    uc: usize,
    /// In the shown text of a link.
    result: bool,
    /// This group began a `\field`.
    field: bool,
}
/// What the edit box wrote (UTF-8 RTF). `known`: the pictures it was given, found again by their
/// bytes; `text`: the color of text it was given.
pub fn from_rtf(rtf: &[u8], known: &[Image], text: u32, accent: u32) -> Doc {
    let mut d = Doc::default();
    let mut cur = Block::default();
    let mut list = List::None;
    let mut s = State { st: Style::default(), dest: Dest::Text, uc: 1, result: false, field: false };
    let mut stack: Vec<State> = vec![];
    let mut links: Vec<String> = vec![];
    let mut colors: Vec<Option<u32>> = vec![];
    let mut rgb = [0u32; 3];
    let mut set = false;
    let mut inst: Vec<u8> = vec![];
    let mut pict: (Vec<u8>, bool, i32, i32) = (vec![], false, 0, 0);
    let mut buf: Vec<u8> = vec![];
    let mut units: Vec<u16> = vec![];
    let mut star = false;
    let mut skip = 0usize;
    let mut i = 0;

    macro_rules! flush {
        () => {
            if !units.is_empty() {
                buf.extend(String::from_utf16_lossy(&units).bytes());
                units.clear();
            }
            if !buf.is_empty() {
                let t = String::from_utf8_lossy(&buf).into_owned();
                let mut st = s.st.clone();
                if s.result {
                    st.link = links.last().cloned().unwrap_or_default();
                }
                if !st.link.is_empty() {
                    st.underline = false;
                    st.color = None;
                }
                cur.text(&t, &st);
                buf.clear();
            }
        };
    }
    while i < rtf.len() {
        let c = rtf[i];
        i += 1;
        match c {
            b'{' => {
                flush!();
                let mut n = s.clone();
                n.field = false;
                stack.push(std::mem::replace(&mut s, n));
                skip = 0;
            }
            b'}' => {
                flush!();
                let Some(p) = stack.pop() else { break };
                if s.dest == Dest::Pict && p.dest != Dest::Pict {
                    let (hex, usable, w, h) = std::mem::take(&mut pict);
                    let data: Vec<u8> = hex.chunks_exact(2).filter_map(|x| u8::from_str_radix(std::str::from_utf8(x).ok()?, 16).ok()).collect();
                    match known.iter().find(|k| !k.data.is_empty() && k.data == data) {
                        Some(k) => cur.pieces.push(Piece::Image(k.clone())),
                        None if usable && !data.is_empty() => cur.pieces.push(Piece::Image(Image { w, h, data, ..Default::default() })),
                        None => d.lose(tr!("a pasted object")),
                    }
                }
                if s.dest == Dest::Inst && p.dest != Dest::Inst {
                    let t = String::from_utf8_lossy(&std::mem::take(&mut inst)).into_owned();
                    let url = t.split_once("HYPERLINK").map(|x| x.1.trim().trim_matches('"').to_string());
                    if let (Some(u), Some(l)) = (url, links.last_mut()) {
                        *l = u;
                    }
                }
                if s.field {
                    links.pop();
                }
                s = p;
                skip = 0;
            }
            b'\r' | b'\n' => {}
            b'\\' => {
                let Some(&n) = rtf.get(i) else { break };
                if !n.is_ascii_alphabetic() {
                    i += 1;
                    let lit: &[u8] = match n {
                        b'\'' => {
                            let v = rtf.get(i..i + 2).and_then(|h| u8::from_str_radix(std::str::from_utf8(h).ok()?, 16).ok()).unwrap_or(b'?');
                            i += 2;
                            if skip > 0 {
                                skip -= 1;
                                continue;
                            }
                            if s.dest == Dest::Text {
                                units.push(v as u16);
                            }
                            continue;
                        }
                        b'*' => {
                            star = true;
                            continue;
                        }
                        b'~' => "\u{a0}".as_bytes(),
                        b'_' => b"-",
                        b'\\' | b'{' | b'}' => &rtf[i - 1..i],
                        _ => continue,
                    };
                    if skip > 0 {
                        skip -= 1;
                        continue;
                    }
                    match s.dest {
                        Dest::Text => {
                            if !units.is_empty() {
                                flush!();
                            }
                            buf.extend(lit);
                        }
                        Dest::Inst => inst.extend(lit),
                        _ => {}
                    }
                    continue;
                }
                let a = i;
                while rtf.get(i).is_some_and(|c| c.is_ascii_alphabetic()) {
                    i += 1;
                }
                let word = std::str::from_utf8(&rtf[a..i]).unwrap_or("");
                let b = i;
                if rtf.get(i) == Some(&b'-') {
                    i += 1;
                }
                while rtf.get(i).is_some_and(|c| c.is_ascii_digit()) {
                    i += 1;
                }
                let num: Option<i32> = std::str::from_utf8(&rtf[b..i]).ok().and_then(|x| x.parse().ok());
                if rtf.get(i) == Some(&b' ') {
                    i += 1;
                }
                let on = num != Some(0);
                let starred = std::mem::take(&mut star);
                match (s.dest, word) {
                    (Dest::Colors, "red") => (rgb[0], set) = (num.unwrap_or(0) as u32, true),
                    (Dest::Colors, "green") => (rgb[1], set) = (num.unwrap_or(0) as u32, true),
                    (Dest::Colors, "blue") => (rgb[2], set) = (num.unwrap_or(0) as u32, true),
                    (Dest::Pn, "pnlvlblt") => list = List::Bullet,
                    (Dest::Pn, "pnlvlbody") => list = List::Number,
                    (Dest::Pict, "pngblip" | "jpegblip") => pict.1 = true,
                    (Dest::Pict, "picwgoal") => pict.2 = num.unwrap_or(0) / 15,
                    (Dest::Pict, "pichgoal") => pict.3 = num.unwrap_or(0) / 15,
                    (Dest::Pict, "picprop") => s.dest = Dest::Skip,
                    (Dest::Inst, "u") => {
                        inst.extend(char::from_u32(num.unwrap_or(63) as i16 as u16 as u32).unwrap_or('?').to_string().bytes());
                        skip = s.uc;
                    }
                    (Dest::Text, _) => match word {
                        "u" => {
                            if !buf.is_empty() {
                                flush!();
                            }
                            units.push(num.unwrap_or(63) as i16 as u16);
                            skip = s.uc;
                        }
                        "uc" => s.uc = num.unwrap_or(1).max(0) as usize,
                        "fonttbl" | "stylesheet" | "info" | "pntext" | "header" | "footer" | "object" => {
                            if word == "object" {
                                d.lose(tr!("a pasted object"));
                            }
                            s.dest = Dest::Skip;
                        }
                        "colortbl" => s.dest = Dest::Colors,
                        "pn" => s.dest = Dest::Pn,
                        "pict" => {
                            flush!();
                            s.dest = Dest::Pict;
                            pict = Default::default();
                        }
                        "field" => {
                            links.push(String::new());
                            s.field = true;
                        }
                        "fldinst" => s.dest = Dest::Inst,
                        "fldrslt" => s.result = true,
                        _ if starred => s.dest = Dest::Skip,
                        _ => {
                            let lit = match word {
                                "tab" => "\t",
                                "emdash" => "\u{2014}",
                                "endash" => "\u{2013}",
                                "lquote" => "\u{2018}",
                                "rquote" => "\u{2019}",
                                "ldblquote" => "\u{201c}",
                                "rdblquote" => "\u{201d}",
                                "bullet" => "\u{2022}",
                                _ => "",
                            };
                            if !lit.is_empty() {
                                if !units.is_empty() {
                                    flush!();
                                }
                                buf.extend(lit.bytes());
                                continue;
                            }
                            flush!();
                            match word {
                                "par" | "line" => {
                                    cur.list = list;
                                    d.blocks.push(std::mem::take(&mut cur));
                                }
                                "row" | "cell" => {
                                    d.lose("tables");
                                    cur.text("\t", &Style::default());
                                }
                                "pard" => list = List::None,
                                "plain" => s.st = Style::default(),
                                "b" => s.st.bold = on,
                                "i" => s.st.italic = on,
                                "ul" => s.st.underline = on,
                                "ulnone" => s.st.underline = false,
                                "strike" => s.st.strike = on,
                                "fs" => s.st.big = num.unwrap_or(FONT) >= 28,
                                "cf" => s.st.color = colors.get(num.unwrap_or(0) as usize).copied().flatten().filter(|&c| c != text && c != accent),
                                _ => {}
                            }
                        }
                    },
                    _ => {}
                }
            }
            _ if skip > 0 => {
                // a character of several bytes is one
                while rtf.get(i).is_some_and(|b| b & 0xC0 == 0x80) {
                    i += 1;
                }
                skip -= 1;
            }
            _ => match s.dest {
                Dest::Text => {
                    if !units.is_empty() {
                        flush!();
                    }
                    if c != 0 {
                        buf.push(c);
                    }
                }
                Dest::Colors if c == b';' => {
                    colors.push(set.then_some(rgb[0] << 16 | rgb[1] << 8 | rgb[2]));
                    set = false;
                }
                Dest::Inst => inst.push(c),
                Dest::Pict if c.is_ascii_hexdigit() => pict.0.push(c),
                _ => {}
            },
        }
    }
    if !cur.pieces.is_empty() {
        cur.list = list;
        d.blocks.push(cur);
    }
    while d.blocks.last().is_some_and(|b| b.pieces.is_empty()) {
        d.blocks.pop();
    }
    d
}

// ------------------------------------------------------------------ data: addresses
/// The bytes of a `data:image/...;base64,` address.
pub fn data_uri(src: &str) -> Option<Vec<u8>> {
    let (head, body) = src.strip_prefix("data:")?.split_once(',')?;
    if !head.starts_with("image/") || !head.ends_with(";base64") {
        return None;
    }
    let mut out = vec![];
    let (mut acc, mut bits) = (0u32, 0);
    for b in body.bytes() {
        let v = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => continue,
        };
        acc = acc << 6 | v as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    Some(out)
}
