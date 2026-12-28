//! Undo and redo, as many steps as there were (the text control has one). It keeps a copy of the text:
//! what changed is what differs from it.

/// `old` was at `at`, and `new` is there now.
#[derive(Clone, Debug, PartialEq)]
pub struct Step {
    pub at: usize,
    pub old: Vec<u16>,
    pub new: Vec<u16>,
}
impl Step {
    fn size(&self) -> usize {
        (self.old.len() + self.new.len()) * 2 + 64
    }
}

#[derive(Default)]
pub struct History {
    pub text: Vec<u16>,
    undo: Vec<Step>,
    redo: Vec<Step>,
    /// How many steps there were when it was saved. None: that state can't be reached any more.
    saved: Option<usize>,
    /// The next typed character belongs to the last step.
    joining: bool,
    size: usize,
    /// A place and its line, to count from there.
    known: (usize, usize),
}

/// What undo may take, in bytes; the oldest steps go first.
const LIMIT: usize = 256 << 20;
/// Up to this length the whole text is compared; above it, what the caret says is trusted.
const COMPARE: usize = 1 << 21;

/// Is this place inside of a character or a CRLF?
fn inside(t: &[u16], i: usize) -> bool {
    i > 0 && i < t.len() && ((t[i - 1] == 13 && t[i] == 10) || ((0xD800..0xDC00).contains(&t[i - 1]) && (0xDC00..0xE000).contains(&t[i])))
}

/// (start, end in `a`, end in `b`) of what differs.
fn diff(a: &[u16], b: &[u16]) -> (usize, usize, usize) {
    let n = a.len().min(b.len());
    let mut p = a.iter().zip(b).take_while(|(x, y)| x == y).count();
    while inside(a, p) || inside(b, p) {
        p -= 1;
    }
    let mut s = a.iter().rev().zip(b.iter().rev()).take(n - p).take_while(|(x, y)| x == y).count();
    while s > 0 && (inside(a, a.len() - s) || inside(b, b.len() - s)) {
        s -= 1;
    }
    (p, a.len() - s, b.len() - s)
}
/// The same from the start of the selection before and the caret after, without looking at all of it.
fn guess(a: &[u16], b: &[u16], before: usize, caret: usize) -> Option<(usize, usize, usize)> {
    let end = (a.len() + caret).checked_sub(b.len())?;
    let p = before.min(caret).min(end);
    let same = |x: usize, y: usize| a.get(x) == b.get(y);
    (caret <= b.len() && end <= a.len() && (p == 0 || same(p - 1, p - 1)) && same(end, caret) && (end == a.len() || a.last() == b.last())).then_some((p, end, caret))
}

