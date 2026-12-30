//! The part of ZIP that OpenRaster needs: stored entries to write; stored and deflated ones to read.

use std::io::{self, Write};

fn crc(data: &[u8]) -> u32 {
    use std::sync::OnceLock;
    static TABLE: OnceLock<[[u32; 256]; 8]> = OnceLock::new();
    // eight bytes at a time
    let t = TABLE.get_or_init(|| {
        let mut t = [[0u32; 256]; 8];
        for i in 0..256 {
            t[0][i] = (0..8).fold(i as u32, |c, _| if c & 1 != 0 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 });
        }
        for i in 0..256 {
            for k in 1..8 {
                t[k][i] = (t[k - 1][i] >> 8) ^ t[0][(t[k - 1][i] & 255) as usize];
            }
        }
        t
    });
    let mut c = !0u32;
    let mut it = data.chunks_exact(8);
    for b in &mut it {
        c ^= u32::from_le_bytes([b[0], b[1], b[2], b[3]]);
        c = t[7][(c & 255) as usize] ^ t[6][(c >> 8 & 255) as usize] ^ t[5][(c >> 16 & 255) as usize] ^ t[4][(c >> 24) as usize] ^ t[3][b[4] as usize] ^ t[2][b[5] as usize] ^ t[1][b[6] as usize] ^ t[0][b[7] as usize];
    }
    for &b in it.remainder() {
        c = (c >> 8) ^ t[0][((c ^ b as u32) & 255) as usize];
    }
    !c
}

pub struct Writer<W: Write> {
    out: W,
    at: u64,
    dir: Vec<u8>,
    count: u16,
}

impl<W: Write> Writer<W> {
    pub fn new(out: W) -> Writer<W> {
        Writer { out, at: 0, dir: Vec::new(), count: 0 }
    }
    pub fn add(&mut self, name: &str, data: &[u8]) -> io::Result<()> {
        let big = || io::Error::other(tr!("the picture is larger than the 4 GB this format can hold"));
        let len = u32::try_from(data.len()).map_err(|_| big())?;
        let at = u32::try_from(self.at).map_err(|_| big())?;
        // version 2.0, no flags, stored, 1980-01-01, CRC, sizes, name length, no extra
        let mut h = Vec::new();
        for v in [20u16, 0, 0, 0, 0x21] {
            h.extend_from_slice(&v.to_le_bytes());
        }
        for v in [crc(data), len, len] {
            h.extend_from_slice(&v.to_le_bytes());
        }
        h.extend_from_slice(&(name.len() as u16).to_le_bytes());
        h.extend_from_slice(&[0, 0]);
        self.out.write_all(b"PK\x03\x04")?;
        self.out.write_all(&h)?;
        self.out.write_all(name.as_bytes())?;
        self.out.write_all(data)?;
        self.at += 30 + name.len() as u64 + data.len() as u64;
        self.dir.extend_from_slice(b"PK\x01\x02\x14\0");
        self.dir.extend_from_slice(&h);
        self.dir.extend_from_slice(&[0; 10]); // comment, disk, attributes
        self.dir.extend_from_slice(&at.to_le_bytes());
        self.dir.extend_from_slice(name.as_bytes());
        self.count += 1;
        Ok(())
    }
    pub fn finish(mut self) -> io::Result<W> {
        let at = u32::try_from(self.at).map_err(|_| io::Error::other(tr!("the picture is larger than the 4 GB this format can hold")))?;
        self.out.write_all(&self.dir)?;
        self.out.write_all(b"PK\x05\x06\0\0\0\0")?;
        self.out.write_all(&self.count.to_le_bytes())?;
        self.out.write_all(&self.count.to_le_bytes())?;
        self.out.write_all(&(self.dir.len() as u32).to_le_bytes())?;
        self.out.write_all(&at.to_le_bytes())?;
        self.out.write_all(&[0, 0])?;
        self.out.flush()?;
        Ok(self.out)
    }
}

pub struct Archive<'a> {
    data: &'a [u8],
    entries: Vec<Entry>,
}
struct Entry {
    name: String,
    flags: u16,
    method: u16,
    crc: u32,
    packed: usize,
    size: usize,
    at: usize,
}

fn u16_at(d: &[u8], o: usize) -> Option<usize> {
    Some(u16::from_le_bytes(d.get(o..o.checked_add(2)?)?.try_into().ok()?) as usize)
}
fn u32_at(d: &[u8], o: usize) -> Option<usize> {
    Some(u32::from_le_bytes(d.get(o..o.checked_add(4)?)?.try_into().ok()?) as usize)
}

