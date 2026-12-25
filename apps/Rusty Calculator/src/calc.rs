//! The calculator engine: what is being typed, the operators waiting for their right side, memory
//! and history. Standard mode works left to right (2 + 3 × 4 = 20), the others by precedence.

use std::f64::consts::PI;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Standard,
    Scientific,
    Programmer,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Op {
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    Pow,
    Root,
    And,
    Or,
    Xor,
    Nand,
    Nor,
    Shl,
    Shr,
}

impl Op {
    fn text(self) -> &'static str {
        match self {
            Op::Add => "+",
            Op::Sub => "\u{2212}",
            Op::Mul => "\u{00D7}",
            Op::Div => "\u{00F7}",
            Op::Mod => "mod",
            Op::Pow => "^",
            Op::Root => "yroot",
            Op::And => "AND",
            Op::Or => "OR",
            Op::Xor => "XOR",
            Op::Nand => "NAND",
            Op::Nor => "NOR",
            Op::Shl => "<<",
            Op::Shr => ">>",
        }
    }
    fn precedence(self) -> u8 {
        match self {
            Op::Or | Op::Nor => 1,
            Op::Xor => 2,
            Op::And | Op::Nand => 3,
            Op::Shl | Op::Shr => 4,
            Op::Add | Op::Sub => 5,
            Op::Mul | Op::Div | Op::Mod => 6,
            Op::Pow | Op::Root => 7,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Fun {
    Neg,
    Sqr,
    Cube,
    Sqrt,
    Cbrt,
    Inv,
    Abs,
    Fact,
    Ln,
    Exp,
    Log,
    Log2,
    Pow10,
    Pow2,
    Sin,
    Cos,
    Tan,
    Asin,
    Acos,
    Atan,
    Sinh,
    Cosh,
    Tanh,
    Asinh,
    Acosh,
    Atanh,
    Not,
    Rol,
    Ror,
}

impl Fun {
    fn text(self) -> &'static str {
        match self {
            Fun::Neg => "negate",
            Fun::Sqr => "sqr",
            Fun::Cube => "cube",
            Fun::Sqrt => "\u{221A}",
            Fun::Cbrt => "\u{221B}",
            Fun::Inv => "1/",
            Fun::Abs => "abs",
            Fun::Fact => "fact",
            Fun::Ln => "ln",
            Fun::Exp => "e^",
            Fun::Log => "log",
            Fun::Log2 => "log\u{2082}",
            Fun::Pow10 => "10^",
            Fun::Pow2 => "2^",
            Fun::Sin => "sin",
            Fun::Cos => "cos",
            Fun::Tan => "tan",
            Fun::Asin => "sin\u{207B}\u{00B9}",
            Fun::Acos => "cos\u{207B}\u{00B9}",
            Fun::Atan => "tan\u{207B}\u{00B9}",
            Fun::Sinh => "sinh",
            Fun::Cosh => "cosh",
            Fun::Tanh => "tanh",
            Fun::Asinh => "sinh\u{207B}\u{00B9}",
            Fun::Acosh => "cosh\u{207B}\u{00B9}",
            Fun::Atanh => "tanh\u{207B}\u{00B9}",
            Fun::Not => "NOT",
            Fun::Rol => "RoL",
            Fun::Ror => "RoR",
        }
    }
}

/// A real number, or an integer in programmer mode.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Val {
    F(f64),
    I(i64),
}

#[derive(Clone, Copy, PartialEq)]
pub enum Angle {
    Deg,
    Rad,
    Grad,
}

#[derive(Clone, Copy)]
enum Item {
    /// Left side and operator, waiting for the right side.
    Op(Val, Op),
    /// An open parenthesis: where it is in the expression's tokens.
    Paren(usize),
}

/// The state before an operator was pressed, to replace it when another one follows.
struct Snapshot {
    stack: Vec<Item>,
    cur: Val,
    text: String,
    tokens: usize,
}

pub struct Entry {
    pub expr: String,
    pub result: String,
    pub value: Val,
}

