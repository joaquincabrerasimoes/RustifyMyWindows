//! QR codes (ISO/IEC 18004): byte mode, error correction level M, versions 1 to 15
//! (412 bytes), which is more than a Wi-Fi network with its password needs.

pub struct Qr {
    pub size: usize,
    cells: Vec<bool>,
}
/// Of each version: error correction bytes of a block, number of blocks (level M).
const ECC: [(usize, usize); 15] = [(10, 1), (16, 1), (26, 1), (18, 2), (24, 2), (16, 4), (18, 4), (22, 4), (22, 5), (26, 5), (30, 5), (22, 8), (22, 9), (24, 9), (24, 10)];

/// Bytes of a version, error correction included.
fn total_bytes(ver: usize) -> usize {
    let mut bits = (16 * ver + 128) * ver + 64;
    if ver >= 2 {
        let n = ver / 7 + 2;
        bits -= (25 * n - 10) * n - 55;
        if ver >= 7 {
            bits -= 36;
        }
    }
    bits / 8
}
fn data_bytes(ver: usize) -> usize {
    let (e, b) = ECC[ver - 1];
    total_bytes(ver) - e * b
}
/// Centers of the alignment patterns.
fn aligns(ver: usize) -> Vec<usize> {
    if ver == 1 {
        return vec![];
    }
    let n = ver / 7 + 2;
    let last = ver * 4 + 10;
    let step = (ver * 4 + 4).div_ceil(n * 2 - 2) * 2;
    let mut v: Vec<usize> = (0..n - 1).map(|i| last - i * step).collect();
    v.push(6);
    v.reverse();
    v
}
/// Product in GF(256) with the polynomial 0x11d.
fn mul(a: u8, b: u8) -> u8 {
    let (mut a, mut r) = (a as u32, 0);
    for i in 0..8 {
        if b >> i & 1 != 0 {
            r ^= a;
        }
        a = a << 1 ^ if a & 0x80 != 0 { 0x11d } else { 0 };
    }
    r as u8
}
/// Reed-Solomon error correction bytes of a block.
fn ecc(data: &[u8], n: usize) -> Vec<u8> {
    // the generator polynomial, without its first coefficient (1)
    let mut g = vec![0u8; n];
    g[n - 1] = 1;
    let mut root = 1u8;
    for _ in 0..n {
        for i in 0..n {
            g[i] = mul(g[i], root) ^ g.get(i + 1).copied().unwrap_or(0);
        }
        root = mul(root, 2);
    }
    let mut r = vec![0u8; n];
    for &d in data {
        let f = d ^ r.remove(0);
        r.push(0);
        for (x, &c) in r.iter_mut().zip(&g) {
            *x ^= mul(c, f);
        }
    }
    r
}
/// The bytes in the order they are drawn: data and error correction, blocks interleaved.
fn codewords(ver: usize, text: &[u8]) -> Vec<u8> {
    let cap = data_bytes(ver);
    let mut bits: Vec<bool> = vec![];
    let mut put = |v: usize, n: usize| bits.extend((0..n).rev().map(|i| v >> i & 1 != 0));
    put(4, 4);
    put(text.len(), if ver < 10 { 8 } else { 16 });
    text.iter().for_each(|&b| put(b as usize, 8));
    bits.resize((bits.len() + 4).min(cap * 8).next_multiple_of(8), false);
    let mut data: Vec<u8> = bits.chunks(8).map(|c| c.iter().fold(0, |a, &b| a << 1 | b as u8)).collect();
    for i in 0..cap - data.len() {
        data.push(if i % 2 == 0 { 0xec } else { 0x11 });
    }
    let (en, blocks) = ECC[ver - 1];
    // the last blocks have one byte more
    let (short, longer) = (cap / blocks, cap % blocks);
    let mut parts = vec![];
    let mut at = 0;
    for b in 0..blocks {
        let n = short + (b >= blocks - longer) as usize;
        parts.push((&data[at..at + n], ecc(&data[at..at + n], en)));
        at += n;
    }
    let mut out = vec![];
    for i in 0..=short {
        out.extend(parts.iter().filter_map(|p| p.0.get(i)));
    }
    for i in 0..en {
        out.extend(parts.iter().map(|p| p.1[i]));
    }
    out
}
/// The 15 format bits of level M with a mask.
fn format_bits(mask: u32) -> u32 {
    let mut r = mask;
    for _ in 0..10 {
        r = r << 1 ^ (r >> 9) * 0x537;
    }
    (mask << 10 | r) ^ 0x5412
}
fn masked(mask: u32, x: usize, y: usize) -> bool {
    match mask {
        0 => (x + y) % 2 == 0,
        1 => y % 2 == 0,
        2 => x % 3 == 0,
        3 => (x + y) % 3 == 0,
        4 => (x / 3 + y / 2) % 2 == 0,
        5 => x * y % 2 + x * y % 3 == 0,
        6 => (x * y % 2 + x * y % 3) % 2 == 0,
        _ => ((x + y) % 2 + x * y % 3) % 2 == 0,
    }
}