impl History {
    /// A text as it is in its file; `saved`: false for one that isn't in any.
    pub fn new(text: Vec<u16>, saved: bool) -> History {
        History { text, saved: saved.then_some(0), ..Default::default() }
    }
    pub fn modified(&self) -> bool {
        self.saved != Some(self.undo.len())
    }
    pub fn set_saved(&mut self) {
        self.saved = Some(self.undo.len());
        self.joining = false;
    }
    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }
    /// The caret was moved: what is typed now is another step.
    pub fn stop_joining(&mut self) {
        self.joining = false;
    }

    /// The control has another text now. `before`: where the selection started, `caret`: where it is.
    pub fn sync(&mut self, now: &[u16], before: usize, caret: usize) {
        let quick = (self.text.len().max(now.len()) > COMPARE).then(|| guess(&self.text, now, before, caret)).flatten();
        let (p, a, b) = quick.unwrap_or_else(|| diff(&self.text, now));
        if p == a && p == b {
            return;
        }
        let step = Step { at: p, old: self.text[p..a].to_vec(), new: now[p..b].to_vec() };
        self.replace(p, a, &step.new);
        self.add(step);
    }
    /// The control's text isn't what it should be: start again from there.
    pub fn reset(&mut self, now: Vec<u16>) {
        *self = History::new(now, false);
    }

    fn replace(&mut self, from: usize, to: usize, new: &[u16]) {
        // what is known about lines stays true up to just before the change
        let safe = from.saturating_sub(1);
        if self.known.0 > safe {
            self.known = if self.known.0 / 2 > safe { (0, 0) } else { (safe, self.known.1 - crate::text::count_breaks(&self.text, safe, self.known.0)) };
        }
        self.text.splice(from..to, new.iter().copied());
    }
    fn add(&mut self, s: Step) {
        if self.saved.is_some_and(|n| n > self.undo.len()) {
            self.saved = None;
        }
        self.size -= self.redo.drain(..).map(|r| r.size()).sum::<usize>();
        let typed = s.old.is_empty() && s.new.len() <= 2;
        let erased = s.new.is_empty() && s.old.len() <= 2;
        let at_save = self.saved == Some(self.undo.len());
        if let Some(l) = self.undo.last_mut().filter(|_| self.joining && !at_save) {
            let space = |c: Option<&u16>| c.is_some_and(|c| matches!(c, 9 | 10 | 13 | 32));
            let join = if typed && l.old.is_empty() && s.at == l.at + l.new.len() {
                // a step per word
                let same = !(space(l.new.last()) && !space(s.new.first())) && !matches!(l.new.last(), Some(10 | 13));
                if same {
                    l.new.extend_from_slice(&s.new);
                }
                same
            } else if erased && l.new.is_empty() && s.at + s.old.len() == l.at {
                // Backspace
                l.old.splice(0..0, s.old.iter().copied());
                l.at = s.at;
                true
            } else if erased && l.new.is_empty() && s.at == l.at {
                // Delete
                l.old.extend_from_slice(&s.old);
                true
            } else {
                false
            };
            if join {
                self.size += (s.old.len() + s.new.len()) * 2;
                return;
            }
        }
        self.joining = typed || erased;
        self.size += s.size();
        self.undo.push(s);
        let mut drop = 0;
        while self.size > LIMIT && drop + 1 < self.undo.len() {
            self.size -= self.undo[drop].size();
            drop += 1;
        }
        if drop > 0 {
            self.undo.drain(..drop);
            self.saved = self.saved.and_then(|n| n.checked_sub(drop));
        }
    }

    /// What to do in the control: put `new` where `old` is, at `at`.
    pub fn undo(&mut self) -> Option<Step> {
        let s = self.undo.pop()?;
        self.joining = false;
        self.replace(s.at, s.at + s.new.len(), &s.old);
        let back = Step { at: s.at, old: s.new.clone(), new: s.old.clone() };
        self.redo.push(s);
        Some(back)
    }
    pub fn redo(&mut self) -> Option<Step> {
        let s = self.redo.pop()?;
        self.joining = false;
        self.replace(s.at, s.at + s.old.len(), &s.new);
        self.undo.push(s.clone());
        Some(s)
    }

    /// (line, column) of a place, both from 0.
    pub fn place(&mut self, at: usize) -> (usize, usize) {
        let at = at.min(self.text.len());
        let (pos, line) = self.known;
        let line = if at >= pos {
            line + crate::text::count_breaks(&self.text, pos, at)
        } else if at > pos / 2 {
            line - crate::text::count_breaks(&self.text, at, pos)
        } else {
            crate::text::count_breaks(&self.text, 0, at)
        };
        self.known = (at, line);
        (line, at - crate::text::line_start(&self.text, at))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn w(s: &str) -> Vec<u16> {
        s.encode_utf16().collect()
    }

    #[test]
    fn undo_and_redo() {
        let mut h = History::new(w("one two"), true);
        assert!(!h.modified());
        // typing is a step per word
        for (t, c) in [("one two ", 8), ("one two t", 9), ("one two th", 10)] {
            h.sync(&w(t), c - 1, c);
        }
        assert!(h.modified());
        assert_eq!(h.undo().unwrap(), Step { at: 8, old: w("th"), new: vec![] });
        assert_eq!(h.text, w("one two "));
        h.undo();
        assert!(!h.modified() && !h.can_undo());
        h.redo();
        h.redo();
        assert_eq!(h.text, w("one two th"));
        h.set_saved();
        h.sync(&w("one two t"), 10, 9);
        assert!(h.modified());
        h.undo();
        assert!(!h.modified());
        // a new step after undoing: the saved state is gone when it was ahead
        h.undo();
        h.sync(&w("X"), 0, 1);
        h.undo();
        assert!(h.modified());
    }

    #[test]
    fn whole_characters() {
        // two emoji with the same first half, and a line ending that changes
        assert_eq!(diff(&w("a\u{1F600}"), &w("a\u{1F601}")), (1, 3, 3));
        assert_eq!(diff(&w("a\r\nb"), &w("a\nb")), (1, 3, 2));
        assert_eq!(diff(&w("aaa"), &w("aa")), (2, 3, 2));
    }

    #[test]
    fn guesses_like_the_diff() {
        let a = w("hello big world");
        assert_eq!(guess(&a, &w("hello bigg world"), 9, 10), Some((9, 9, 10)));
        assert_eq!(guess(&a, &w("hello bi world"), 9, 8), Some((8, 9, 8)));
        assert_eq!(guess(&a, &w("hello world"), 6, 6), Some((6, 10, 6)));
        assert_eq!(guess(&a, &w("hello small world"), 6, 11), Some((6, 9, 11)));
    }

    #[test]
    fn lines_after_changes() {
        let mut h = History::new(w("a\r\nb\r\nc\r\nd"), true);
        assert_eq!(h.place(10), (3, 1));
        h.sync(&w("a\r\nc\r\nd"), 3, 3);
        assert_eq!(h.place(7), (2, 1));
        assert_eq!(h.place(4), (1, 1));
        assert_eq!(h.place(0), (0, 0));
    }
}