pub struct Calc {
    pub kind: Kind,
    pub angle: Angle,
    pub radix: u32,
    /// Word size in programmer mode: 64, 32, 16 or 8.
    pub bits: u32,
    /// The number being typed.
    entry: Option<String>,
    cur: Val,
    /// How the current value reads in the expression line.
    text: String,
    /// The current value was given by the user (not left over from the last operator).
    operand: bool,
    stack: Vec<Item>,
    tokens: Vec<String>,
    before_op: Option<Snapshot>,
    /// For pressing = again.
    last: Option<(Op, Val)>,
    done: bool,
    error: Option<&'static str>,
    pub memory: Option<Val>,
    pub history: Vec<Entry>,
}

const INVALID: &str = "Invalid input";
const OVERFLOW: &str = "Overflow";
const DIV_ZERO: &str = "Cannot divide by zero";

impl Calc {
    pub fn new(kind: Kind) -> Calc {
        let zero = if kind == Kind::Programmer { Val::I(0) } else { Val::F(0.0) };
        Calc { kind, angle: Angle::Deg, radix: 10, bits: 64, entry: None, cur: zero, text: "0".into(), operand: false, stack: vec![], tokens: vec![], before_op: None, last: None, done: false, error: None, memory: None, history: vec![] }
    }

    pub fn set_kind(&mut self, kind: Kind) {
        let was_int = self.kind == Kind::Programmer;
        self.kind = kind;
        self.radix = 10;
        if was_int != (kind == Kind::Programmer) {
            self.memory = self.memory.map(|m| self.adapt(m));
        }
        self.clear();
    }

    /// A value from the history or memory in this mode's number type.
    fn adapt(&self, v: Val) -> Val {
        match (self.kind == Kind::Programmer, v) {
            (true, Val::F(f)) => Val::I(self.wrap(f as i64)),
            (true, Val::I(i)) => Val::I(self.wrap(i)),
            (false, Val::I(i)) => Val::F(i as f64),
            (false, f) => f,
        }
    }

    fn zero(&self) -> Val {
        self.adapt(Val::I(0))
    }

    pub fn clear(&mut self) {
        self.entry = None;
        self.cur = self.zero();
        self.text = "0".into();
        self.operand = false;
        self.stack.clear();
        self.tokens.clear();
        self.before_op = None;
        self.last = None;
        self.done = false;
        self.error = None;
    }

    pub fn clear_entry(&mut self) {
        if self.error.is_some() || self.done {
            self.clear();
            return;
        }
        self.entry = None;
        self.cur = self.zero();
        self.text = "0".into();
        self.operand = true;
    }

    // ---- what is shown ----

    pub fn display(&self) -> String {
        match (self.error, &self.entry) {
            (Some(e), _) => e.to_string(),
            (None, Some(e)) => self.group(e),
            _ => self.group(&self.format(self.cur)),
        }
    }

    pub fn is_error(&self) -> bool {
        self.error.is_some()
    }

    pub fn expression(&self) -> String {
        let mut t = self.tokens.clone();
        if !self.done && self.operand && self.entry.is_none() && self.text != self.format(self.cur) {
            t.push(self.text.clone());
        }
        join(&t)
    }

    /// The value without digit grouping, for the clipboard.
    pub fn plain(&self) -> String {
        self.entry.clone().unwrap_or_else(|| self.format(self.cur))
    }

    /// The current value in another base (the programmer panel).
    pub fn in_radix(&self, radix: u32) -> String {
        match self.cur {
            Val::I(i) if self.error.is_none() => group_digits(&format_int(i, radix, self.bits), radix),
            _ => String::new(),
        }
    }

    pub fn open_parens(&self) -> usize {
        self.stack.iter().filter(|i| matches!(i, Item::Paren(_))).count()
    }

    fn format(&self, v: Val) -> String {
        match v {
            Val::F(f) => format_real(f),
            Val::I(i) => format_int(i, self.radix, self.bits),
        }
    }

