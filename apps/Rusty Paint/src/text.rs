//! Editable text: one field's text and caret, and the text tool's box on the picture.

use crate::pix::*;
use crate::win::{Font, Surface};

#[derive(Clone, PartialEq, Default, Debug)]
pub struct Edit {
    pub text: Vec<char>,
    pub caret: usize,
    /// Other end of the selected text.
    pub anchor: usize,
}

impl Edit {
    pub fn new(s: &str) -> Edit {
        let text: Vec<char> = s.chars().collect();
        Edit { caret: text.len(), anchor: 0, text }
    }
    pub fn string(&self) -> String {
        self.text.iter().collect()
    }
    pub fn range(&self) -> (usize, usize) {
        (self.caret.min(self.anchor), self.caret.max(self.anchor))
    }
    pub fn selected(&self) -> String {
        let (a, b) = self.range();
        self.text[a..b].iter().collect()
    }
    pub fn insert(&mut self, s: &str) {
        let (a, b) = self.range();
        let new: Vec<char> = s.chars().collect();
        self.caret = a + new.len();
        self.anchor = self.caret;
        self.text.splice(a..b, new);
    }
    pub fn set_caret(&mut self, i: usize, select: bool) {
        self.caret = i.min(self.text.len());
        if !select {
            self.anchor = self.caret;
        }
    }
    pub fn select_all(&mut self) {
        (self.anchor, self.caret) = (0, self.text.len());
    }
    /// Start and end of the line the caret is on.
    fn line(&self, at: usize) -> (usize, usize) {
        let a = self.text[..at].iter().rposition(|&c| c == '\n').map_or(0, |i| i + 1);
        let b = self.text[at..].iter().position(|&c| c == '\n').map_or(self.text.len(), |i| at + i);
        (a, b)
    }
    /// A key: arrows, Home, End, Backspace, Delete. True when it was one of these.
    pub fn key(&mut self, vk: usize, shift: bool, ctrl: bool) -> bool {
        let (a, b) = self.range();
        let word = |t: &[char], mut i: usize, back: bool| {
            let ch = |i: usize| t[if back { i - 1 } else { i }].is_alphanumeric();
            let end = |i: usize| if back { i == 0 } else { i == t.len() };
            let step = |i: usize| if back { i - 1 } else { i + 1 };
            while !end(i) && !ch(i) {
                i = step(i);
            }
            while !end(i) && ch(i) {
                i = step(i);
            }
            i
        };
        let left = if ctrl { word(&self.text, self.caret, true) } else { self.caret.saturating_sub(1) };
        let right = if ctrl { word(&self.text, self.caret, false) } else { (self.caret + 1).min(self.text.len()) };
        match vk {
            0x25 => self.set_caret(if a != b && !shift { a } else { left }, shift),
            0x27 => self.set_caret(if a != b && !shift { b } else { right }, shift),
            0x26 | 0x28 => {
                let (s, e) = self.line(self.caret);
                let col = self.caret - s;
                let to = if vk == 0x26 {
                    if s == 0 { 0 } else { (self.line(s - 1).0 + col).min(s - 1) }
                } else if e == self.text.len() {
                    e
                } else {
                    (e + 1 + col).min(self.line(e + 1).1)
                };
                self.set_caret(to, shift);
            }
            0x24 => self.set_caret(if ctrl { 0 } else { self.line(self.caret).0 }, shift),
            0x23 => self.set_caret(if ctrl { self.text.len() } else { self.line(self.caret).1 }, shift),
            0x08 | 0x2E => {
                if a == b {
                    self.anchor = if vk == 8 { left } else { right };
                }
                self.insert("");
            }
            _ => return false,
        }
        true
    }
}

/// Text being typed on the picture.
#[derive(Clone, PartialEq)]
pub struct TextDraft {
    pub x: i32,
    pub y: i32,
    pub edit: Edit,
    pub face: String,
    /// Height in pixels.
    pub size: i32,
    pub bold: bool,
    pub italic: bool,
    pub color: Px,
    /// Fills the box behind the text.
    pub back: Option<Px>,
}

/// Largest text picture, so a huge size can't use up the memory.
const MAX: i32 = 8192;

