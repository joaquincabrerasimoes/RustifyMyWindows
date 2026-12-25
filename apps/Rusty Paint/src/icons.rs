//! Tool and shape icons, drawn with the same code as the shapes on the picture.

use crate::gui::HDC;
use crate::pix::*;
use crate::ui::Tool;
use crate::win::blit;

type P = (f32, f32);

/// Draw a tool's icon in a square of `n` pixels at (x, y), over a flat colour.
pub fn draw(dc: HDC, x: i32, y: i32, n: i32, tool: Tool, color: Px, back: Px) {
    let mut m = Mask::new(Rect::new(0, 0, n, n));
    // coordinates of 0..20
    let k = n as f32 / 20.0;
    let q = |v: &[P]| v.iter().map(|p| (p.0 * k, p.1 * k)).collect::<Vec<P>>();
    let w = 1.4 * k;
    let dashed = |m: &mut Mask, v: &[P], closed: bool| {
        // 2.2 on, 1.8 off
        let v = q(v);
        let mut left = 0.0f32;
        for i in 0..if closed { v.len() } else { v.len() - 1 } {
            let (a, b) = (v[i], v[(i + 1) % v.len()]);
            let len = ((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2)).sqrt();
            let mut t = left;
            while t < len {
                let at = |t: f32| (a.0 + (b.0 - a.0) * t / len, a.1 + (b.1 - a.1) * t / len);
                m.stroke(&[at(t.max(0.0)), at((t + 1.6 * k).clamp(0.0, len))], w, false);
                t += 4.0 * k;
            }
            left = t - len;
        }
    };
    let oval = |cx: f32, cy: f32, rx: f32, ry: f32| (0..40).map(|i| (cx + rx * (i as f32 * 0.15708).cos(), cy + ry * (i as f32 * 0.15708).sin())).collect::<Vec<P>>();
    let line = |m: &mut Mask, v: &[P], closed: bool| m.stroke(&q(v), w, closed);
    let solid = |m: &mut Mask, v: &[P]| m.fill(&[q(v)]);
    match tool {
        Tool::Select => dashed(&mut m, &[(2.5, 4.5), (17.5, 4.5), (17.5, 15.5), (2.5, 15.5)], true),
        Tool::Lasso => dashed(&mut m, &[(4.0, 6.0), (9.0, 3.0), (15.0, 4.0), (17.5, 9.0), (14.0, 13.0), (15.0, 17.0), (8.0, 16.0), (3.0, 12.0)], true),
        Tool::Pencil => {
            line(&mut m, &[(13.5, 3.0), (17.0, 6.5), (7.0, 16.5), (2.8, 17.2), (3.5, 13.0)], true);
            line(&mut m, &[(11.3, 5.2), (14.8, 8.7)], false);
            solid(&mut m, &[(2.4, 17.6), (3.2, 14.6), (5.4, 16.8)]);
        }
        Tool::Brush => {
            line(&mut m, &[(17.2, 2.8), (9.0, 10.4), (11.2, 12.2)], true);
            solid(&mut m, &[(8.2, 10.8), (10.8, 13.0), (9.8, 16.0), (6.5, 17.6), (2.5, 17.2), (4.4, 15.4), (5.0, 12.4)]);
        }
        Tool::Eraser => {
            line(&mut m, &[(11.5, 3.5), (17.0, 9.0), (9.5, 16.5), (6.5, 16.5), (3.0, 13.0), (3.0, 12.0)], true);
            line(&mut m, &[(7.0, 8.0), (12.5, 13.5)], false);
            line(&mut m, &[(9.5, 16.6), (17.0, 16.6)], false);
        }
        Tool::Fill => {
            line(&mut m, &[(8.0, 3.5), (15.0, 10.5), (8.5, 17.0), (2.0, 10.5)], true);
            solid(&mut m, &[(3.2, 10.4), (13.8, 10.4), (8.5, 15.8)]);
            line(&mut m, &[(8.0, 3.5), (6.0, 1.6)], false);
            let mut d = oval(17.0, 15.6, 1.7, 1.9);
            d.push((17.0, 11.6));
            solid(&mut m, &d[20..].iter().chain(&d[..20]).copied().collect::<Vec<_>>());
            solid(&mut m, &oval(17.0, 15.6, 1.7, 1.9));
        }
        Tool::Picker => {
            solid(&mut m, &[(12.0, 4.5), (15.0, 2.0), (18.0, 5.0), (15.5, 8.0)]);
            line(&mut m, &[(10.0, 5.2), (14.8, 10.0)], false);
            line(&mut m, &[(11.2, 6.4), (4.0, 13.6), (3.0, 17.0), (6.4, 16.0), (13.6, 8.8)], false);
        }
        Tool::Text => {
            line(&mut m, &[(3.5, 16.5), (10.0, 3.0), (16.5, 16.5)], false);
            line(&mut m, &[(6.0, 11.8), (14.0, 11.8)], false);
        }
        Tool::Hand => {
            line(&mut m, &oval(8.5, 8.5, 5.5, 5.5), true);
            line(&mut m, &[(12.6, 12.6), (17.5, 17.5)], false);
        }
        Tool::Line => line(&mut m, &[(3.0, 16.5), (17.0, 3.5)], false),
        Tool::Arrow => {
            line(&mut m, &[(3.0, 16.5), (14.0, 6.2)], false);
            solid(&mut m, &[(17.5, 3.0), (15.8, 9.4), (11.0, 4.4)]);
        }
        Tool::Curve => line(&mut m, &(0..=20).map(|i| (3.0 + 0.7 * i as f32, 10.0 - 6.0 * (i as f32 * 0.31416).sin())).collect::<Vec<_>>(), false),
        Tool::Rect => line(&mut m, &[(3.0, 5.0), (17.0, 5.0), (17.0, 15.0), (3.0, 15.0)], true),
        Tool::RoundRect => {
            let c = |x: f32, y: f32, a: i32| (0..=6).map(move |i| (x + 3.5 * ((a * 6 + i) as f32 * 0.2618).cos(), y + 3.5 * ((a * 6 + i) as f32 * 0.2618).sin()));
            line(&mut m, &c(13.5, 11.5, 0).chain(c(6.5, 11.5, 1)).chain(c(6.5, 8.5, 2)).chain(c(13.5, 8.5, 3)).collect::<Vec<_>>(), true);
        }
        Tool::Ellipse => line(&mut m, &oval(10.0, 10.0, 7.5, 5.5), true),
        Tool::Polygon => line(&mut m, &[(10.0, 2.8), (17.5, 8.4), (14.5, 16.8), (5.5, 16.8), (2.5, 8.4)], true),
    }
    let px: Vec<Px> = m.a.iter().map(|a| over(back, color, *a)).collect();
    blit(dc, x, y, n, n, &px);
}
