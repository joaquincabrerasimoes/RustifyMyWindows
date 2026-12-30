//! The window: display, keypads per mode, history panel, converter. Drawn by hand; the clickable
//! areas are collected while painting.

use crate::calc::{format_real, group_digits, Angle, Calc, Fun, Kind, Op, Val};
use crate::convert::{convert, CATEGORIES, TEMPERATURE};
use crate::gui::*;

const APP: &str = "RustyCalculator";

#[derive(Clone, Copy, PartialEq, Debug)]
enum Mode {
    Calc(Kind),
    /// Index in CATEGORIES.
    Convert(usize),
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Key {
    Digit(u32),
    Dot,
    Op(Op),
    Fun(Fun),
    Equals,
    Clear,
    ClearEntry,
    Back,
    Negate,
    Percent,
    Open,
    Close,
    Const(f64),
    Exponent,
    Second,
    Hyp,
    Angle,
    Bits,
    Radix(u32),
    MemClear,
    MemRecall,
    MemAdd,
    MemSub,
    MemStore,
    Menu,
    History,
    HistoryItem(usize),
    HistoryClear,
    From,
    To,
    Swap,
}

#[derive(Clone, Copy, PartialEq)]
enum Style {
    Number,
    Function,
    Accent,
    /// No background until hovered.
    Flat,
}

struct Button {
    label: String,
    key: Key,
    style: Style,
    icon: bool,
}

fn b(label: &str, key: Key, style: Style) -> Button {
    Button { label: label.into(), key, style, icon: false }
}
fn num(d: u32) -> Button {
    b(&char::from_digit(d, 16).unwrap_or('0').to_ascii_uppercase().to_string(), Key::Digit(d), Style::Number)
}
fn f(label: &str, key: Key) -> Button {
    b(label, key, Style::Function)
}
fn back() -> Button {
    Button { label: "\u{E750}".into(), key: Key::Back, style: Style::Function, icon: true }
}

struct Converter {
    from: usize,
    to: usize,
    entry: String,
}

struct Ui {
    look: Look,
    hwnd: HWND,
    mode: Mode,
    calc: Calc,
    conv: Converter,
    second: bool,
    hyp: bool,
    show_history: bool,
    history_scroll: usize,
    hits: Vec<(RECT, Key)>,
    hover: Option<Key>,
    down: Option<Key>,
}

fn saved_mode() -> Mode {
    let mode = load_settings(APP).iter().find(|s| s.0 == "mode").map(|s| s.1.clone()).unwrap_or_default();
    match mode.as_str() {
        "scientific" => Mode::Calc(Kind::Scientific),
        "programmer" => Mode::Calc(Kind::Programmer),
        m => CATEGORIES.iter().position(|c| c.name == m).map_or(Mode::Calc(Kind::Standard), Mode::Convert),
    }
}

pub fn run() {
    let mode = saved_mode();
    let mut ui = Ui {
        look: Look::new(),
        hwnd: 0,
        mode,
        calc: Calc::new(Kind::Standard),
        conv: Converter { from: 0, to: 1, entry: "1".into() },
        second: false,
        hyp: false,
        show_history: false,
        history_scroll: 0,
        hits: vec![],
        hover: None,
        down: None,
    };
    ui.set_mode(mode);
    crate::gui::run("RustyCalculatorWindow", "Rusty Calculator", 360, 580, ui);
}

impl Ui {
    fn set_mode(&mut self, mode: Mode) {
        self.mode = mode;
        match mode {
            Mode::Calc(k) => self.calc.set_kind(k),
            Mode::Convert(c) => {
                let (from, to) = CATEGORIES[c].start;
                self.conv = Converter { from, to, entry: "1".into() };
            }
        }
        self.second = false;
        self.hyp = false;
        self.show_history = false;
        let name = match mode {
            Mode::Calc(Kind::Standard) => "standard",
            Mode::Calc(Kind::Scientific) => "scientific",
            Mode::Calc(Kind::Programmer) => "programmer",
            Mode::Convert(c) => CATEGORIES[c].name,
        };
        save_settings(APP, &[("mode", name.to_string())]);
    }

