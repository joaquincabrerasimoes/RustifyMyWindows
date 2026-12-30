//! OpenRaster (.ora), after the baseline specification 0.0.6 at openraster.org: a ZIP with the layers
//! as PNG files and `stack.xml`, which lists them from the top down.

use crate::doc::*;
use crate::pix::*;
use crate::wic::{self, Source};
use crate::zip::{Archive, Writer};
use std::io::Write;

const MAX_LAYERS: usize = 1000;

pub fn is_ora(head: &[u8]) -> bool {
    head.starts_with(b"PK\x03\x04") && head.get(30..54) == Some(b"mimetypeimage/openraster")
}

// ---- writing -----------------------------------------------------------------------------------

fn escape(s: &str) -> String {
    let mut o = String::new();
    for c in s.chars() {
        match c {
            '&' => o.push_str("&amp;"),
            '<' => o.push_str("&lt;"),
            '>' => o.push_str("&gt;"),
            '"' => o.push_str("&quot;"),
            // not allowed in XML
            c if (c as u32) < 32 => o.push(' '),
            c => o.push(c),
        }
    }
    o
}

fn png(b: &Bitmap, dpi: (f64, f64)) -> Result<Vec<u8>, String> {
    wic::encode(b, dpi, &wic::PNG, 1.0, true, None)
}

/// `s` must be resolved: nothing floating.
pub fn write<W: Write>(s: &State, out: W) -> Result<W, String> {
    let io = |e: std::io::Error| crate::files::io_text(&e);
    let mut z = Writer::new(out);
    z.add("mimetype", b"image/openraster").map_err(io)?;
    let dpi = (s.dpi.0.round().max(1.0), s.dpi.1.round().max(1.0));
    let mut xml = format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<image version=\"0.0.6\" w=\"{}\" h=\"{}\" xres=\"{}\" yres=\"{}\">\n <stack>\n", s.w, s.h, dpi.0, dpi.1);
    for (i, l) in s.layers.iter().enumerate().rev() {
        // only the part with something in it; an empty layer is one clear pixel
        let r = if l.opaque { l.px.rect() } else { l.px.content() };
        let (r, px) = if r.empty() {
            (Rect::new(0, 0, 1, 1), Bitmap::new(1, 1, CLEAR))
        } else if r == l.px.rect() {
            (r, l.px.clone())
        } else {
            (r, Bitmap::build(r.w, r.h, |x, y| l.px.get(r.x + x, r.y + y)))
        };
        let src = format!("data/layer{i}.png");
        z.add(&src, &png(&px, s.dpi)?).map_err(io)?;
        xml += &format!(
            "  <layer name=\"{}\" src=\"{src}\" x=\"{}\" y=\"{}\" opacity=\"{:.4}\" visibility=\"{}\" composite-op=\"{}\"{}/>\n",
            escape(&l.name),
            r.x,
            r.y,
            l.opacity as f32 / 255.0,
            if l.visible { "visible" } else { "hidden" },
            l.blend.info().2,
            if i == s.active { " selected=\"true\"" } else { "" }
        );
    }
    xml += " </stack>\n</image>\n";
    z.add("stack.xml", xml.as_bytes()).map_err(io)?;
    let flat = s.flat();
    z.add("mergedimage.png", &png(&flat, s.dpi)?).map_err(io)?;
    let k = (256.0 / s.w.max(s.h) as f64).min(1.0);
    let small = crate::ops::scale(&flat, ((s.w as f64 * k).round() as i32).max(1), ((s.h as f64 * k).round() as i32).max(1), true);
    z.add("Thumbnails/thumbnail.png", &png(&small, (96.0, 96.0))?).map_err(io)?;
    z.finish().map_err(io)
}

// ---- reading -----------------------------------------------------------------------------------

/// An XML element: name, attributes, children.
struct Node {
    name: String,
    attrs: Vec<(String, String)>,
    kids: Vec<Node>,
}
impl Node {
    fn get(&self, k: &str) -> Option<&str> {
        self.attrs.iter().find(|a| a.0 == k).map(|a| a.1.as_str())
    }
    fn number(&self, k: &str, default: f64) -> f64 {
        self.get(k).and_then(|v| v.trim().parse().ok()).filter(|v: &f64| v.is_finite()).unwrap_or(default)
    }
}

fn unescape(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let Some(end) = rest.find(';').filter(|e| *e < 12) else {
            out.push('&');
            rest = &rest[1..];
            continue;
        };
        let e = &rest[1..end];
        let num = |s: &str, radix| u32::from_str_radix(s, radix).ok().and_then(char::from_u32);
        let c = match e {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            _ if e.starts_with("#x") => num(&e[2..], 16),
            _ if e.starts_with('#') => num(&e[1..], 10),
            _ => None,
        };
        out.push(c.unwrap_or('\u{FFFD}'));
        rest = &rest[end + 1..];
    }
    out + rest
}