    fn group(&self, s: &str) -> String {
        group_digits(s, self.radix)
    }

    // ---- typing ----

    fn begin_entry(&mut self) {
        if self.error.is_some() {
            self.clear();
        }
        if self.entry.is_some() {
            return;
        }
        if self.done {
            self.tokens.clear();
            self.done = false;
        } else if self.operand && self.text.starts_with('(') {
            // "(1 + 2) 3" multiplies
            self.op(Op::Mul);
        }
        self.entry = Some("0".into());
        self.operand = true;
    }

    fn set_entry(&mut self, s: String) {
        if let Some(v) = self.parse(&s) {
            self.cur = v;
            self.text = s.clone();
            self.entry = Some(s);
        }
    }

    fn parse(&self, s: &str) -> Option<Val> {
        if self.kind != Kind::Programmer {
            let t = s.trim_end_matches(['e', '+', '-', '.']);
            return if t.is_empty() { Some(Val::F(0.0)) } else { t.parse().ok().map(Val::F) };
        }
        let (neg, digits) = match s.strip_prefix('-') {
            Some(d) => (true, d),
            None => (false, s),
        };
        let v = u128::from_str_radix(if digits.is_empty() { "0" } else { digits }, self.radix).ok()?;
        let half = 1u128 << (self.bits - 1);
        let max = if self.radix != 10 { half * 2 - 1 } else if neg { half } else { half - 1 };
        if v > max {
            return None;
        }
        let v = v as u64 as i64;
        Some(Val::I(self.wrap(if neg { v.wrapping_neg() } else { v })))
    }

    pub fn digit(&mut self, d: u32) {
        let Some(c) = char::from_digit(d, self.radix) else { return };
        self.begin_entry();
        let mut s = self.entry.clone().unwrap_or_default();
        if s == "0" || s == "-0" {
            s.pop();
        }
        s.push(c.to_ascii_uppercase());
        if self.kind != Kind::Programmer {
            let (mantissa, exp) = s.split_once('e').unwrap_or((&s, ""));
            let count = |t: &str| t.chars().filter(|c| c.is_ascii_digit()).count();
            if count(mantissa) > 16 || count(exp) > 3 {
                return;
            }
        }
        self.set_entry(s);
    }

    pub fn dot(&mut self) {
        if self.kind == Kind::Programmer {
            return;
        }
        self.begin_entry();
        let mut s = self.entry.clone().unwrap_or_default();
        if !s.contains(['.', 'e']) {
            s.push('.');
            self.set_entry(s);
        }
    }

    /// Start typing a power of ten: 1.5e+
    pub fn exponent(&mut self) {
        if self.kind == Kind::Programmer {
            return;
        }
        if let Some(mut s) = self.entry.clone() {
            if !s.contains('e') {
                s.push_str("e+");
                self.set_entry(s);
            }
        }
    }

    pub fn backspace(&mut self) {
        if self.error.is_some() {
            self.clear();
        } else if let Some(mut s) = self.entry.clone() {
            s.pop();
            if let Some(m) = s.strip_suffix('e') {
                s = m.to_string();
            }
            if s.is_empty() || s == "-" {
                s = "0".into();
            }
            self.set_entry(s);
        } else if self.done {
            self.tokens.clear();
        }
    }

    pub fn negate(&mut self) {
        if self.error.is_some() {
            return;
        }
        match self.entry.clone() {
            Some(s) if self.radix == 10 => {
                let s = if let Some((m, e)) = s.split_once('e') {
                    match e.strip_prefix('-') {
                        Some(d) => format!("{m}e+{d}"),
                        None => format!("{m}e-{}", e.trim_start_matches('+')),
                    }
                } else if let Some(p) = s.strip_prefix('-') {
                    p.to_string()
                } else {
                    format!("-{s}")
                };
                self.set_entry(s);
            }
            _ => self.fun(Fun::Neg),
        }
    }