    fn title(&self) -> &'static str {
        match self.mode {
            Mode::Calc(Kind::Standard) => tr!("Standard"),
            Mode::Calc(Kind::Scientific) => tr!("Scientific"),
            Mode::Calc(Kind::Programmer) => tr!("Programmer"),
            Mode::Convert(c) => CATEGORIES[c].name,
        }
    }

    fn keypad(&self) -> Vec<Vec<Button>> {
        use Style::*;
        let op = |s: &str, o: Op| f(s, Key::Op(o));
        let fun = |s: &str, x: Fun| f(s, Key::Fun(x));
        let eq = || b("=", Key::Equals, Accent);
        let neg = || b("\u{00B1}", Key::Negate, Number);
        let dot = || b(".", Key::Dot, Number);
        let (add, sub, mul, div) = (|| op("+", Op::Add), || op("\u{2212}", Op::Sub), || op("\u{00D7}", Op::Mul), || op("\u{00F7}", Op::Div));
        match self.mode {
            Mode::Convert(c) => vec![
                vec![f("\u{21C5}", Key::Swap), f("CE", Key::ClearEntry), back()],
                vec![num(7), num(8), num(9)],
                vec![num(4), num(5), num(6)],
                vec![num(1), num(2), num(3)],
                vec![if c == TEMPERATURE { neg() } else { b("", Key::Negate, Flat) }, num(0), dot()],
            ],
            Mode::Calc(Kind::Standard) => vec![
                vec![f("%", Key::Percent), f("CE", Key::ClearEntry), f("C", Key::Clear), back()],
                vec![fun("1/x", Fun::Inv), fun("x\u{00B2}", Fun::Sqr), fun("\u{221A}x", Fun::Sqrt), div()],
                vec![num(7), num(8), num(9), mul()],
                vec![num(4), num(5), num(6), sub()],
                vec![num(1), num(2), num(3), add()],
                vec![neg(), num(0), dot(), eq()],
            ],
            Mode::Calc(Kind::Scientific) => {
                let s = self.second;
                let angle = match self.calc.angle {
                    Angle::Deg => "DEG",
                    Angle::Rad => "RAD",
                    Angle::Grad => "GRAD",
                };
                let (sin, cos, tan) = match (s, self.hyp) {
                    (false, false) => (fun("sin", Fun::Sin), fun("cos", Fun::Cos), fun("tan", Fun::Tan)),
                    (true, false) => (fun("sin\u{207B}\u{00B9}", Fun::Asin), fun("cos\u{207B}\u{00B9}", Fun::Acos), fun("tan\u{207B}\u{00B9}", Fun::Atan)),
                    (false, true) => (fun("sinh", Fun::Sinh), fun("cosh", Fun::Cosh), fun("tanh", Fun::Tanh)),
                    (true, true) => (fun("sinh\u{207B}\u{00B9}", Fun::Asinh), fun("cosh\u{207B}\u{00B9}", Fun::Acosh), fun("tanh\u{207B}\u{00B9}", Fun::Atanh)),
                };
                let on = |x: bool| if x { Accent } else { Function };
                vec![
                    vec![f(angle, Key::Angle), b("hyp", Key::Hyp, on(self.hyp)), sin, cos, tan],
                    vec![b("2nd", Key::Second, on(s)), f("\u{03C0}", Key::Const(std::f64::consts::PI)), f("e", Key::Const(std::f64::consts::E)), f("C", Key::Clear), back()],
                    vec![if s { fun("x\u{00B3}", Fun::Cube) } else { fun("x\u{00B2}", Fun::Sqr) }, fun("1/x", Fun::Inv), fun("|x|", Fun::Abs), f("exp", Key::Exponent), op("mod", Op::Mod)],
                    vec![if s { fun("\u{221B}x", Fun::Cbrt) } else { fun("\u{221A}x", Fun::Sqrt) }, f("(", Key::Open), f(")", Key::Close), fun("n!", Fun::Fact), div()],
                    vec![if s { op("\u{02B8}\u{221A}x", Op::Root) } else { op("x\u{02B8}", Op::Pow) }, num(7), num(8), num(9), mul()],
                    vec![if s { fun("2\u{02E3}", Fun::Pow2) } else { fun("10\u{02E3}", Fun::Pow10) }, num(4), num(5), num(6), sub()],
                    vec![if s { fun("log\u{2082}", Fun::Log2) } else { fun("log", Fun::Log) }, num(1), num(2), num(3), add()],
                    vec![if s { fun("e\u{02E3}", Fun::Exp) } else { fun("ln", Fun::Ln) }, neg(), num(0), dot(), eq()],
                ]
            }
            Mode::Calc(Kind::Programmer) => {
                let word = match self.calc.bits {
                    64 => "QWORD",
                    32 => "DWORD",
                    16 => "WORD",
                    _ => "BYTE",
                };
                vec![
                    vec![f(word, Key::Bits), op("AND", Op::And), op("OR", Op::Or), op("XOR", Op::Xor), fun("NOT", Fun::Not)],
                    vec![op("NAND", Op::Nand), op("NOR", Op::Nor), fun("RoL", Fun::Rol), fun("RoR", Fun::Ror), f("CE", Key::ClearEntry)],
                    vec![num(10), op("<<", Op::Shl), op(">>", Op::Shr), f("C", Key::Clear), back()],
                    vec![num(11), f("(", Key::Open), f(")", Key::Close), op("mod", Op::Mod), div()],
                    vec![num(12), num(7), num(8), num(9), mul()],
                    vec![num(13), num(4), num(5), num(6), sub()],
                    vec![num(14), num(1), num(2), num(3), add()],
                    vec![num(15), neg(), num(0), dot(), eq()],
                ]
            }
        }
    }