impl TextDraft {
    fn font(&self) -> Font {
        Font::new(&self.face, self.size.clamp(4, 2000), self.bold, self.italic)
    }
    fn lines(&self) -> Vec<Vec<u16>> {
        self.edit.string().split('\n').map(|l| l.encode_utf16().collect()).collect()
    }
    pub fn line_height(&self) -> i32 {
        self.font().size(&[]).1
    }
    /// The area of the text.
    pub fn frame(&self) -> Rect {
        let f = self.font();
        let lines = self.lines();
        let w = lines.iter().map(|l| f.size(l).0).max().unwrap_or(0).max(self.size / 2);
        // the last italic letter leans out of its cell
        let lean = if self.italic { self.size / 3 } else { 0 };
        Rect::new(self.x, self.y, w.saturating_add(lean).min(MAX), f.size(&[]).1.saturating_mul(lines.len() as i32).min(MAX))
    }
    pub fn mask(&self) -> Mask {
        // letters may start a little to the left of their cell
        let r = self.frame();
        let pad = self.size / 4 + 1;
        let r = Rect::new(r.x - pad, r.y, r.w + pad * 2, r.h);
        let Some(mut s) = Surface::new(r.w, r.h) else { return Mask::new(Rect::default()) };
        let f = self.font();
        let h = f.size(&[]).1;
        for (i, l) in self.lines().iter().enumerate() {
            f.draw(&s, pad, i as i32 * h, l);
        }
        Mask { r, a: s.pixels().iter().map(|p| p[1]).collect() }
    }
    /// Where the caret is before character `i`: x, y on the picture.
    pub fn caret_at(&self, i: usize) -> (i32, i32) {
        let f = self.font();
        let before = &self.edit.text[..i.min(self.edit.text.len())];
        let line = before.iter().filter(|c| **c == '\n').count() as i32;
        let start = before.iter().rposition(|&c| c == '\n').map_or(0, |i| i + 1);
        let s: Vec<u16> = before[start..].iter().collect::<String>().encode_utf16().collect();
        (self.x + f.size(&s).0, self.y + line * f.size(&[]).1)
    }
    /// The character position closest to a point of the picture.
    pub fn position(&self, x: i32, y: i32) -> usize {
        let h = self.line_height();
        let want = ((y - self.y).max(0) / h) as usize;
        let mut start = 0;
        let lines: Vec<&[char]> = self.edit.text.split(|c| *c == '\n').collect();
        let n = want.min(lines.len() - 1);
        for l in &lines[..n] {
            start += l.len() + 1;
        }
        (start..=start + lines[n].len()).min_by_key(|&i| (self.caret_at(i).0 - x).abs()).unwrap_or(start)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn editing() {
        let mut e = Edit::new("one two");
        e.set_caret(7, false);
        e.key(0x08, false, true);
        assert_eq!(e.string(), "one ");
        e.insert("x\nab");
        e.key(0x26, false, false);
        assert_eq!(e.caret, 2);
        e.key(0x28, false, false);
        assert_eq!((e.caret, e.text.len()), (8, 8));
        e.key(0x24, true, false);
        assert_eq!(e.selected(), "ab");
        e.key(0x2E, false, false);
        assert_eq!(e.string(), "one x\n");
        e.key(0x27, false, false);
        e.select_all();
        e.insert("");
        assert!(!e.key(0x41, false, false) && e.text.is_empty());
    }

    #[test]
    fn text_mask() {
        let mut t = TextDraft { x: 5, y: 7, edit: Edit::new("Hi\nthere"), face: "Segoe UI".into(), size: 24, bold: false, italic: false, color: [0, 0, 0, 255], back: None };
        let m = t.mask();
        assert!(m.a.iter().any(|&v| v == 255) && m.a.contains(&0));
        assert_eq!(t.caret_at(3).0, 5);
        assert_eq!(t.position(5, 7 + t.line_height() + 1), 3);
        assert_eq!(t.position(1000, 7), 2);
        t.edit = Edit::new(&"W".repeat(100_000));
        assert!(t.mask().r.w <= MAX * 2);
    }
}
