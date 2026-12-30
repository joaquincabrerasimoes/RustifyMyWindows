//! Questions and forms, drawn over the window. They hold what is being typed; ui.rs acts on them.

use crate::files::Format;
use crate::pix::Px;
use crate::text::Edit;
use std::path::PathBuf;

/// What waits for the answer about unsaved changes.
#[derive(Clone, PartialEq, Debug)]
pub enum After {
    New,
    Open(Option<PathBuf>),
    Quit,
}

/// What a button does.
#[derive(Clone, PartialEq, Debug)]
pub enum Act {
    Close,
    /// Apply the form.
    Ok,
    /// Save, then go on.
    SaveThen(After),
    /// Go on without saving.
    Go(After),
    SaveAs(Option<Format>),
    /// Save there: the questions up to this one have been answered.
    Save(PathBuf, Format, u8),
    Recover(PathBuf, Option<PathBuf>),
    Forget(PathBuf),
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Message,
    New,
    Resize,
    Canvas,
    Rename,
    /// Which of the two colours.
    Color(usize),
}

pub struct Field {
    pub label: &'static str,
    pub edit: Edit,
    /// Only digits, and a minus sign when true inside.
    pub number: Option<bool>,
}

pub struct Dialog {
    pub kind: Kind,
    pub title: String,
    pub text: String,
    pub fields: Vec<Field>,
    pub checks: Vec<(&'static str, bool)>,
    pub buttons: Vec<(String, Act)>,
    /// The field, then check, then button with the keyboard.
    pub focus: usize,
    pub error: String,
    /// The size a resize starts from.
    pub size: (i32, i32),
    /// Hue 0..360, saturation and value 0..=1, alpha: the colour being chosen.
    pub hsv: [f32; 4],
}

impl Dialog {
    pub fn message(title: &str, text: &str, buttons: &[(&str, Act)]) -> Dialog {
        Dialog {
            kind: Kind::Message,
            title: title.into(),
            text: text.into(),
            fields: Vec::new(),
            checks: Vec::new(),
            buttons: buttons.iter().map(|b| (b.0.to_string(), b.1.clone())).collect(),
            focus: 0,
            error: String::new(),
            size: (0, 0),
            hsv: [0.0; 4],
        }
    }
    pub fn form(kind: Kind, title: &str, ok: &str) -> Dialog {
        Dialog { kind, ..Dialog::message(title, "", &[(ok, Act::Ok), (tr!("Cancel"), Act::Close)]) }
    }
    pub fn number(mut self, label: &'static str, v: i32, minus: bool) -> Dialog {
        self.fields.push(Field { label, edit: Edit::new(&v.to_string()), number: Some(minus) });
        self
    }
    pub fn text(mut self, label: &'static str, v: &str) -> Dialog {
        self.fields.push(Field { label, edit: Edit::new(v), number: None });
        self
    }
    pub fn check(mut self, label: &'static str, on: bool) -> Dialog {
        self.checks.push((label, on));
        self
    }
    pub fn value(&self, i: usize) -> Option<i32> {
        self.fields.get(i)?.edit.string().trim().parse().ok()
    }
    pub fn set(&mut self, i: usize, v: i32) {
        if self.value(i) != Some(v) {
            self.fields[i].edit = Edit::new(&v.to_string());
        }
    }
    pub fn stops(&self) -> usize {
        self.fields.len() + self.checks.len() + self.buttons.len()
    }

    /// After typing in a field: keep the others in step.
    pub fn typed(&mut self, i: usize) {
        self.error.clear();
        match self.kind {
            Kind::Resize => {
                let (w, h) = self.size;
                let keep = self.checks[0].1;
                match (i, self.value(i)) {
                    (0, Some(v)) if keep => self.set(1, (v as i64 * h as i64 / w as i64).clamp(1, 1_000_000) as i32),
                    (1, Some(v)) if keep => self.set(0, (v as i64 * w as i64 / h as i64).clamp(1, 1_000_000) as i32),
                    (2, Some(v)) => {
                        let by = |n: i32| (n as i64 * v as i64 / 100).clamp(1, 1_000_000) as i32;
                        self.set(0, by(w));
                        self.set(1, by(h));
                    }
                    _ => {}
                }
            }
            Kind::Color(_) => {
                if i == 4 {
                    let s = self.fields[4].edit.string();
                    let s = s.trim().trim_start_matches('#');
                    if let (6, Ok(v)) = (s.len(), u32::from_str_radix(s, 16)) {
                        self.hsv = to_hsv([v as u8, (v >> 8) as u8, (v >> 16) as u8, self.color()[3]], self.hsv);
                        self.show_color(4);
                    }
                    return;
                }
                let v = |i: usize, max: i32| self.value(i).unwrap_or(0).clamp(0, max);
                let a = (v(3, 100) * 255 + 50) / 100;
                self.hsv = to_hsv([v(2, 255) as u8, v(1, 255) as u8, v(0, 255) as u8, a as u8], self.hsv);
                self.show_color(i);
            }
            _ => {}
        }
    }

    pub fn color(&self) -> Px {
        from_hsv(self.hsv)
    }
    /// Show the colour in the fields, except the one being typed in.
    pub fn show_color(&mut self, but: usize) {
        let c = self.color();
        for (i, v) in [c[2] as i32, c[1] as i32, c[0] as i32, (c[3] as i32 * 100 + 127) / 255].into_iter().enumerate() {
            if i != but {
                self.set(i, v);
            }
        }
        if but != 4 {
            self.fields[4].edit = Edit::new(&format!("{:02X}{:02X}{:02X}", c[2], c[1], c[0]));
        }
    }
}

pub fn from_hsv(c: [f32; 4]) -> Px {
    let f = |n: f32| {
        let k = (n + c[0] / 60.0) % 6.0;
        ((c[2] - c[2] * c[1] * k.min(4.0 - k).clamp(0.0, 1.0)) * 255.0 + 0.5) as u8
    };
    [f(1.0), f(3.0), f(5.0), (c[3] * 255.0 + 0.5) as u8]
}

/// Greys have no hue and black no saturation: those are taken from `was`.
pub fn to_hsv(p: Px, was: [f32; 4]) -> [f32; 4] {
    let (b, g, r) = (p[0] as f32 / 255.0, p[1] as f32 / 255.0, p[2] as f32 / 255.0);
    let (hi, lo) = (r.max(g).max(b), r.min(g).min(b));
    let d = hi - lo;
    let h = if d == 0.0 {
        was[0]
    } else if hi == r {
        60.0 * ((g - b) / d).rem_euclid(6.0)
    } else if hi == g {
        60.0 * ((b - r) / d + 2.0)
    } else {
        60.0 * ((r - g) / d + 4.0)
    };
    [h, if hi == 0.0 { was[1] } else { d / hi }, hi, p[3] as f32 / 255.0]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours_there_and_back() {
        for i in 0..4096u32 {
            let p = [(i * 37) as u8, (i * 91 >> 2) as u8, (i * 53 >> 3) as u8, i as u8];
            assert_eq!(from_hsv(to_hsv(p, [0.0; 4])), p);
        }
    }

    #[test]
    fn linked_fields() {
        let mut d = Dialog::form(Kind::Resize, "", "").number("", 200, false).number("", 100, false).number("", 100, false).check("", true);
        d.size = (200, 100);
        d.fields[0].edit = Edit::new("50");
        d.typed(0);
        assert_eq!(d.value(1), Some(25));
        d.fields[2].edit = Edit::new("300");
        d.typed(2);
        assert_eq!((d.value(0), d.value(1)), (Some(600), Some(300)));
    }
}