    fn enabled(&self, key: Key) -> bool {
        match (self.mode, key) {
            (Mode::Convert(c), Key::Negate) => c == TEMPERATURE,
            (Mode::Calc(_), Key::Digit(d)) => d < self.calc.radix,
            (Mode::Calc(k), Key::Dot) => k != Kind::Programmer,
            (_, Key::MemClear | Key::MemRecall) => self.calc.memory.is_some(),
            _ => true,
        }
    }

    // ---- actions ----

    fn press(&mut self, key: Key) {
        if !self.enabled(key) {
            return;
        }
        match key {
            Key::Menu => return self.pick_mode(),
            Key::From | Key::To => return self.pick_unit(key == Key::From),
            _ => {}
        }
        if let Mode::Convert(_) = self.mode {
            self.press_converter(key);
        } else {
            self.press_calc(key);
        }
        redraw(self.hwnd);
    }

    fn press_calc(&mut self, key: Key) {
        let c = &mut self.calc;
        match key {
            Key::Digit(d) => c.digit(d),
            Key::Dot => c.dot(),
            Key::Op(o) => c.op(o),
            Key::Fun(x) => c.fun(x),
            Key::Equals => {
                c.equals();
                self.history_scroll = 0;
            }
            Key::Clear => c.clear(),
            Key::ClearEntry => c.clear_entry(),
            Key::Back => c.backspace(),
            Key::Negate => c.negate(),
            Key::Percent => c.percent(),
            Key::Open => c.open(),
            Key::Close => c.close(),
            Key::Const(v) => c.load(Val::F(v)),
            Key::Exponent => c.exponent(),
            Key::Second => self.second = !self.second,
            Key::Hyp => self.hyp = !self.hyp,
            Key::Angle => {
                c.angle = match c.angle {
                    Angle::Deg => Angle::Rad,
                    Angle::Rad => Angle::Grad,
                    Angle::Grad => Angle::Deg,
                }
            }
            Key::Bits => c.cycle_bits(),
            Key::Radix(r) => c.set_radix(r),
            Key::MemClear => c.memory = None,
            Key::MemRecall => c.memory_recall(),
            Key::MemAdd => c.memory_add(Op::Add),
            Key::MemSub => c.memory_add(Op::Sub),
            Key::MemStore => c.memory_store(),
            Key::History => self.show_history = !self.show_history,
            Key::HistoryClear => {
                c.history.clear();
                self.history_scroll = 0;
            }
            Key::HistoryItem(i) => {
                if let Some(v) = c.history.get(i).map(|h| h.value) {
                    c.load(v);
                }
                self.show_history = false;
            }
            Key::Menu | Key::From | Key::To | Key::Swap => {}
        }
    }

