//! What a folder window writes down of itself to come back (comeback.rs): its tabs.
use super::*;
use crate::comeback::{self, Frame};

/// A window that comes back.
#[derive(Debug, PartialEq)]
pub(super) struct Place {
    tabs: Vec<Loc>,
    cur: usize,
    pub(super) frame: Frame,
}

impl Place {
    fn parse(text: &str, frame: Frame) -> Option<Place> {
        let mut p = Place { tabs: vec![], cur: 0, frame };
        for (k, v) in text.lines().filter_map(|l| l.split_once('=')) {
            match k {
                "cur" => p.cur = v.parse().unwrap_or(0),
                "tab" => p.tabs.extend(Loc::parse(v)),
                _ => {}
            }
        }
        p.cur = p.cur.min(p.tabs.len().saturating_sub(1));
        (!p.tabs.is_empty()).then_some(p)
    }
}
fn text(tabs: &[Loc], cur: usize) -> String {
    let mut s = format!("cur={cur}\n");
    for t in tabs {
        s += &format!("tab={}\n", t.key());
    }
    s
}

impl Explorer {
    /// The tabs of a window that comes back.
    pub(super) fn put_tabs(&mut self, p: &Place) {
        self.tabs = p.tabs.iter().enumerate().map(|(i, l)| Tab::new(i + 1, l.clone())).collect();
        self.next_tab = self.tabs.len() + 1;
        self.cur = p.cur;
        self.opt.restored = true;
    }
    /// The session or this process ends with this window open.
    pub(super) fn remember_window(&mut self, depth: usize) {
        if self.pick.is_some() {
            return;
        }
        let tabs: Vec<Loc> = self.tabs.iter().map(|t| if let Loc::Search(b, _) = &t.loc { (**b).clone() } else { t.loc.clone() }).collect();
        self.opt.saved = comeback::write(self.hwnd, depth, &text(&tabs, self.cur));
    }
    /// The sign-out was cancelled after all, and now the user closes the window.
    pub(super) fn forget_window(&mut self) {
        if std::mem::take(&mut self.opt.saved) {
            comeback::forget(self.hwnd);
        }
    }
}

/// Open a window again from what it wrote down.
pub fn come_back(text: &str, frame: Frame) {
    if let Some(p) = Place::parse(text, frame) {
        let loc = p.tabs[p.cur].clone();
        start_window(loc, None, Some(p));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_window_and_back() {
        let frame = Frame { at: gfx::rc(-10, 20, 900, 700), max: true, min: false, depth: 2 };
        let tabs = vec![Loc::Local("C:\\Users".into()), Loc::ThisPc];
        let all = frame.text() + &text(&tabs, 1);
        assert_eq!(Place::parse(&all, Frame::parse(&all)), Some(Place { tabs, cur: 1, frame }));
        assert_eq!(Place::parse("at=1,2,3,4\n", Frame::default()), None);
    }
}