    /// Use a value as the operand: a constant, memory, the history, the clipboard.
    pub fn load(&mut self, v: Val) {
        if self.error.is_some() {
            self.clear();
        }
        if self.done {
            self.tokens.clear();
            self.done = false;
        }
        self.entry = None;
        self.cur = self.adapt(v);
        self.text = self.format(self.cur);
        self.operand = true;
    }

    pub fn paste(&mut self, s: &str) {
        let s: String = s.chars().filter(|c| !c.is_whitespace() && *c != ',').collect();
        if self.kind == Kind::Programmer {
            if let Some(v) = self.parse(&s) {
                self.load(v);
            }
        } else if let Some(v) = s.parse::<f64>().ok().filter(|v| v.is_finite()) {
            self.load(Val::F(v));
        }
    }

    // ---- operators ----

    pub fn op(&mut self, op: Op) {
        if self.error.is_some() {
            return;
        }
        if self.done {
            self.tokens.clear();
            self.done = false;
            self.text = self.format(self.cur);
        } else if !self.operand {
            // another operator right after one replaces it
            if let Some(b) = self.before_op.take() {
                self.stack = b.stack;
                self.cur = b.cur;
                self.text = b.text;
                self.tokens.truncate(b.tokens);
            }
        }
        self.before_op = Some(Snapshot { stack: self.stack.clone(), cur: self.cur, text: self.text.clone(), tokens: self.tokens.len() });
        let mut v = self.cur;
        while let Some(&Item::Op(left, prev)) = self.stack.last() {
            let binds = self.kind == Kind::Standard || prev.precedence() >= op.precedence();
            if !binds {
                break;
            }
            self.stack.pop();
            match self.apply(prev, left, v) {
                Ok(r) => v = r,
                Err(e) => return self.fail(e),
            }
        }
        self.stack.push(Item::Op(v, op));
        self.tokens.push(std::mem::take(&mut self.text));
        self.tokens.push(op.text().into());
        self.entry = None;
        self.cur = v;
        self.text = self.format(v);
        self.operand = false;
    }

    pub fn open(&mut self) {
        if self.error.is_some() || self.done {
            self.clear();
        }
        if self.operand {
            self.op(Op::Mul);
        }
        self.stack.push(Item::Paren(self.tokens.len()));
        self.tokens.push("(".into());
        self.entry = None;
        self.cur = self.zero();
        self.text = "0".into();
        self.before_op = None;
        self.operand = false;
    }

    pub fn close(&mut self) {
        if self.error.is_some() || self.open_parens() == 0 {
            return;
        }
        let mut v = self.cur;
        self.tokens.push(std::mem::take(&mut self.text));
        while let Some(item) = self.stack.pop() {
            match item {
                Item::Op(left, op) => match self.apply(op, left, v) {
                    Ok(r) => v = r,
                    Err(e) => return self.fail(e),
                },
                Item::Paren(start) => {
                    // the whole group becomes one operand
                    let group: Vec<String> = self.tokens.drain(start..).collect();
                    self.text = format!("{})", join(&group));
                    break;
                }
            }
        }
        self.entry = None;
        self.cur = v;
        self.operand = true;
        self.before_op = None;
    }

    pub fn equals(&mut self) {
        if self.error.is_some() {
            return self.clear();
        }
        let mut v = self.cur;
        if self.done {
            // = again repeats the last operation
            let Some((op, right)) = self.last else { return };
            self.tokens = vec![self.format(v), op.text().into(), self.format(right)];
            match self.apply(op, v, right) {
                Ok(r) => v = r,
                Err(e) => return self.fail(e),
            }
        } else {
            self.last = match self.stack.last() {
                Some(&Item::Op(_, op)) => Some((op, v)),
                _ => None,
            };
            self.tokens.push(std::mem::take(&mut self.text));
            while let Some(item) = self.stack.pop() {
                match item {
                    Item::Op(left, op) => match self.apply(op, left, v) {
                        Ok(r) => v = r,
                        Err(e) => return self.fail(e),
                    },
                    Item::Paren(_) => self.tokens.push(")".into()),
                }
            }
        }
        self.tokens.push("=".into());
        self.entry = None;
        self.cur = v;
        self.text = self.format(v);
        self.operand = true;
        self.before_op = None;
        self.done = true;
        self.history.push(Entry { expr: join(&self.tokens), result: self.display(), value: v });
        if self.history.len() > 200 {
            self.history.remove(0);
        }
    }

