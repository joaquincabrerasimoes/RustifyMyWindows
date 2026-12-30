//! The App icons page of the Rusty Explorer section: for each of our programs, its icon or the one of
//! the Windows program it stands in for (appicons.rs).
use super::{Cp, Hot, Pen};
use crate::appicons::{self, APPS};
use crate::gfx;
use crate::sys::*;

impl Cp {
    pub(super) fn draw_app_icons(&self, p: &mut Pen) {
        p.para(tr!("Choose the icon of each app: the one of Rustify My Windows, or the original one of the Windows app it replaces. It shows on the app's windows, the taskbar, Start and its shortcuts."), p.t.dim);
        p.links_flow(&[("Rusty icons for all".to_string(), Hot::Icon(None, false)), (tr!("Windows icons for all").to_string(), Hot::Icon(None, true))], p.f.ui);
        p.gap(8);
        for i in (0..APPS.len()).filter(|&i| appicons::installed(i)) {
            p.icon_choice(i);
        }
    }
}

impl Pen<'_> {
    /// An app and its two icons, the chosen one framed.
    fn icon_choice(&mut self, i: usize) {
        let found = appicons::windows(i);
        let on_windows = appicons::is_windows(i);
        let (pad, w, gap) = (self.s(16), self.s(92), self.s(8));
        let r = gfx::rcw(self.x, self.y, self.w, self.s(88));
        self.y = r.bottom;
        if r.bottom < self.clip.top || r.top > self.clip.bottom {
            return;
        }
        self.card(&r, false);
        let left = r.right - pad - 2 * w - gap;
        let about = match &found {
            Some(f) => tf!("Windows: {0}", f.what),
            None if on_windows => tr!("The Windows app isn't on this PC any more. Its icon was kept").into(),
            None => tr!("The Windows app isn't on this PC, so its icon isn't either").into(),
        };
        let (x, tw) = (r.left + pad, left - r.left - 2 * pad);
        let h = self.text_height(&about, self.f.small, tw);
        let top = (r.top + r.bottom - self.s(22) - h) / 2;
        gfx::label(self.dc, APPS[i].name, &gfx::rcw(x, top, tw, self.s(22)), self.t.text, self.f.ui);
        gfx::text(self.dc, &about, &gfx::rcw(x, top + self.s(22), tw, h), self.t.dim, self.f.small, DT_WORDBREAK | DT_EDITCONTROL);

        let px = self.s(32);
        for (n, windows) in [false, true].into_iter().enumerate() {
            let b = gfx::rcw(left + n as i32 * (w + gap), r.top + self.s(8), w, self.s(72) - self.s(3));
            let there = !windows || found.is_some() || on_windows;
            let hot = Hot::Icon(Some(i), windows);
            let sel = windows == on_windows;
            let fill = if sel {
                gfx::blend(self.t.accent, self.t.bg, 0.16)
            } else if there && self.hover.as_ref() == Some(&hot) {
                self.t.hover
            } else {
                self.t.input
            };
            gfx::round_fill(self.dc, &b, self.s(4), fill);
            gfx::round_frame(self.dc, &b, self.s(4), if sel { self.t.accent } else { self.t.border });
            let (ix, iy) = ((b.left + b.right - px) / 2, b.top + self.s(8));
            if !windows {
                crate::thumbs::draw_hicon(self.dc, appicons::ours(i, px), ix, iy, px);
            } else if let Some(t) = found.as_ref().and_then(|f| f.at(px)) {
                let out = crate::thumbs::resample(t.pixels(), t.w as usize, t.h as usize, px as usize, px as usize);
                gfx::blend_pixels(self.dc, ix, iy, px, px, &out);
            } else if on_windows {
                crate::thumbs::draw_hicon(self.dc, appicons::hicon(i, px), ix, iy, px);
            } else {
                gfx::glyph(self.dc, self.f.icon, '\u{E711}', &gfx::rcw(ix, iy, px, px), self.t.dim);
            }
            let name = if windows { tr!("Windows") } else { tr!("Rusty") };
            gfx::text(self.dc, name, &gfx::rc(b.left, iy + px, b.right, b.bottom), if there { self.t.text } else { self.t.dim }, self.f.small, DT_SINGLELINE | DT_CENTER | DT_VCENTER);
            if there {
                self.hots.push((b, hot));
            }
        }
    }
}
