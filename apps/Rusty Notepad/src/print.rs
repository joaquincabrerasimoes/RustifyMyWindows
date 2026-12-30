//! Printing, and Page Setup with the header and footer of the old Notepad (&f file, &p page, &d date, &t time,
//! &l &c &r left, center, right, && an ampersand).

use crate::gui::{wz, HANDLE, HDC, HWND, LPARAM, RECT, WPARAM};
use crate::win::*;
use std::cell::RefCell;
use std::ptr::{null, null_mut};

#[derive(Clone)]
pub struct Page {
    pub header: String,
    pub footer: String,
    /// Left, top, right, bottom, in hundredths of a millimeter.
    pub margins: [i32; 4],
    /// The printer and paper chosen, for as long as the window is open.
    pub mode: HANDLE,
    pub names: HANDLE,
}
impl Default for Page {
    fn default() -> Page {
        Page { header: "&f".into(), footer: "Page &p".into(), margins: [1905; 4], mode: 0, names: 0 }
    }
}

// ---- Page Setup --------------------------------------------------------------------------------

thread_local! {
    /// Header and footer while the dialog is open.
    static TEXTS: RefCell<(String, String)> = const { RefCell::new((String::new(), String::new())) };
}
const HEADER: i32 = 30;
const FOOTER: i32 = 31;

/// Windows' dialog, with two fields more.
pub fn setup(owner: HWND, page: &mut Page) {
    TEXTS.with(|t| *t.borrow_mut() = (page.header.clone(), page.footer.clone()));
    let inches = uses_inches();
    // hundredths of a millimeter to thousandths of an inch
    let (to, from) = (|v: i32| if inches { (v * 1000 + 1270) / 2540 } else { v }, |v: i32| if inches { (v * 2540 + 500) / 1000 } else { v });
    unsafe {
        let mut d: PAGESETUPDLGW = std::mem::zeroed();
        d.lStructSize = std::mem::size_of::<PAGESETUPDLGW>() as u32;
        d.hwndOwner = owner;
        d.hDevMode = page.mode;
        d.hDevNames = page.names;
        // PSD_MARGINS | PSD_ENABLEPAGESETUPHOOK | PSD_INTHOUSANDTHSOFINCHES or PSD_INHUNDREDTHSOFMILLIMETERS
        d.Flags = 2 | 0x2000 | if inches { 4 } else { 8 };
        let m = page.margins.map(to);
        d.rtMargin = RECT::new(m[0], m[1], m[2], m[3]);
        d.lpfnPageSetupHook = Some(hook);
        let ok = PageSetupDlgW(&mut d) != 0;
        (page.mode, page.names) = (d.hDevMode, d.hDevNames);
        if ok {
            page.margins = [d.rtMargin.left, d.rtMargin.top, d.rtMargin.right, d.rtMargin.bottom].map(from);
            (page.header, page.footer) = TEXTS.with(|t| t.borrow().clone());
        }
    }
}
unsafe extern "system" fn hook(h: HWND, m: u32, wp: WPARAM, _: LPARAM) -> usize {
    match m {
        WM_INITDIALOG => {
            let dpi = GetDpiForWindow(h).max(96) as i32;
            let sc = |v: i32| v * dpi / 96;
            let more = sc(66);
            let place = |c: HWND| {
                let mut r = RECT::default();
                GetWindowRect(c, &mut r);
                MapWindowPoints(0, h, &mut r as *mut RECT as *mut _, 2);
                r
            };
            let ok = GetDlgItem(h, 1);
            let line = place(ok);
            // OK, Cancel, Printer... and Help go down
            for id in [1, 2, 0x402, 0x40E] {
                let b = GetDlgItem(h, id);
                if b != 0 {
                    let r = place(b);
                    MoveWindow(b, r.left, r.top + more, r.w(), r.h(), 0);
                }
            }
            let mut w = RECT::default();
            GetWindowRect(h, &mut w);
            SetWindowPos(h, 0, 0, 0, w.w(), w.h() + more, 2 | 4 | 0x10);
            let font = SendMessageW(ok, 0x31, 0, 0); // WM_GETFONT
            let width = client_rect(h).right;
            let make = |class: &str, text: &str, style: u32, ex: u32, id: i32, r: RECT| {
                let c = CreateWindowExW(ex, wz(class).as_ptr(), wz(text).as_ptr(), 0x5000_0000 | style, r.left, r.top, r.w(), r.h(), h, id as HANDLE, GetModuleHandleW(null()), null_mut());
                SendMessageW(c, WM_SETFONT, font as usize, 0);
            };
            let texts = TEXTS.with(|t| t.borrow().clone());
            for (i, (name, id, text)) in [("&Header:", HEADER, texts.0), ("&Footer:", FOOTER, texts.1)].into_iter().enumerate() {
                let y = line.top + i as i32 * sc(30);
                make("STATIC", name, 0, 0, -1, RECT::new(sc(14), y + sc(3), sc(80), y + sc(22)));
                make("EDIT", &text, 0x0001_0080, 0x200, id, RECT::new(sc(84), y, width - sc(14), y + sc(23)));
            }
        }
        WM_COMMAND if wp & 0xFFFF == 1 => {
            let get = |id| String::from_utf16_lossy(&window_text(GetDlgItem(h, id)));
            let v = (get(HEADER), get(FOOTER));
            TEXTS.with(|t| *t.borrow_mut() = v);
        }
        _ => {}
    }
    0
}

