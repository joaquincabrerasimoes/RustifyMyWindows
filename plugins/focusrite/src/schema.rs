//! Where each setting is in the memory of the interface: it differs between models and versions, and the interface has the
//! description of it, as JSON packed with zlib and written as base64.

use crate::json::{self, Json};

/// A setting, or as many as the interface has inputs or outputs.
#[derive(Clone, Debug, PartialEq)]
pub struct Member {
    pub at: usize,
    /// Bytes of one.
    pub size: usize,
    pub n: usize,
    pub signed: bool,
    /// What to say after it was changed.
    pub event: Option<u32>,
    /// It is changed with `parameterChannel` and `parameterValue`, and not in its place.
    pub buffered: bool,
}
pub struct Map(Vec<(String, Member)>);
impl Map {
    pub fn read(raw: &[u8]) -> Option<Map> {
        let end = raw.iter().rposition(|b| *b != 0)? + 1;
        // (some versions have it without the base64)
        let text = unbase64(&raw[..end]).and_then(|b| unpack(&b)).or_else(|| unpack(&raw[..end]))?;
        let j = json::parse(&text).ok()?;
        let Json::Obj(list) = j.at("structs").at("APP_SPACE").at("members") else { return None };
        let whole = |v: &Json, key: &str| v.num(key).filter(|n| (0.0..65536.0).contains(n)).map(|n| n as usize);
        let member = |v: &Json| {
            let n = v.at("array-shape").arr().iter().filter_map(Json::as_i64).product::<i64>().clamp(1, 4096) as usize;
            let bytes = whole(v, "size")?;
            Some(Member {
                at: whole(v, "offset")?,
                size: (bytes / n).max(1),
                n,
                signed: v.str("type").is_some_and(|t| t.starts_with("int")),
                event: whole(v, "notify-device").map(|e| e as u32),
                buffered: v.bool("set-via-parameter-buffer"),
            })
        };
        let list: Vec<_> = list.iter().filter_map(|(k, v)| Some((k.clone(), member(v)?))).collect();
        (!list.is_empty()).then_some(Map(list))
    }
    pub fn get(&self, name: &str) -> Option<&Member> {
        self.0.iter().find(|m| m.0 == name).map(|m| &m.1)
    }
}

fn unbase64(s: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(s.len() / 4 * 3);
    let (mut bits, mut n) = (0u32, 0);
    for c in s.iter().filter(|c| !c.is_ascii_whitespace() && **c != b'=') {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        };
        bits = bits << 6 | v as u32;
        n += 6;
        if n >= 8 {
            n -= 8;
            out.push((bits >> n) as u8);
        }
    }
    Some(out)
}
/// zlib: two bytes, what is packed, and a sum of it.
fn unpack(d: &[u8]) -> Option<String> {
    let [a, b, rest @ ..] = d else { return None };
    if a & 15 != 8 || (*a as u32 * 256 + *b as u32) % 31 != 0 || b & 32 != 0 {
        return None;
    }
    String::from_utf8(inflate(rest, 1 << 20)?).ok()
}

// ---- inflate (RFC 1951), as in Rusty Paint ------------------------------------------------------

fn u16_at(d: &[u8], i: usize) -> Option<usize> {
    Some(u16::from_le_bytes([*d.get(i)?, *d.get(i + 1)?]) as usize)
}

struct Bits<'a> {
    d: &'a [u8],
    at: usize,
    buf: u64,
    n: u32,
}
impl Bits<'_> {
    fn need(&mut self, n: u32) {
        while self.n < n {
            // (zeros after the end: what comes out isn't JSON then)
            self.buf |= (self.d.get(self.at).copied().unwrap_or(0) as u64) << self.n;
            self.at += 1;
            self.n += 8;
        }
    }
    fn get(&mut self, n: u32) -> usize {
        self.need(n);
        let v = self.buf & ((1 << n) - 1);
        self.buf >>= n;
        self.n -= n;
        v as usize
    }
}

/// Canonical Huffman code: how many codes of each length, and the symbols in order.
struct Huffman {
    count: [u16; 16],
    symbols: Vec<u16>,
}
impl Huffman {
    fn new(lengths: &[u8]) -> Option<Huffman> {
        let mut count = [0u16; 16];
        lengths.iter().for_each(|&l| count[l as usize] += 1);
        count[0] = 0;
        let mut left = 1i32;
        for c in &count[1..] {
            left = left * 2 - *c as i32;
            if left < 0 {
                return None;
            }
        }
        let mut symbols = Vec::new();
        for l in 1..16 {
            symbols.extend(lengths.iter().enumerate().filter(|x| *x.1 == l).map(|x| x.0 as u16));
        }
        Some(Huffman { count, symbols })
    }
    fn read(&self, b: &mut Bits) -> Option<usize> {
        let (mut code, mut first, mut index) = (0i32, 0i32, 0i32);
        b.need(15);
        for l in 1..16 {
            code |= b.get(1) as i32;
            let c = self.count[l] as i32;
            if code - c < first {
                return self.symbols.get((index + code - first) as usize).map(|s| *s as usize);
            }
            index += c;
            first = (first + c) << 1;
            code <<= 1;
        }
        None
    }
}