/// The elements and attributes of a document; text is skipped. None when it isn't well formed.
fn parse(s: &str) -> Option<Node> {
    let mut open: Vec<Node> = vec![Node { name: String::new(), attrs: Vec::new(), kids: Vec::new() }];
    let mut rest = s;
    let mut total = 0;
    while let Some(i) = rest.find('<') {
        rest = &rest[i..];
        if rest.starts_with("<!--") {
            rest = &rest[rest.find("-->")? + 3..];
        } else if rest.starts_with("<![CDATA[") {
            rest = &rest[rest.find("]]>")? + 3..];
        } else if rest.starts_with("<?") || rest.starts_with("<!") {
            rest = &rest[rest.find('>')? + 1..];
        } else if let Some(r) = rest.strip_prefix("</") {
            let end = r.find('>')?;
            let n = open.pop()?;
            if n.name != r[..end].trim() {
                return None;
            }
            open.last_mut()?.kids.push(n);
            rest = &r[end + 1..];
        } else {
            let mut r = &rest[1..];
            let end = r.find(|c: char| c.is_whitespace() || c == '>' || c == '/')?;
            let mut n = Node { name: r[..end].into(), attrs: Vec::new(), kids: Vec::new() };
            r = &r[end..];
            loop {
                r = r.trim_start();
                if let Some(x) = r.strip_prefix("/>") {
                    open.last_mut()?.kids.push(n);
                    rest = x;
                    break;
                }
                if let Some(x) = r.strip_prefix('>') {
                    open.push(n);
                    rest = x;
                    break;
                }
                let eq = r.find('=')?;
                let k = r[..eq].trim().to_string();
                r = r[eq + 1..].trim_start();
                let q = r.chars().next().filter(|c| *c == '"' || *c == '\'')?;
                let end = r[1..].find(q)?;
                n.attrs.push((k, unescape(&r[1..1 + end])));
                r = &r[end + 2..];
            }
            total += 1;
            if open.len() > 64 || total > 20_000 {
                return None;
            }
        }
    }
    if open.len() != 1 {
        return None;
    }
    open.pop()?.kids.into_iter().next()
}

struct Reader<'a> {
    zip: Archive<'a>,
    w: i32,
    h: i32,
    next: u64,
    selected: Option<u64>,
    notes: Vec<String>,
    memory: usize,
}