// ---- printing ----------------------------------------------------------------------------------

pub enum To {
    /// Ask for the printer.
    Ask,
    /// The default one (/p).
    Default,
    /// This one (/pt).
    Named(String),
}

/// A text with its font. `selected`: only that is printed when the user chooses Selection.
pub struct Job<'a> {
    pub name: &'a str,
    pub text: &'a [u16],
    pub selected: &'a [u16],
    pub font: LOGFONTW,
    /// Tenths of a point.
    pub points: i32,
}

/// False when the user cancelled.
pub fn print(owner: HWND, page: &mut Page, job: &Job, to: To) -> Result<bool, String> {
    let (mut from, mut last, mut text) = (1u32, u32::MAX, job.text);
    let dc = unsafe {
        match to {
            To::Named(p) => CreateDCW(null(), wz(&p).as_ptr(), null(), null()),
            _ => {
                let ask = matches!(to, To::Ask);
                let mut d: PRINTDLGW = std::mem::zeroed();
                d.lStructSize = std::mem::size_of::<PRINTDLGW>() as u32;
                d.hwndOwner = owner;
                if ask {
                    (d.hDevMode, d.hDevNames) = (page.mode, page.names);
                }
                // PD_RETURNDC, PD_USEDEVMODECOPIESANDCOLLATE, PD_NOSELECTION, PD_RETURNDEFAULT
                d.Flags = 0x100 | 0x4_0000 | if job.selected.is_empty() { 4 } else { 0 } | if ask { 0 } else { 0x400 };
                (d.nFromPage, d.nToPage, d.nMinPage, d.nMaxPage, d.nCopies) = (1, 1, 1, 9999, 1);
                if PrintDlgW(&mut d) == 0 {
                    return match CommDlgExtendedError() {
                        0 => Ok(false),
                        // PDERR_NODEVICES, PDERR_NODEFAULTPRN
                        0x1007 | 0x1008 => Err(tr!("There is no printer on this PC.").into()),
                        e => Err(tf!("Windows couldn't print (0x{0}).", format!("{:X}", e))),
                    };
                }
                if ask {
                    (page.mode, page.names) = (d.hDevMode, d.hDevNames);
                } else {
                    GlobalFree(d.hDevMode);
                    GlobalFree(d.hDevNames);
                }
                if d.Flags & 1 != 0 {
                    text = job.selected;
                } else if d.Flags & 2 != 0 {
                    (from, last) = (d.nFromPage as u32, d.nToPage as u32);
                }
                d.hDC
            }
        }
    };
    if dc == 0 {
        return Err(tr!("The printer isn't there.").into());
    }
    let r = unsafe { pages(dc, page, job, text, from, last) };
    unsafe { DeleteDC(dc) };
    r.map(|_| true)
}