struct Grid {
    n: usize,
    cells: Vec<bool>,
    /// Finder, timing, alignment, format and version cells: no data there.
    fixed: Vec<bool>,
}
impl Grid {
    fn set(&mut self, x: usize, y: usize, on: bool) {
        self.cells[y * self.n + x] = on;
        self.fixed[y * self.n + x] = true;
    }
    fn patterns(&mut self, ver: usize) {
        let n = self.n;
        for i in 0..n {
            self.set(6, i, i % 2 == 0);
            self.set(i, 6, i % 2 == 0);
        }
        for (cx, cy) in [(3i32, 3i32), (n as i32 - 4, 3), (3, n as i32 - 4)] {
            for dy in -4i32..=4 {
                for dx in -4i32..=4 {
                    let (x, y, d) = (cx + dx, cy + dy, dx.abs().max(dy.abs()));
                    if (0..n as i32).contains(&x) && (0..n as i32).contains(&y) {
                        self.set(x as usize, y as usize, d != 2 && d != 4);
                    }
                }
            }
        }
        let a = aligns(ver);
        let last = a.len().saturating_sub(1);
        for (i, &cx) in a.iter().enumerate() {
            for (j, &cy) in a.iter().enumerate() {
                if matches!((i, j), (0, 0)) || (i, j) == (0, last) || (i, j) == (last, 0) {
                    continue;
                }
                for y in 0..5usize {
                    for x in 0..5usize {
                        self.set(cx + x - 2, cy + y - 2, x.abs_diff(2).max(y.abs_diff(2)) != 1);
                    }
                }
            }
        }
        self.format(0);
        if ver >= 7 {
            let mut r = ver as u32;
            for _ in 0..12 {
                r = r << 1 ^ (r >> 11) * 0x1f25;
            }
            let v = (ver as u32) << 12 | r;
            for i in 0..18 {
                let (a, b, on) = (n - 11 + i % 3, i / 3, v >> i & 1 != 0);
                self.set(a, b, on);
                self.set(b, a, on);
            }
        }
    }
    fn format(&mut self, mask: u32) {
        let (n, f) = (self.n, format_bits(mask));
        let bit = |i: usize| f >> i & 1 != 0;
        for i in 0..6 {
            self.set(8, i, bit(i));
        }
        self.set(8, 7, bit(6));
        self.set(8, 8, bit(7));
        self.set(7, 8, bit(8));
        for i in 9..15 {
            self.set(14 - i, 8, bit(i));
        }
        for i in 0..8 {
            self.set(n - 1 - i, 8, bit(i));
        }
        for i in 8..15 {
            self.set(8, n + i - 15, bit(i));
        }
        self.set(8, n - 8, true);
    }
    /// Zigzag from the bottom right corner, two columns at a time.
    fn data(&mut self, bytes: &[u8]) {
        let n = self.n;
        let mut i = 0;
        let mut right = n as i32 - 1;
        let mut up = true;
        while right >= 1 {
            if right == 6 {
                right = 5;
            }
            for v in 0..n {
                let y = if up { n - 1 - v } else { v };
                for x in [right as usize, right as usize - 1] {
                    if !self.fixed[y * n + x] && i < bytes.len() * 8 {
                        self.cells[y * n + x] = bytes[i / 8] >> (7 - i % 8) & 1 != 0;
                        i += 1;
                    }
                }
            }
            up = !up;
            right -= 2;
        }
    }
    fn mask(&mut self, mask: u32) {
        for y in 0..self.n {
            for x in 0..self.n {
                self.cells[y * self.n + x] ^= !self.fixed[y * self.n + x] && masked(mask, x, y);
            }
        }
    }
    /// How hard it is to read: long runs, blocks, shapes like the corners, balance.
    fn penalty(&self) -> usize {
        let n = self.n;
        let at = |x: usize, y: usize| self.cells[y * n + x];
        let mut p = 0;
        for turn in [false, true] {
            for a in 0..n {
                let line: Vec<bool> = (0..n).map(|b| if turn { at(a, b) } else { at(b, a) }).collect();
                p += line.chunk_by(|a, b| a == b).filter(|r| r.len() >= 5).map(|r| r.len() - 2).sum::<usize>();
                const LIKE: [bool; 11] = [true, false, true, true, true, false, true, false, false, false, false];
                p += 40 * line.windows(11).filter(|w| w.iter().eq(LIKE.iter()) || w.iter().rev().eq(LIKE.iter())).count();
            }
        }
        for y in 0..n - 1 {
            for x in 0..n - 1 {
                let c = at(x, y);
                p += 3 * (c == at(x + 1, y) && c == at(x, y + 1) && c == at(x + 1, y + 1)) as usize;
            }
        }
        let dark = self.cells.iter().filter(|c| **c).count();
        p + (dark * 20).abs_diff(n * n * 10) / (n * n) * 10
    }
}
fn build(ver: usize, mask: Option<u32>, text: &[u8]) -> Qr {
    let n = ver * 4 + 17;
    let mut g = Grid { n, cells: vec![false; n * n], fixed: vec![false; n * n] };
    g.patterns(ver);
    g.data(&codewords(ver, text));
    let mask = mask.unwrap_or_else(|| {
        (0..8).min_by_key(|&m| {
            g.format(m);
            g.mask(m);
            let p = g.penalty();
            g.mask(m);
            p
        }).unwrap_or(0)
    });
    g.format(mask);
    g.mask(mask);
    Qr { size: n, cells: g.cells }
}
impl Qr {
    /// None when the text is too long.
    pub fn new(text: &str) -> Option<Qr> {
        let t = text.as_bytes();
        let ver = (1..=ECC.len()).find(|&v| t.len() + if v < 10 { 2 } else { 3 } <= data_bytes(v))?;
        Some(build(ver, None, t))
    }
    pub fn dark(&self, x: usize, y: usize) -> bool {
        self.cells[y * self.size + x]
    }
}