    /// 200 + 10 % is 200 + 20; with any other operator it divides by 100.
    pub fn percent(&mut self) {
        let Val::F(v) = self.cur else { return };
        if self.error.is_some() {
            return;
        }
        let r = match self.stack.last() {
            Some(&Item::Op(Val::F(left), Op::Add | Op::Sub)) => left * v / 100.0,
            _ => v / 100.0,
        };
        self.load(Val::F(r));
    }

    pub fn fun(&mut self, f: Fun) {
        if self.error.is_some() {
            return;
        }
        let r = match self.cur {
            Val::F(v) => real(f, v, self.angle).map(Val::F),
            Val::I(v) => Ok(Val::I(self.wrap(self.integer(f, v)))),
        };
        let v = match r {
            Ok(v) => v,
            Err(e) => return self.fail(e),
        };
        if self.done {
            self.tokens.clear();
            self.done = false;
        }
        self.text = if self.text.starts_with('(') { format!("{}{}", f.text(), self.text) } else { format!("{}({})", f.text(), self.text) };
        self.entry = None;
        self.cur = v;
        self.operand = true;
    }

    fn fail(&mut self, e: &'static str) {
        self.clear();
        self.error = Some(e);
    }

    fn apply(&self, op: Op, a: Val, b: Val) -> Result<Val, &'static str> {
        match (a, b) {
            (Val::F(a), Val::F(b)) => {
                // what is left of 0.3 - 0.2 - 0.1 is rounding noise, not a result
                let sum = |r: f64| if r.abs() < a.abs().max(b.abs()) * 1e-15 { 0.0 } else { r };
                finite(match op {
                    Op::Add => sum(a + b),
                    Op::Sub => sum(a - b),
                    Op::Mul => a * b,
                    Op::Div | Op::Mod if b == 0.0 => return Err(DIV_ZERO),
                    Op::Div => a / b,
                    Op::Mod => a % b,
                    Op::Pow if a == 0.0 && b < 0.0 => return Err(DIV_ZERO),
                    Op::Pow => a.powf(b),
                    Op::Root if b == 0.0 => return Err(INVALID),
                    Op::Root if a < 0.0 && b % 2.0 != 0.0 && b.fract() == 0.0 => -(-a).powf(1.0 / b),
                    Op::Root => a.powf(1.0 / b),
                    _ => return Err(INVALID),
                })
                .map(Val::F)
            }
            (Val::I(a), Val::I(b)) => {
                let shift = b.clamp(0, 64) as u32;
                let r = match op {
                    Op::Add => a.wrapping_add(b),
                    Op::Sub => a.wrapping_sub(b),
                    Op::Mul => a.wrapping_mul(b),
                    Op::Div | Op::Mod if b == 0 => return Err(DIV_ZERO),
                    Op::Div => a.wrapping_div(b),
                    Op::Mod => a.wrapping_rem(b),
                    Op::And => a & b,
                    Op::Or => a | b,
                    Op::Xor => a ^ b,
                    Op::Nand => !(a & b),
                    Op::Nor => !(a | b),
                    Op::Shl | Op::Shr if b < 0 => return Err(INVALID),
                    Op::Shl => a.checked_shl(shift).unwrap_or(0),
                    Op::Shr => a >> shift.min(63),
                    Op::Pow | Op::Root => return Err(INVALID),
                };
                Ok(Val::I(self.wrap(r)))
            }
            _ => Err(INVALID),
        }
    }

    // ---- programmer mode ----

    /// Keep the low bits of the word size, sign extended.
    fn wrap(&self, v: i64) -> i64 {
        let s = 64 - self.bits;
        (v << s) >> s
    }

    fn integer(&self, f: Fun, v: i64) -> i64 {
        let mask = u64::MAX >> (64 - self.bits);
        let u = v as u64 & mask;
        match f {
            Fun::Neg => v.wrapping_neg(),
            Fun::Not => !v,
            Fun::Rol => (u << 1 | u >> (self.bits - 1)) as i64,
            Fun::Ror => (u >> 1 | u << (self.bits - 1)) as i64,
            Fun::Abs => v.wrapping_abs(),
            _ => v,
        }
    }

    pub fn set_radix(&mut self, radix: u32) {
        self.radix = radix;
        self.entry = None;
        if self.error.is_none() {
            self.text = self.format(self.cur);
        }
    }

    pub fn cycle_bits(&mut self) {
        self.bits = if self.bits == 8 { 64 } else { self.bits / 2 };
        self.cur = self.adapt(self.cur);
        self.memory = self.memory.map(|m| self.adapt(m));
        let stack: Vec<Item> = self.stack.iter().map(|i| if let Item::Op(v, o) = *i { Item::Op(self.adapt(v), o) } else { *i }).collect();
        self.stack = stack;
        self.before_op = None;
        self.entry = None;
        if self.error.is_none() {
            self.text = self.format(self.cur);
        }
    }

    // ---- memory ----

    pub fn memory_store(&mut self) {
        if self.error.is_none() {
            self.memory = Some(self.cur);
        }
    }

    pub fn memory_recall(&mut self) {
        if let Some(m) = self.memory {
            self.load(m);
        }
    }

    pub fn memory_add(&mut self, op: Op) {
        if self.error.is_none() {
            let m = self.memory.unwrap_or(self.zero());
            if let Ok(v) = self.apply(op, m, self.cur) {
                self.memory = Some(v);
            }
        }
    }
}