impl Reader<'_> {
    fn note(&mut self, s: String) {
        if !self.notes.contains(&s) {
            self.notes.push(s);
        }
    }

    /// The layers of a stack, bottom first.
    fn stack(&mut self, n: &Node) -> Result<Vec<Layer>, String> {
        let mut out = Vec::new();
        for k in n.kids.iter().rev() {
            match k.name.as_str() {
                "layer" => out.extend(self.layer(k)?),
                "stack" => out.extend(self.group(k)?),
                other => self.note(tf!("a \"{0}\" item couldn't be read", other)),
            }
            if out.len() > MAX_LAYERS {
                return Err(tr!("The file has too many layers.").into());
            }
        }
        Ok(out)
    }

    /// Name, visibility, opacity and blend mode of a layer or group.
    fn look(&mut self, n: &Node, px: Bitmap) -> Layer {
        self.next += 1;
        let mut l = Layer::new(self.next, n.get("name").filter(|s| !s.is_empty()).unwrap_or(&tf!("Layer {0}", self.next)), px);
        l.visible = n.get("visibility") != Some("hidden");
        l.opacity = (n.number("opacity", 1.0).clamp(0.0, 1.0) * 255.0).round() as u8;
        if let Some(op) = n.get("composite-op") {
            l.blend = Blend::from_svg(op).unwrap_or_else(|| {
                self.note(tf!("the blend mode \"{0}\" of \"{1}\" is unknown and shown as Normal", op, l.name));
                Blend::Normal
            });
        }
        l
    }

    fn layer(&mut self, n: &Node) -> Result<Option<Layer>, String> {
        let name = n.get("name").unwrap_or("").to_string();
        let src = n.get("src").unwrap_or("");
        let read = self.zip.read(src, crate::files::max_bytes()).and_then(|d| wic::decode(&Source::Memory(&d)));
        let d = match read {
            Ok(d) => d,
            Err(e) => {
                self.note(tf!("the layer \"{0}\" couldn't be read ({1})", name, e.trim_end_matches('.')));
                return Ok(None);
            }
        };
        for l in d.lost {
            self.note(l);
        }
        let at = (n.number("x", 0.0).clamp(-1e6, 1e6) as i32, n.number("y", 0.0).clamp(-1e6, 1e6) as i32);
        let (w, h) = (self.w, self.h);
        let c = d.px.content();
        let c = Rect::new(c.x + at.0, c.y + at.1, c.w, c.h);
        if c.and(&Rect::new(0, 0, w, h)) != c && !c.empty() {
            self.note(tf!("the parts of \"{0}\" outside the picture were cut off", name));
        }
        let px = if at == (0, 0) && (d.px.w, d.px.h) == (w, h) { d.px } else { Bitmap::build(w, h, |x, y| d.px.get(x - at.0, y - at.1)) };
        self.memory += px.cost(None);
        if self.memory > crate::files::max_bytes() {
            return Err(tr!("There isn't enough memory for all the layers of this picture.").into());
        }
        let l = self.look(n, px);
        if n.get("selected").is_some_and(|v| v == "true" || v == "1") {
            self.selected = Some(l.id);
        }
        Ok(Some(l))
    }

    fn group(&mut self, n: &Node) -> Result<Vec<Layer>, String> {
        let mut kids = self.stack(n)?;
        let g = self.look(n, Bitmap::new(self.w, self.h, CLEAR));
        self.note(tr!("its layer groups became plain layers").into());
        if n.get("isolation") == Some("auto") {
            // drawn straight on what is below: the group's opacity counts for each layer
            for l in &mut kids {
                l.visible &= g.visible;
                l.opacity = ((l.opacity as u32 * g.opacity as u32 + 127) / 255) as u8;
            }
            return Ok(kids);
        }
        // an isolated group whose layers just cover each other looks the same without the group
        if g.opacity == 255 && g.blend == Blend::Normal && kids.iter().all(|l| l.blend == Blend::Normal) {
            kids.iter_mut().for_each(|l| l.visible &= g.visible);
            return Ok(kids);
        }
        if kids.is_empty() {
            return Ok(kids);
        }
        self.note(tf!("the group \"{0}\" was merged into one layer, to look the same", g.name));
        let mut s = State::new(self.w, self.h, CLEAR);
        s.layers = kids;
        Ok(vec![Layer { px: s.flat(), ..g }])
    }
}