impl<'a> Archive<'a> {
    pub fn open(data: &'a [u8]) -> Option<Archive<'a>> {
        // the end record is last, before a comment of up to 64 KB
        let from = data.len().saturating_sub(22 + 0xFFFF);
        let end = from + data[from..].windows(4).rposition(|w| w == b"PK\x05\x06")?;
        let n = u16_at(data, end + 10)?;
        let mut o = u32_at(data, end + 16)?;
        let mut entries = Vec::new();
        for _ in 0..n {
            if data.get(o..o + 4)? != b"PK\x01\x02" {
                return None;
            }
            let (nl, xl, cl) = (u16_at(data, o + 28)?, u16_at(data, o + 30)?, u16_at(data, o + 32)?);
            let name = String::from_utf8_lossy(data.get(o + 46..o + 46 + nl)?).into_owned();
            let (mut size, mut packed, mut at) = (u32_at(data, o + 24)?, u32_at(data, o + 20)?, u32_at(data, o + 42)?);
            // ZIP64: the real numbers are in an extra field, only those that didn't fit
            let extra = data.get(o + 46 + nl..o + 46 + nl + xl)?;
            let mut x = 0;
            while let (Some(id), Some(len)) = (u16_at(extra, x), u16_at(extra, x + 2)) {
                if id == 1 {
                    let mut p = x + 4;
                    for v in [&mut size, &mut packed, &mut at] {
                        if *v == 0xFFFF_FFFF {
                            *v = u64::from_le_bytes(extra.get(p..p + 8)?.try_into().ok()?) as usize;
                            p += 8;
                        }
                    }
                }
                x += 4 + len;
            }
            entries.push(Entry { name, flags: u16_at(data, o + 8)? as u16, method: u16_at(data, o + 10)? as u16, crc: u32_at(data, o + 16)? as u32, packed, size, at });
            o += 46 + nl + xl + cl;
        }
        Some(Archive { data, entries })
    }

    /// The contents of an entry, at most `limit` bytes, checked.
    pub fn read(&self, name: &str, limit: usize) -> Result<Vec<u8>, String> {
        let e = self.entries.iter().find(|e| e.name == name).ok_or_else(|| tf!("{0} is missing", name))?;
        if e.flags & 1 != 0 {
            return Err(tf!("{0} is encrypted", name));
        }
        if e.size > limit {
            return Err(tf!("{0} is too large", name));
        }
        let bad = || tf!("{0} is damaged", name);
        let head = self.data.get(e.at..).filter(|h| h.starts_with(b"PK\x03\x04")).ok_or_else(bad)?;
        let start = 30 + u16_at(head, 26).ok_or_else(bad)? + u16_at(head, 28).ok_or_else(bad)?;
        let raw = head.get(start..).and_then(|h| h.get(..e.packed)).ok_or_else(bad)?;
        let out = match e.method {
            0 => raw.to_vec(),
            8 => inflate(raw, e.size).ok_or_else(bad)?,
            _ => return Err(tf!("{0} is compressed in a way OpenRaster doesn't allow", name)),
        };
        if out.len() != e.size || crc(&out) != e.crc {
            return Err(bad());
        }
        Ok(out)
    }
}

// ---- inflate (RFC 1951) ------------------------------------------------------------------------

struct Bits<'a> {
    d: &'a [u8],
    at: usize,
    buf: u64,
    n: u32,
}
impl Bits<'_> {
    fn need(&mut self, n: u32) {
        while self.n < n {
            // zeros after the end; the checks of size and CRC catch it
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

/// Unpack exactly `size` bytes or fail.
pub fn inflate(d: &[u8], size: usize) -> Option<Vec<u8>> {
    const LEN: [(usize, u32); 29] = [(3, 0), (4, 0), (5, 0), (6, 0), (7, 0), (8, 0), (9, 0), (10, 0), (11, 1), (13, 1), (15, 1), (17, 1), (19, 2), (23, 2), (27, 2), (31, 2), (35, 3), (43, 3), (51, 3), (59, 3), (67, 4), (83, 4), (99, 4), (115, 4), (131, 5), (163, 5), (195, 5), (227, 5), (258, 0)];
    const DIST: [usize; 30] = [1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537, 2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577];
    let mut b = Bits { d, at: 0, buf: 0, n: 0 };
    let mut out: Vec<u8> = Vec::with_capacity(size.min(1 << 24));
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
    (out.len() == size).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crc_known() {
        assert_eq!(crc(b"123456789"), 0xCBF4_3926);
    }

    #[test]
    fn write_and_read() {
        let mut w = Writer::new(Vec::new());
        w.add("mimetype", b"image/openraster").unwrap();
        let data: Vec<u8> = (0..70_000u32).map(|i| (i * i >> 7) as u8).collect();
        w.add("data/a.png", &data).unwrap();
        let mut z = w.finish().unwrap();
        // how readers recognise the format
        assert_eq!(&z[30..54], b"mimetypeimage/openraster");
        let a = Archive::open(&z).unwrap();
        assert_eq!(a.read("data/a.png", 1 << 20).unwrap(), data);
        assert!(a.read("data/a.png", 100).is_err() && a.read("nothing", 100).is_err());
        z[200] ^= 1;
        assert!(Archive::open(&z).unwrap().read("data/a.png", 1 << 20).is_err());
    }

    #[test]
    fn inflates() {
        // made with zlib: fixed codes, and dynamic codes
        assert_eq!(inflate(&[0x4B, 0x4C, 0x04, 0x01, 0x00], 6), Some(b"aaaaaa".to_vec()));
        let squares: String = (0..200).map(|i| format!("{},", i * i)).collect();
        let packed = include_bytes!("testdata/squares.deflate");
        assert_eq!(inflate(packed, squares.len()), Some(squares.clone().into_bytes()));
        for n in 0..packed.len() {
            assert_eq!(inflate(&packed[..n], squares.len()), None);
        }
        assert_eq!(inflate(&[1, 3, 0, 0xFC, 0xFF, b'a', b'b', b'c'], 3), Some(b"abc".to_vec()));
        assert_eq!(inflate(&[7, 7, 7], 3), None);
    }
}