fn finite(v: f64) -> Result<f64, &'static str> {
    if v.is_nan() {
        Err(INVALID)
    } else if v.is_infinite() {
        Err(OVERFLOW)
    } else {
        Ok(v)
    }
}

fn real(f: Fun, x: f64, angle: Angle) -> Result<f64, &'static str> {
    let full = match angle {
        Angle::Deg => 360.0,
        Angle::Rad => 2.0 * PI,
        Angle::Grad => 400.0,
    };
    let to_rad = 2.0 * PI / full;
    // sin and cos of whole quarter turns are exact
    let sin = |x: f64| {
        let quarters = x / (full / 4.0);
        if quarters.fract() == 0.0 && quarters.abs() < 1e9 {
            [0.0, 1.0, 0.0, -1.0][(quarters as i64).rem_euclid(4) as usize]
        } else {
            (x * to_rad).sin()
        }
    };
    let cos = |x: f64| {
        let quarters = x / (full / 4.0);
        if quarters.fract() == 0.0 && quarters.abs() < 1e9 {
            [1.0, 0.0, -1.0, 0.0][(quarters as i64).rem_euclid(4) as usize]
        } else {
            (x * to_rad).cos()
        }
    };
    finite(match f {
        Fun::Neg => -x,
        Fun::Sqr => x * x,
        Fun::Cube => x * x * x,
        Fun::Sqrt => x.sqrt(),
        Fun::Cbrt => x.cbrt(),
        Fun::Inv if x == 0.0 => return Err(DIV_ZERO),
        Fun::Inv => 1.0 / x,
        Fun::Abs => x.abs(),
        Fun::Fact => return factorial(x),
        Fun::Ln | Fun::Log | Fun::Log2 if x <= 0.0 => return Err(INVALID),
        Fun::Ln => x.ln(),
        Fun::Log => x.log10(),
        Fun::Log2 => x.log2(),
        Fun::Exp => x.exp(),
        Fun::Pow10 => 10f64.powf(x),
        Fun::Pow2 => x.exp2(),
        Fun::Sin => sin(x),
        Fun::Cos => cos(x),
        Fun::Tan if cos(x) == 0.0 => return Err(INVALID),
        Fun::Tan => sin(x) / cos(x),
        Fun::Asin => x.asin() / to_rad,
        Fun::Acos => x.acos() / to_rad,
        Fun::Atan => x.atan() / to_rad,
        Fun::Sinh => x.sinh(),
        Fun::Cosh => x.cosh(),
        Fun::Tanh => x.tanh(),
        Fun::Asinh => x.asinh(),
        Fun::Acosh => x.acosh(),
        Fun::Atanh if x.abs() >= 1.0 => return Err(INVALID),
        Fun::Atanh => x.atanh(),
        Fun::Not | Fun::Rol | Fun::Ror => return Err(INVALID),
    })
}