    fn press_converter(&mut self, key: Key) {
        let e = &mut self.conv.entry;
        match key {
            Key::Digit(d) if d < 10 && e.len() < 16 => {
                if e == "0" || e == "-0" {
                    e.pop();
                }
                e.push((b'0' + d as u8) as char);
            }
            Key::Dot if !e.contains('.') => e.push('.'),
            Key::Back => {
                e.pop();
                if e.is_empty() || e == "-" {
                    *e = "0".into();
                }
            }
            Key::Clear | Key::ClearEntry => *e = "0".into(),
            Key::Negate => match e.strip_prefix('-') {
                Some(p) => *e = p.to_string(),
                None => e.insert(0, '-'),
            },
            Key::Swap => std::mem::swap(&mut self.conv.from, &mut self.conv.to),
            _ => {}
        }
    }

    fn converted(&self, cat: usize) -> f64 {
        convert(cat, self.conv.from, self.conv.to, self.conv.entry.trim_end_matches('.').parse().unwrap_or(0.0))
    }

    fn pick_mode(&mut self) {
        let mut modes = vec![Some(Mode::Calc(Kind::Standard)), Some(Mode::Calc(Kind::Scientific)), Some(Mode::Calc(Kind::Programmer)), None];
        modes.extend((0..CATEGORIES.len()).map(|c| Some(Mode::Convert(c))));
        let names = [tr!("Standard"), tr!("Scientific"), tr!("Programmer"), ""].into_iter().chain(CATEGORIES.iter().map(|c| c.name));
        let items: Vec<(String, bool)> = names.zip(&modes).map(|(n, m)| (n.to_string(), *m == Some(self.mode))).collect();
        let (x, y) = (self.look.sc(8), self.look.sc(44));
        if let Some(Some(m)) = menu(self.hwnd, x, y, &items).map(|i| modes[i]) {
            self.set_mode(m);
        }
        self.hover = None;
        redraw(self.hwnd);
    }

    fn pick_unit(&mut self, from: bool) {
        let Mode::Convert(c) = self.mode else { return };
        let key = if from { Key::From } else { Key::To };
        let cur = if from { self.conv.from } else { self.conv.to };
        let Some(r) = self.hits.iter().find(|h| h.1 == key).map(|h| h.0) else { return };
        let items: Vec<(String, bool)> = CATEGORIES[c].units.iter().enumerate().map(|(i, u)| (u.0.to_string(), i == cur)).collect();
        if let Some(i) = menu(self.hwnd, r.left, r.bottom, &items) {
            if from {
                self.conv.from = i;
            } else {
                self.conv.to = i;
            }
        }
        self.hover = None;
        redraw(self.hwnd);
    }

    fn copy(&self) {
        let s = match self.mode {
            Mode::Convert(c) => format_real(self.converted(c)),
            _ if self.calc.is_error() => return,
            _ => self.calc.plain(),
        };
        copy_text(self.hwnd, &s);
    }

    fn paste(&mut self) {
        let Some(s) = paste_text(self.hwnd) else { return };
        match self.mode {
            Mode::Calc(_) => self.calc.paste(&s),
            Mode::Convert(c) => {
                let s: String = s.chars().filter(|c| !c.is_whitespace() && *c != ',').collect();
                if let Some(v) = s.parse::<f64>().ok().filter(|v| v.is_finite() && (*v >= 0.0 || c == TEMPERATURE)) {
                    let s = format_real(v);
                    if !s.contains('e') {
                        self.conv.entry = s;
                    }
                }
            }
        }
        redraw(self.hwnd);
    }

    fn typed(&mut self, c: char) {
        let programmer = self.mode == Mode::Calc(Kind::Programmer);
        let scientific = self.mode == Mode::Calc(Kind::Scientific);
        let key = match c {
            '\u{3}' => return self.copy(),
            '\u{16}' => return self.paste(),
            '0'..='9' => Key::Digit(c as u32 - '0' as u32),
            'a'..='f' | 'A'..='F' if programmer => Key::Digit(c.to_digit(16).unwrap_or(0)),
            '.' | ',' => Key::Dot,
            '+' => Key::Op(Op::Add),
            '-' => Key::Op(Op::Sub),
            '*' => Key::Op(Op::Mul),
            '/' => Key::Op(Op::Div),
            '%' if programmer => Key::Op(Op::Mod),
            '%' => Key::Percent,
            '&' if programmer => Key::Op(Op::And),
            '|' if programmer => Key::Op(Op::Or),
            '^' if programmer => Key::Op(Op::Xor),
            '~' if programmer => Key::Fun(Fun::Not),
            '<' if programmer => Key::Op(Op::Shl),
            '>' if programmer => Key::Op(Op::Shr),
            '^' if scientific => Key::Op(Op::Pow),
            '!' if scientific => Key::Fun(Fun::Fact),
            'p' if scientific => Key::Const(std::f64::consts::PI),
            'e' if scientific => Key::Exponent,
            '(' if programmer || scientific => Key::Open,
            ')' if programmer || scientific => Key::Close,
            '=' | '\r' => Key::Equals,
            '\u{8}' => Key::Back,
            '\u{1B}' => Key::Clear,
            _ => return,
        };
        self.press(key);
    }

