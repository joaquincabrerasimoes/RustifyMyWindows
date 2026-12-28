//! Searching in the text.

use std::sync::OnceLock;

#[link(name = "user32", kind = "raw-dylib")]
extern "system" {
    fn CharLowerBuffW(s: *mut u16, n: u32) -> u32;
}

/// Every UTF-16 unit in lower case.
fn lower() -> &'static [u16] {
    static T: OnceLock<Vec<u16>> = OnceLock::new();
    T.get_or_init(|| {
        let mut t: Vec<u16> = (0..=u16::MAX).collect();
        unsafe { CharLowerBuffW(t.as_mut_ptr(), t.len() as u32) };
        t
    })
}

pub struct Finder {
    what: Vec<u16>,
    case: bool,
}
impl Finder {
    pub fn new(what: &[u16], case: bool) -> Finder {
        Finder { what: if case { what.to_vec() } else { what.iter().map(|&c| lower()[c as usize]).collect() }, case }
    }
    pub fn len(&self) -> usize {
        self.what.len()
    }
    pub fn is_at(&self, t: &[u16], i: usize) -> bool {
        let Some(part) = t.get(i..i + self.what.len()) else { return false };
        if self.case {
            part == self.what
        } else {
            let l = lower();
            part.iter().zip(&self.what).all(|(a, b)| l[*a as usize] == *b)
        }
    }
    /// The first one that starts at `from` or later.
    pub fn next(&self, t: &[u16], from: usize) -> Option<usize> {
        let last = t.len().checked_sub(self.what.len().max(1))?;
        (from..=last).find(|&i| self.is_at(t, i))
    }
    /// The last one that ends at `to` or before.
    pub fn previous(&self, t: &[u16], to: usize) -> Option<usize> {
        let last = to.min(t.len()).checked_sub(self.what.len().max(1))?;
        (0..=last).rev().find(|&i| self.is_at(t, i))
    }
    /// All replaced: (start, end, what is there instead) of the part that changes, and how many.
    pub fn replace_all(&self, t: &[u16], with: &[u16]) -> Option<(usize, usize, Vec<u16>, usize)> {
        let first = self.next(t, 0)?;
        let (mut out, mut at, mut n) = (Vec::new(), first, 0);
        let mut end = first;
        while let Some(i) = self.next(t, at) {
            out.extend_from_slice(&t[end..i]);
            out.extend_from_slice(with);
            at = i + self.len();
            end = at;
            n += 1;
        }
        Some((first, end, out, n))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn w(s: &str) -> Vec<u16> {
        s.encode_utf16().collect()
    }

    #[test]
    fn finds() {
        let t = w("Año nuevo, AÑO viejo");
        let f = Finder::new(&w("año"), false);
        assert_eq!((f.next(&t, 0), f.next(&t, 1), f.next(&t, 12)), (Some(0), Some(11), None));
        assert_eq!((f.previous(&t, t.len()), f.previous(&t, 13), f.previous(&t, 2)), (Some(11), Some(0), None));
        assert_eq!(Finder::new(&w("AÑO"), true).next(&t, 0), Some(11));
        assert!(Finder::new(&w("long"), true).next(&w("lo"), 0).is_none());
        let (a, b, new, n) = Finder::new(&w("aa"), true).replace_all(&w("xaaaay"), &w("b")).unwrap();
        assert_eq!((a, b, new, n), (1, 5, w("bb"), 2));
    }
}