unsafe fn pages(dc: HDC, page: &Page, job: &Job, text: &[u16], from: u32, last: u32) -> Result<(), String> {
    // LOGPIXELSX/Y, HORZRES, VERTRES, PHYSICALOFFSETX/Y, PHYSICALWIDTH/HEIGHT
    let (dx, dy, pw, ph) = (GetDeviceCaps(dc, 88), GetDeviceCaps(dc, 90), GetDeviceCaps(dc, 8), GetDeviceCaps(dc, 10));
    let (ox, oy, fw, fh) = (GetDeviceCaps(dc, 112), GetDeviceCaps(dc, 113), GetDeviceCaps(dc, 110), GetDeviceCaps(dc, 111));
    let px = |v: i32, dpi: i32| (v as i64 * dpi as i64 / 2540) as i32;
    let m = page.margins;
    // from the edge of the paper, but not outside of what the printer reaches
    let area = RECT::new((px(m[0], dx) - ox).max(0), (px(m[1], dy) - oy).max(0), (fw - px(m[2], dx) - ox).min(pw), (fh - px(m[3], dy) - oy).min(ph));
    let mut lf = job.font;
    lf.lfHeight = -(job.points * dy / 720).max(1);
    lf.lfWidth = 0;
    let font = CreateFontIndirectW(&lf);
    let old = SelectObject(dc, font);
    let mut z = SIZE::default();
    GetTextExtentPoint32W(dc, [b'X' as u16].as_ptr(), 1, &mut z);
    let (lh, tab) = (z.cy.max(1), z.cx.max(1) * 8);
    let (head, foot) = (!page.header.is_empty(), !page.footer.is_empty());
    // the header and footer have a line of room to the text
    let body = RECT::new(area.left, area.top + if head { lh * 2 } else { 0 }, area.right, area.bottom - if foot { lh * 2 } else { 0 });
    let mut result = Err(tr!("The margins leave no room on the page.").to_string());
    if body.w() > z.cx * 4 && body.h() >= lh {
        let doc = wz(job.name);
        let info = DOCINFOW { cbSize: std::mem::size_of::<DOCINFOW>() as i32, lpszDocName: doc.as_ptr(), lpszOutput: null(), lpszDatatype: null(), fwType: 0 };
        let per = (body.h() / lh) as usize;
        let now = now();
        result = Ok(());
        // cancelled by the user (a printer that writes to a file asks for its name) is no error
        if StartDocW(dc, &info) > 0 {
            let mut lines = Lines { dc, text, at: 0, width: body.w(), tab, done: false };
            let mut n = 1;
            loop {
                let list: Vec<&[u16]> = lines.by_ref().take(per).collect();
                if list.is_empty() && n > 1 || n > last {
                    break;
                }
                if n >= from {
                    let mut ok = StartPage(dc) > 0;
                    // a new page may forget the font
                    SelectObject(dc, font);
                    SetBkMode(dc, 1);
                    if head {
                        band(dc, &page.header, &area, area.top, job.name, n, &now);
                    }
                    for (i, l) in list.iter().enumerate().filter(|l| !l.1.is_empty()) {
                        TabbedTextOutW(dc, body.left, body.top + i as i32 * lh, l.as_ptr(), l.len() as i32, 1, &tab, body.left);
                    }
                    if foot {
                        band(dc, &page.footer, &area, area.bottom - lh, job.name, n, &now);
                    }
                    ok &= EndPage(dc) > 0;
                    if !ok {
                        AbortDoc(dc);
                        result = Err(tr!("The printer stopped.").into());
                        break;
                    }
                }
                if list.len() < per {
                    break;
                }
                n += 1;
            }
            if result.is_ok() {
                EndDoc(dc);
            }
        }
    }
    SelectObject(dc, old);
    DeleteObject(font);
    result
}

