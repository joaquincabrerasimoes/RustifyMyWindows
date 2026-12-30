//! The clock: a dial, digits or both, of any time zone.
use crate::panel::{Canvas, Font, Opt};
use crate::store::Widget;
use crate::win::{self, Zone};
use std::f32::consts::TAU;

const SIDE: f32 = 156.0;

pub fn draw(w: &Widget, zones: &[Zone]) -> Canvas {
    let zone = zones.iter().find(|z| z.key == w.zone);
    let t = win::now(zone);
    let label = zone.map(|z| win::city(&z.name).to_string());
    let (dial, digits) = (w.face != "digital", w.face != "analog");
    // from top to bottom
    let mut h = 12.0;
    let at_dial = h;
    h += if dial { SIDE + 8.0 } else { 0.0 };
    let at_digits = h;
    h += if digits { 40.0 } else { 0.0 };
    let at_date = h;
    h += if w.date { 20.0 } else { 0.0 };
    let at_label = h;
    h += if label.is_some() { 20.0 } else { 0.0 };
    let wide = SIDE + 24.0;
    let mut c = Canvas::new(wide, h + 8.0).scale(w.size);
    if dial {
        let (x, y, r) = (wide / 2.0, at_dial + SIDE / 2.0, SIDE / 2.0);
        c.disc((x, y), r, "card");
        c.arc((x, y), r - 1.0, (0.0, 1.0), 2.0, "border");
        for i in 0..60 {
            let hour = i % 5 == 0;
            let at = |far: f32| {
                let (s, o) = (i as f32 / 60.0 * TAU).sin_cos();
                (x + far * s, y - far * o)
            };
            c.line(&[at(r - if hour { 15.0 } else { 10.0 }), at(r - 7.0)], if hour { 2.4 } else { 1.0 }, if hour { "text" } else { "dim/70" });
        }
        let mut hand = |turn: f32, from: f32, to: f32, width: f32, color: &str| {
            let (s, o) = (turn * TAU).sin_cos();
            c.line(&[(x - from * s, y + from * o), (x + to * s, y - to * o)], width, color);
        };
        let (s, m, h) = (t.second as f32, t.minute as f32, t.hour as f32);
        // (without seconds it is drawn again once a minute)
        let m = if w.seconds { m + s / 60.0 } else { m };
        hand((h % 12.0 + m / 60.0) / 12.0, 9.0, r * 0.52, 5.0, "text");
        hand(m / 60.0, 11.0, r * 0.76, 3.4, "text");
        if w.seconds {
            hand(s / 60.0, 15.0, r * 0.8, 1.4, "accent");
        }
        c.disc((x, y), 5.0, "accent");
        c.disc((x, y), 2.0, "card");
    }
    if digits {
        let text = win::time_text(&t, w.seconds);
        // (with seconds and AM or PM it is long)
        let size = if text.chars().count() > 8 { 24.0 } else { 30.0 };
        c.text([4.0, at_digits, wide - 8.0, 38.0], &text, Font { size, weight: 600, align: "center", color: "text" });
    }
    if w.date {
        c.text([6.0, at_date, wide - 12.0, 18.0], &win::date_text(&t, "ddd d MMM"), Font { size: 13.0, weight: 400, align: "center", color: "dim" });
    }
    if let Some(l) = label {
        c.text([6.0, at_label, wide - 12.0, 18.0], &l, Font { size: 13.0, weight: 600, align: "center", color: "text" });
    }
    c
}

pub fn menu(w: &Widget, zones: &[Zone]) -> Vec<Opt> {
    let face = |id: &str, label: &str| Opt::new(&format!("face:{id}"), label).on(w.face == id);
    let of = |from: i32, to: i32| zones.iter().filter(|z| (from..=to).contains(&-z.bias)).map(|z| Opt::new(&format!("zone:{}", z.key), &z.name).on(z.key == w.zone)).collect();
    vec![
        face("analog", tr!("Dial")),
        face("digital", tr!("Digits")),
        face("both", tr!("Dial and digits")),
        Opt::line(),
        Opt::new("seconds", tr!("Show the seconds")).on(w.seconds),
        Opt::new("date", tr!("Show the date")).on(w.date),
        Opt::sub(
            tr!("Time zone"),
            vec![
                Opt::new("zone:", tr!("The one of this PC")).on(w.zone.is_empty()),
                Opt::sub("UTC\u{2212}12 \u{2013} UTC\u{2212}3", of(-900, -180)),
                Opt::sub("UTC\u{2212}2 \u{2013} UTC+4", of(-179, 299)),
                Opt::sub("UTC+5 \u{2013} UTC+14", of(300, 900)),
            ],
        ),
    ]
}