/// At most `size` bytes.
fn inflate(d: &[u8], size: usize) -> Option<Vec<u8>> {
    const LEN: [(usize, u32); 29] = [(3, 0), (4, 0), (5, 0), (6, 0), (7, 0), (8, 0), (9, 0), (10, 0), (11, 1), (13, 1), (15, 1), (17, 1), (19, 2), (23, 2), (27, 2), (31, 2), (35, 3), (43, 3), (51, 3), (59, 3), (67, 4), (83, 4), (99, 4), (115, 4), (131, 5), (163, 5), (195, 5), (227, 5), (258, 0)];
    const DIST: [usize; 30] = [1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537, 2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577];
    let mut b = Bits { d, at: 0, buf: 0, n: 0 };
    let mut out: Vec<u8> = Vec::new();
    loop {
        if b.at > d.len() + 8 {
            return None;
        }
        let last = b.get(1);
        let (lit, dist) = match b.get(2) {
            0 => {
                // back to a byte boundary, giving back whole bytes read ahead
                b.at -= (b.n / 8) as usize;
                (b.buf, b.n) = (0, 0);
                let len = u16_at(d, b.at)?;
                if u16_at(d, b.at + 2)? != len ^ 0xFFFF {
                    return None;
                }
                let part = d.get(b.at + 4..b.at + 4 + len)?;
                if out.len() + len > size {
                    return None;
                }
                out.extend_from_slice(part);
                b.at += 4 + len;
                if last == 1 {
                    break;
                }
                continue;
            }
            1 => {
                let mut l = [8u8; 288];
                l[144..256].fill(9);
                l[256..280].fill(7);
                (Huffman::new(&l)?, Huffman::new(&[5; 30])?)
            }
            2 => {
                let (nl, nd, nc) = (b.get(5) + 257, b.get(5) + 1, b.get(4) + 4);
                let mut l = [0u8; 19];
                for i in [16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15].into_iter().take(nc) {
                    l[i] = b.get(3) as u8;
                }
                let codes = Huffman::new(&l)?;
                let mut l: Vec<u8> = Vec::new();
                while l.len() < nl + nd {
                    let (v, n) = match codes.read(&mut b)? {
                        16 => (*l.last()?, 3 + b.get(2)),
                        17 => (0, 3 + b.get(3)),
                        18 => (0, 11 + b.get(7)),
                        s => (s as u8, 1),
                    };
                    l.resize(l.len() + n, v);
                }
                if l.len() > nl + nd {
                    return None;
                }
                (Huffman::new(&l[..nl])?, Huffman::new(&l[nl..])?)
            }
            _ => return None,
        };
        loop {
            match lit.read(&mut b)? {
                s @ 0..=255 => {
                    if out.len() >= size {
                        return None;
                    }
                    out.push(s as u8);
                }
                256 => break,
                s => {
                    let (base, extra) = *LEN.get(s - 257)?;
                    let len = base + b.get(extra);
                    let s = dist.read(&mut b)?;
                    let far = *DIST.get(s)? + b.get((s as u32 / 2).saturating_sub(1));
                    if far > out.len() || out.len() + len > size {
                        return None;
                    }
                    for _ in 0..len {
                        out.push(out[out.len() - far]);
                    }
                }
            }
            if b.at > d.len() + 8 {
                return None;
            }
        }
        if last == 1 {
            break;
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_map() {
        let packed = "eNp9zsEKgzAMBuB3ydnCFCbiTcYYuwmDXcYY0aWsoLW0qeDEd187GAjCekr/hHyZwbH1LTsoZ6jq+nGpq8MxfnrqG7Lf3FjC3py18XxCpWPEkyEowSvNBSQwSOmIoUx3WQJOvUMvFGgtTsK9MM7esnsCemAlJ/GkUbUhS+M0sRgVCoMWe2KyovFSkoUyHEZL2O05wNehW7mBTfOVuy9+bLpx862rfdf9kyV2jpb4PnO3Ygo=";
        let m = Map::read(&[packed.as_bytes(), &[0, 0]].concat()).unwrap();
        assert_eq!(m.get("preampInputGain"), Some(&Member { at: 102, size: 1, n: 2, signed: false, event: Some(12), buffered: true }));
        assert_eq!(m.get("outputVol"), Some(&Member { at: 58, size: 2, n: 6, signed: true, event: None, buffered: false }));
        assert!(Map::read(b"nothing").is_none());
    }
}