/// The lines as they fit on the paper.
struct Lines<'a> {
    dc: HDC,
    text: &'a [u16],
    at: usize,
    width: i32,
    tab: i32,
    done: bool,
}
impl<'a> Iterator for Lines<'a> {
    type Item = &'a [u16];
    fn next(&mut self) -> Option<&'a [u16]> {
        if self.done {
            return None;
        }
        let rest = &self.text[self.at..];
        let end = rest.iter().position(|c| *c == 13 || *c == 10).unwrap_or(rest.len());
        let line = &rest[..end];
        let n = self.fits(line);
        if n < end {
            // at the last space, or in the middle of a long word
            let cut = line[..n].iter().rposition(|c| *c == 32 || *c == 9).map_or(n, |i| i + 1);
            self.at += cut;
            return Some(&line[..cut]);
        }
        if end == rest.len() {
            self.done = true;
        } else {
            self.at += end + if rest[end] == 13 && rest.get(end + 1) == Some(&10) { 2 } else { 1 };
        }
        Some(line)
    }
}
impl Lines<'_> {
    /// How many characters fit, at least one.
    fn fits(&self, line: &[u16]) -> usize {
        // no line of paper holds more, and the size of a very long one would overflow
        let most = line.len().min(4096);
        let width = |n: usize| (unsafe { GetTabbedTextExtentW(self.dc, line.as_ptr(), n as i32, 1, &self.tab) } & 0xFFFF) as i32;
        if most == 0 {
            return 0;
        }
        // the answer has 16 bits: find where it stops fitting from below
        let mut lo = 1;
        let mut step = 32;
        while lo + step <= most && width(lo + step) <= self.width && width(lo + step) >= width(lo) {
            lo += step;
        }
        while step > 0 {
            while lo + step <= most && width(lo + step) <= self.width {
                lo += step;
            }
            step /= 2;
        }
        // not between the halves of a character
        if lo > 1 && lo < line.len() && (0xDC00..0xE000).contains(&line[lo]) {
            lo -= 1;
        }
        lo
    }
}

/// The three parts of a header or footer.
fn parts(s: &str, name: &str, page: u32, now: &(String, String, String)) -> [String; 3] {
    let mut out: [String; 3] = Default::default();
    // in the middle when it doesn't say
    let mut at = 1;
    let mut c = s.chars();
    while let Some(x) = c.next() {
        if x != '&' {
            out[at].push(x);
            continue;
        }
        match c.next().map(|c| c.to_ascii_lowercase()) {
            Some('l') => at = 0,
            Some('c') => at = 1,
            Some('r') => at = 2,
            Some('f') => out[at].push_str(name),
            Some('p') => out[at].push_str(&page.to_string()),
            Some('d') => out[at].push_str(&now.2),
            Some('t') => out[at].push_str(&now.0),
            Some('&') => out[at].push('&'),
            Some(o) => out[at].extend(['&', o]),
            None => out[at].push('&'),
        }
    }
    out
}
unsafe fn band(dc: HDC, s: &str, area: &RECT, y: i32, name: &str, page: u32, now: &(String, String, String)) {
    for (i, t) in parts(s, name, page, now).iter().enumerate().filter(|t| !t.1.is_empty()) {
        let w: Vec<u16> = t.encode_utf16().collect();
        let mut z = SIZE::default();
        GetTextExtentPoint32W(dc, w.as_ptr(), w.len() as i32, &mut z);
        let x = [area.left, area.left + (area.w() - z.cx) / 2, area.right - z.cx][i];
        TextOutW(dc, x, y, w.as_ptr(), w.len() as i32);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn header_codes() {
        let now = ("10:30".to_string(), "1/2/2026".to_string(), "Friday".to_string());
        assert_eq!(parts("&f", "a.txt", 1, &now), ["", "a.txt", ""]);
        assert_eq!(parts("&lA && B&rPage &p, &d &t", "a", 7, &now), ["A & B", "", "Page 7, Friday 10:30"]);
    }
}