/// n!, and the gamma function between whole numbers.
fn factorial(x: f64) -> Result<f64, &'static str> {
    if x > 170.7 {
        return Err(OVERFLOW);
    }
    if x.fract() == 0.0 {
        if x < 0.0 {
            return Err(INVALID);
        }
        return Ok((2..=x as u32).fold(1.0, |a, n| a * n as f64));
    }
    finite(gamma(x + 1.0))
}

/// Lanczos approximation (g = 7, 9 terms).
fn gamma(x: f64) -> f64 {
    const C: [f64; 9] = [0.99999999999980993, 676.5203681218851, -1259.1392167224028, 771.32342877765313, -176.61502916214059, 12.507343278686905, -0.13857109526572012, 9.9843695780195716e-6, 1.5056327351493116e-7];
    if x < 0.5 {
        return PI / ((PI * x).sin() * gamma(1.0 - x));
    }
    let x = x - 1.0;
    let t = x + 7.5;
    let sum = C.iter().enumerate().skip(1).fold(C[0], |a, (i, c)| a + c / (x + i as f64));
    // the power is split so that it doesn't overflow before the exponential brings it down
    let p = t.powf((x + 0.5) / 2.0);
    (2.0 * PI).sqrt() * p * (-t).exp() * p * sum
}

/// Up to 15 significant digits, so that 0.1 + 0.2 reads 0.3.
pub fn format_real(v: f64) -> String {
    let a = v.abs();
    if a == 0.0 {
        return "0".into();
    }
    if !(1e-9..1e16).contains(&a) {
        let s = format!("{v:.14e}");
        let (m, e) = s.split_once('e').unwrap_or((&s, "0"));
        let m = if m.contains('.') { m.trim_end_matches('0').trim_end_matches('.') } else { m };
        return if e.starts_with('-') { format!("{m}e{e}") } else { format!("{m}e+{e}") };
    }
    let decimals = (14 - a.log10().floor() as i32).max(0) as usize;
    let s = format!("{v:.decimals$}");
    if s.contains('.') {
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    } else {
        s
    }
}

fn format_int(v: i64, radix: u32, bits: u32) -> String {
    let u = v as u64 & (u64::MAX >> (64 - bits));
    match radix {
        2 => format!("{u:b}"),
        8 => format!("{u:o}"),
        16 => format!("{u:X}"),
        _ => v.to_string(),
    }
}

pub fn group_digits(s: &str, radix: u32) -> String {
    let (sign, body) = match s.strip_prefix('-') {
        Some(b) => ("-", b),
        None => ("", s),
    };
    let end = body.find(['.', 'e']).unwrap_or(body.len());
    let (int, rest) = body.split_at(end);
    let (size, sep) = match radix {
        10 => (3, ','),
        8 => (3, ' '),
        _ => (4, ' '),
    };
    let mut out = String::from(sign);
    for (i, c) in int.chars().enumerate() {
        if i > 0 && (int.len() - i) % size == 0 {
            out.push(sep);
        }
        out.push(c);
    }
    out + rest
}

fn join(tokens: &[String]) -> String {
    tokens.join(" ").replace("( ", "(").replace(" )", ")")
}