    // ---- painting ----

    fn button(&mut self, dc: HDC, r: RECT, btn: &Button, size: i32) {
        let t = self.look.t;
        let enabled = self.enabled(btn.key);
        let (hover, down) = (enabled && self.hover == Some(btn.key), enabled && self.down == Some(btn.key));
        let bg = match btn.style {
            Style::Accent if hover || down => t.accent_hover,
            Style::Accent => t.accent,
            _ if down && hover => t.press,
            _ if hover => t.hover,
            Style::Number => t.card,
            Style::Function => mix(t.card, t.bg),
            Style::Flat => t.bg,
        };
        if bg != t.bg {
            round_rect(dc, &r, self.look.sc(4), bg);
        }
        let color = if !enabled {
            mix(t.muted, t.bg)
        } else if btn.style == Style::Accent {
            t.on_accent
        } else {
            t.text
        };
        let font = if btn.icon { self.look.icons(size) } else { self.look.font(size, if btn.style == Style::Number { 600 } else { 400 }) };
        text(dc, &r, &btn.label, font, color, CENTER);
        self.hits.push((r, btn.key));
    }

    /// Right-aligned text in the largest font that fits.
    fn fitted(&self, dc: HDC, r: &RECT, s: &str, max: i32, color: u32) {
        let mut size = max;
        while size > 14 && text_width(dc, s, self.look.font(size, 600)) > r.w() {
            size -= 2;
        }
        text(dc, r, s, self.look.font(size, 600), color, DT_RIGHT | DT_VCENTER | DT_SINGLELINE);
    }