/// The picture, and what was changed or lost in reading it.
pub fn read(data: &[u8]) -> Result<(State, Vec<String>), String> {
    let zip = Archive::open(data).ok_or(tr!("The file is damaged or incomplete."))?;
    let xml = zip.read("stack.xml", 16 << 20).map_err(|e| tf!("The file is damaged: {0}.", e))?;
    let xml = String::from_utf8_lossy(&xml);
    let image = parse(xml.trim_start_matches('\u{FEFF}')).filter(|n| n.name == "image").ok_or(tr!("The file is damaged: its list of layers can't be read."))?;
    let (w, h) = (image.number("w", 0.0), image.number("h", 0.0));
    crate::files::check_size(w as i64, h as i64)?;
    let mut r = Reader { zip, w: w as i32, h: h as i32, next: 0, selected: None, notes: Vec::new(), memory: 0 };
    let root = image.kids.iter().find(|k| k.name == "stack").ok_or(tr!("The file is damaged: it has no layers."))?;
    let mut layers = r.stack(root)?;
    if layers.is_empty() {
        // at least the finished picture
        let d = r.zip.read("mergedimage.png", crate::files::max_bytes()).and_then(|d| wic::decode(&Source::Memory(&d))).map_err(|_| tr!("None of the layers of this picture can be read."))?;
        if (d.px.w, d.px.h) != (r.w, r.h) {
            return Err(tr!("None of the layers of this picture can be read.").into());
        }
        r.note(tr!("no layer could be read, so this is the merged picture").into());
        layers.push(Layer::new(1, tr!("Background"), d.px));
    }
    // the format doesn't say which layer is a background without transparency
    layers[0].opaque = layers[0].px.is_opaque();
    let active = layers.iter().position(|l| Some(l.id) == r.selected).unwrap_or(layers.len() - 1);
    let dpi = (image.number("xres", 72.0).clamp(1.0, 1e5), image.number("yres", 72.0).clamp(1.0, 1e5));
    Ok((State { w: r.w, h: r.h, layers, active, sel: None, draft: None, dpi, rev: 0 }, r.notes))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> State {
        let mut s = State::new(150, 90, WHITE);
        s.add_layer();
        s.layer().px.edit(Rect::new(70, 20, 30, 40), |x, y, _| [x as u8, y as u8, 200, 90 + x as u8]);
        s.layer().name = "Tom & \"Jerry\" <2> \u{e9}\u{1F600}".into();
        s.layer().opacity = 137;
        s.layer().blend = Blend::Multiply;
        s.add_layer();
        s.layer().visible = false;
        s.active = 1;
        s.dpi = (300.0, 300.0);
        s
    }

    #[test]
    fn round_trip() {
        let s = sample();
        let z = write(&s, Vec::new()).unwrap();
        assert!(is_ora(&z));
        let (r, notes) = read(&z).unwrap();
        assert!(notes.is_empty(), "{notes:?}");
        assert_eq!((r.w, r.h, r.active, r.dpi), (150, 90, 1, (300.0, 300.0)));
        assert_eq!(r.layers.len(), 3);
        for (a, b) in s.layers.iter().zip(&r.layers) {
            assert_eq!((&a.name, a.visible, a.opacity, a.blend, a.opaque), (&b.name, b.visible, b.opacity, b.blend, b.opaque));
            assert!((0..90).all(|y| (0..150).all(|x| a.px.get(x, y) == b.px.get(x, y))));
        }
        let merged = wic::decode(&Source::Memory(&Archive::open(&z).unwrap().read("mergedimage.png", 1 << 24).unwrap())).unwrap().px;
        let flat = s.flat();
        assert!((0..90).all(|y| (0..150).all(|x| merged.get(x, y) == flat.get(x, y))));
        let thumb = wic::decode(&Source::Memory(&Archive::open(&z).unwrap().read("Thumbnails/thumbnail.png", 1 << 24).unwrap())).unwrap().px;
        assert_eq!((thumb.w, thumb.h), (150, 90));
    }

    /// A file as another program could make it.
    fn other(stack: &str) -> Vec<u8> {
        let mut z = Writer::new(Vec::new());
        z.add("mimetype", b"image/openraster").unwrap();
        z.add("stack.xml", format!("<?xml version='1.0'?><!-- x --><image w='20' h='10' version='0.0.3'>{stack}</image>").as_bytes()).unwrap();
        for (n, c) in [("r", [0, 0, 255, 255]), ("g", [0, 255, 0, 255])] {
            z.add(&format!("data/{n}.png"), &png(&Bitmap::new(20, 10, c), (72.0, 72.0)).unwrap()).unwrap();
        }
        z.finish().unwrap()
    }

    #[test]
    fn nested_and_unknown() {
        let (s, notes) = read(&other("<stack><stack opacity='0.5'><layer src='data/r.png' x='10'/><layer src='data/g.png'/></stack><layer name='b' src='data/g.png' x='-5'/></stack>")).unwrap();
        // the half transparent group is one layer that looks the same
        assert_eq!(s.layers.len(), 2);
        assert_eq!((s.layers[1].opacity, s.layers[1].px.get(15, 5), s.layers[1].px.get(5, 5)), (128, [0, 0, 255, 255], [0, 255, 0, 255]));
        assert!(notes.iter().any(|n| n.contains("merged into one")) && notes.iter().any(|n| n.contains("cut off")));
        assert_eq!(s.dpi, (72.0, 72.0));

        let (s, notes) = read(&other("<stack><stack visibility='hidden'><layer src='data/r.png'/><layer src='data/g.png'/></stack><layer src='data/none.png'/><layer src='data/g.png' composite-op='x:new'/><text/></stack>")).unwrap();
        assert_eq!(s.layers.iter().map(|l| l.visible).collect::<Vec<_>>(), [true, false, false]);
        for part in ["none.png", "x:new", "text", "groups"] {
            assert!(notes.iter().any(|n| n.contains(part)), "{part}: {notes:?}");
        }
        let (s, _) = read(&other("<stack><stack isolation='auto' opacity='0.5'><layer src='data/r.png' opacity='0.5' composite-op='svg:screen'/></stack></stack>")).unwrap();
        assert_eq!((s.layers[0].opacity, s.layers[0].blend), (64, Blend::Screen));
    }

    #[test]
    fn damaged_files_are_refused() {
        let z = write(&sample(), Vec::new()).unwrap();
        for n in [0, 1, 40, 60, z.len() / 2, z.len() - 9] {
            assert!(read(&z[..n]).is_err());
        }
        // any flipped byte: an error or a picture, never a crash
        for i in (0..z.len()).step_by(37) {
            let mut d = z.clone();
            d[i] ^= 0x55;
            let _ = read(&d);
        }
        for bad in ["", "<stack>", "<stack/>", "<stack></stak>", "<stack><layer src='data/q.png'/></stack>"] {
            assert!(read(&other(bad)).is_err(), "{bad}");
        }
        assert!(parse(&"<a>".repeat(100_000)).is_none());
    }
}