/// The text phones read to join a network.
pub fn wifi_text(ssid: &str, key: Option<&str>, hidden: bool) -> String {
    let e = |s: &str| s.chars().fold(String::new(), |mut o, c| {
        if matches!(c, '\\' | ';' | ',' | ':' | '"') {
            o.push('\\');
        }
        o.push(c);
        o
    });
    let h = if hidden { "H:true;" } else { "" };
    match key {
        Some(k) => format!("WIFI:T:WPA;S:{};P:{};{h};", e(ssid), e(k)),
        None => format!("WIFI:T:nopass;S:{};{h};", e(ssid)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// FNV-1a over the cells, row by row.
    fn hash(q: &Qr) -> u64 {
        q.cells.iter().fold(0xcbf29ce484222325, |h, &c| (h ^ c as u64).wrapping_mul(0x100000001b3))
    }
    #[test]
    fn qr_capacities() {
        // bytes that fit at level M, from the standard's table
        let fit: Vec<usize> = (1..=15).map(|v| data_bytes(v) - if v < 10 { 2 } else { 3 }).collect();
        assert_eq!(fit, [14, 26, 42, 62, 84, 106, 122, 152, 180, 213, 251, 287, 331, 362, 412]);
        assert!(Qr::new(&"a".repeat(412)).is_some() && Qr::new(&"a".repeat(413)).is_none());
        assert_eq!((aligns(2), aligns(7), aligns(15)), (vec![6, 18], vec![6, 22, 38], vec![6, 26, 48, 70]));
    }
    #[test]
    fn qr_format_and_ecc() {
        assert_eq!(format_bits(0), 0b101010000010010);
        assert_eq!(format_bits(5), 0b100000011001110);
        // the standard's example: "01234567" in version 1-M
        let d = [0x10, 0x20, 0x0c, 0x56, 0x61, 0x80, 0xec, 0x11, 0xec, 0x11, 0xec, 0x11, 0xec, 0x11, 0xec, 0x11];
        assert_eq!(ecc(&d, 10), [0xa5, 0x24, 0xd4, 0xc1, 0xed, 0x36, 0xc7, 0x87, 0x2c, 0x55]);
    }
    #[test]
    fn qr_padding() {
        // "a": mode 4, one byte, terminator, then the two filler bytes in turn
        let c = codewords(1, b"a");
        assert_eq!(c[..8], [0x40, 0x16, 0x10, 0xec, 0x11, 0xec, 0x11, 0xec]);
    }
    #[test]
    fn qr_matches_another_encoder() {
        // full codes: hashes of the same ones made by the Python package segno
        for (ver, mask, len, want) in REFERENCE {
            let text: String = (0..len).map(|i| (b'!' + (i * 7 % 90) as u8) as char).collect();
            assert_eq!(hash(&build(ver, Some(mask), text.as_bytes())), want, "version {ver}");
        }
    }
    const REFERENCE: [(usize, u32, usize, u64); 10] = [(1, 0, 14, 0xccd379f39e14dcf7), (2, 1, 26, 0xd55f5d54750711dd), (3, 2, 42, 0x86786bcd7fd3371e), (5, 3, 84, 0xde956970f3669007), (6, 4, 106, 0xf7ccb6c9d74fd01e), (7, 5, 122, 0x88eab02e78d7daf9), (9, 6, 180, 0xec37a52b54b13b30), (10, 7, 213, 0x6284c24e1961645), (12, 0, 287, 0x21676347404f9523), (15, 3, 412, 0x30e12f6cf89810c0)];
    #[test]
    fn wifi_text_escapes() {
        assert_eq!(wifi_text("Caf\u{e9}; 1", Some("a:b\\c,\"d"), true), "WIFI:T:WPA;S:Caf\u{e9}\\; 1;P:a\\:b\\\\c\\,\\\"d;H:true;;");
        assert_eq!(wifi_text("Free", None, false), "WIFI:T:nopass;S:Free;;");
    }
}