    fn paint_history(&mut self, dc: HDC, r: RECT) {
        let (t, pad) = (self.look.t, self.look.sc(8));
        let head = RECT::new(r.left + pad, r.top, r.right - pad, r.top + self.look.sc(36));
        text(dc, &head, tr!("History"), self.look.font(14, 600), t.text, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
        if self.calc.history.is_empty() {
            let r = RECT::new(head.left, head.bottom, head.right, head.bottom + self.look.sc(30));
            text(dc, &r, tr!("There's no history yet"), self.look.font(13, 400), t.muted, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
            return;
        }
        let trash = Button { label: "\u{E74D}".into(), key: Key::HistoryClear, style: Style::Flat, icon: true };
        self.button(dc, RECT::new(head.right - head.h(), head.top, head.right, head.bottom), &trash, 14);
        let (mut y, row) = (head.bottom + pad / 2, self.look.sc(54));
        for i in (0..self.calc.history.len()).rev().skip(self.history_scroll) {
            if y + row > r.bottom {
                break;
            }
            let rr = RECT::new(r.left, y, r.right, y + row);
            if self.hover == Some(Key::HistoryItem(i)) {
                round_rect(dc, &rr, self.look.sc(4), t.hover);
            }
            let h = &self.calc.history[i];
            let mid = y + self.look.sc(22);
            text(dc, &RECT::new(rr.left + pad, y, rr.right - pad, mid), &h.expr, self.look.font(12, 400), t.muted, DT_RIGHT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS);
            text(dc, &RECT::new(rr.left + pad, mid, rr.right - pad, rr.bottom), &h.result, self.look.font(18, 600), t.text, DT_RIGHT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS);
            self.hits.push((rr, Key::HistoryItem(i)));
            y += row;
        }
    }

    /// The display of the calculator modes; returns where the keypad starts.
    fn paint_display(&mut self, dc: HDC, r: RECT, h: i32) -> i32 {
        let t = self.look.t;
        let pad = self.look.sc(10);
        let programmer = self.mode == Mode::Calc(Kind::Programmer);
        let mut y = r.top;
        let line = RECT::new(r.left + pad, y, r.right - pad, y + self.look.sc(22));
        let mut expr = self.calc.expression();
        let font = self.look.font(13, 400);
        // the end of a long expression matters more than its start
        while text_width(dc, &expr, font) > line.w() && expr.chars().count() > 2 {
            let cut = expr.trim_start_matches('\u{2026}').chars().skip(1).collect::<String>();
            expr = format!("\u{2026}{cut}");
        }
        text(dc, &line, &expr, font, t.muted, DT_RIGHT | DT_VCENTER | DT_SINGLELINE);
        y = line.bottom;
        let big = self.look.sc(if programmer { 48 } else { 64 }).max(if programmer { 0 } else { h / 9 });
        self.fitted(dc, &RECT::new(r.left + pad, y, r.right - pad, y + big), &self.calc.display(), if programmer { 34 } else { 46 }, t.text);
        y += big;
        if programmer {
            for (name, radix) in [("HEX", 16), ("DEC", 10), ("OCT", 8), ("BIN", 2)] {
                let rr = RECT::new(r.left, y, r.right, y + self.look.sc(24));
                let key = Key::Radix(radix);
                if self.hover == Some(key) {
                    round_rect(dc, &rr, self.look.sc(4), t.hover);
                }
                let on = self.calc.radix == radix;
                let name_r = RECT::new(rr.left + pad, rr.top, rr.left + self.look.sc(52), rr.bottom);
                text(dc, &name_r, name, self.look.font(12, 600), if on { t.accent } else { t.muted }, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
                let value = self.calc.in_radix(radix);
                text(dc, &RECT::new(name_r.right, rr.top, rr.right - pad, rr.bottom), &value, self.look.font(12, 400), t.text, DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS);
                self.hits.push((rr, key));
                y = rr.bottom;
            }
        }
        // memory row
        let keys = [("MC", Key::MemClear), ("MR", Key::MemRecall), ("M+", Key::MemAdd), ("M\u{2212}", Key::MemSub), ("MS", Key::MemStore)];
        let mw = r.w() / keys.len() as i32;
        let mh = self.look.sc(30);
        for (i, (label, key)) in keys.into_iter().enumerate() {
            let x = r.left + mw * i as i32;
            self.button(dc, RECT::new(x, y, x + mw, y + mh), &b(label, key, Style::Flat), 12);
        }
        y + mh + self.look.sc(4)
    }

    fn paint_converter(&mut self, dc: HDC, r: RECT, cat: usize) -> i32 {
        let t = self.look.t;
        let pad = self.look.sc(10);
        let units = CATEGORIES[cat].units;
        let result = group_digits(&format_real(self.converted(cat)), 10);
        let rows = [(group_digits(&self.conv.entry, 10), self.conv.from, Key::From, t.text), (result, self.conv.to, Key::To, t.accent)];
        let mut y = r.top;
        for (value, unit, key, color) in rows {
            let bottom = y + self.look.sc(54);
            self.fitted(dc, &RECT::new(r.left + pad, y, r.right - pad, bottom), &value, 36, color);
            let label = format!("{}  \u{25BE}", units[unit].0);
            let w = text_width(dc, &label, self.look.font(14, 400)) + pad * 2;
            self.button(dc, RECT::new(r.right - w, bottom, r.right, bottom + self.look.sc(30)), &b(&label, key, Style::Flat), 14);
            y = bottom + self.look.sc(40);
        }
        y
    }
}

fn mix(a: u32, b: u32) -> u32 {
    let ch = |s: u32| (((a >> s & 0xFF) + (b >> s & 0xFF)) / 2) << s;
    ch(0) | ch(8) | ch(16)
}

impl App for Ui {
    fn look(&mut self) -> &mut Look {
        &mut self.look
    }

    fn min_size(&self) -> (i32, i32) {
        (320, 500)
    }

    fn created(&mut self, hwnd: HWND) {
        self.hwnd = hwnd;
    }

    fn paint(&mut self, dc: HDC, w: i32, h: i32) {
        let t = self.look.t;
        fill(dc, &RECT::new(0, 0, w, h), t.bg);
        self.hits.clear();
        let pad = self.look.sc(6);
        let calc_mode = matches!(self.mode, Mode::Calc(_));
        // a wide window has room for the history beside the keypad
        let wide = calc_mode && w >= self.look.sc(600);
        let mut area = RECT::new(pad, pad, w - pad, h - pad);
        if wide {
            area.right = w - self.look.sc(270);
            self.paint_history(dc, RECT::new(area.right + pad, pad, w - pad, h - pad));
        }
        // header: mode menu and history
        let bar = self.look.sc(36);
        let title = format!("\u{2630}   {}", self.title());
        let tw = text_width(dc, &title, self.look.font(18, 400)) + pad * 4;
        self.button(dc, RECT::new(area.left, area.top, area.left + tw, area.top + bar), &b(&title, Key::Menu, Style::Flat), 18);
        if calc_mode && !wide {
            let clock = Button { label: "\u{E81C}".into(), key: Key::History, style: Style::Flat, icon: true };
            self.button(dc, RECT::new(area.right - bar, area.top, area.right, area.top + bar), &clock, 16);
        }
        area.top += bar;
        area.top = match self.mode {
            Mode::Calc(_) => self.paint_display(dc, area, h),
            Mode::Convert(c) => self.paint_converter(dc, area, c),
        };
        if calc_mode && !wide && self.show_history {
            return self.paint_history(dc, area);
        }
        let rows = self.keypad();
        let gap = self.look.sc(2);
        let n = rows.len() as i32;
        let size = if n > 6 { 14 } else { 16 };
        for (i, row) in rows.iter().enumerate() {
            let y0 = area.top + area.h() * i as i32 / n;
            let y1 = area.top + area.h() * (i as i32 + 1) / n;
            let cols = row.len() as i32;
            for (j, btn) in row.iter().enumerate() {
                let x0 = area.left + area.w() * j as i32 / cols;
                let x1 = area.left + area.w() * (j as i32 + 1) / cols;
                self.button(dc, RECT::new(x0 + gap, y0 + gap, x1 - gap, y1 - gap), btn, size);
            }
        }
    }

    fn message(&mut self, hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        let at = |ui: &Ui| {
            let (x, y) = mouse(lp);
            ui.hits.iter().rev().find(|h| h.0.contains(x, y)).map(|h| h.1)
        };
        match msg {
            _ if is_settings_message(msg, APP) => {
                self.set_mode(saved_mode());
                redraw(hwnd);
            }
            WM_MOUSEMOVE => {
                let k = at(self);
                if k != self.hover {
                    self.hover = k;
                    redraw(hwnd);
                }
                track_leave(hwnd);
            }
            WM_MOUSELEAVE => {
                self.hover = None;
                redraw(hwnd);
            }
            WM_LBUTTONDOWN => {
                self.down = at(self);
                capture_mouse(hwnd, true);
                redraw(hwnd);
            }
            WM_LBUTTONUP => {
                let down = self.down.take();
                capture_mouse(hwnd, false);
                redraw(hwnd);
                if let Some(k) = at(self).filter(|k| Some(*k) == down) {
                    self.press(k);
                }
            }
            WM_MOUSEWHEEL => {
                let up = (wp >> 16) as u16 as i16 > 0;
                let max = self.calc.history.len().saturating_sub(1);
                self.history_scroll = if up { self.history_scroll.saturating_sub(1) } else { (self.history_scroll + 1).min(max) };
                redraw(hwnd);
            }
            WM_CHAR => self.typed(char::from_u32(wp as u32).unwrap_or('\0')),
            WM_KEYDOWN => match wp {
                0x2E => self.press(Key::ClearEntry),
                0x78 => self.press(Key::Negate),
                _ => return None,
            },
            WM_SYSKEYDOWN => {
                // Alt+1..3
                let kind = match wp {
                    0x31 => Kind::Standard,
                    0x32 => Kind::Scientific,
                    0x33 => Kind::Programmer,
                    _ => return None,
                };
                self.set_mode(Mode::Calc(kind));
                redraw(hwnd);
            }
            _ => return None,
        }
        Some(0)
    }
}
