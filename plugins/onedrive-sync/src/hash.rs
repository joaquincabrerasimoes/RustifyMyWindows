//! quickXorHash, the hash OneDrive gives for every file: each byte is XORed into a 160-bit ring,
//! 11 bits further than the one before; then the length is XORed into the last 8 bytes.
use std::io::Read;

pub struct QuickXor {
    /// The position in the ring repeats every 160 bytes, so bytes are first gathered here.
    cells: [u8; 160],
    len: u64,
}

impl QuickXor {
    pub fn new() -> QuickXor {
        QuickXor { cells: [0; 160], len: 0 }
    }
    pub fn len(&self) -> u64 {
        self.len
    }
    pub fn update(&mut self, data: &[u8]) {
        let mut at = (self.len % 160) as usize;
        self.len += data.len() as u64;
        for &b in data {
            self.cells[at] ^= b;
            at += 1;
            if at == 160 {
                at = 0;
            }
        }
    }
    /// Base64, as Microsoft Graph writes it.
    pub fn finish(&self) -> String {
        let mut out = [0u8; 20];
        for (i, &b) in self.cells.iter().enumerate() {
            let bit = i * 11 % 160;
            let v = (b as u16) << (bit % 8);
            out[bit / 8] ^= v as u8;
            out[(bit / 8 + 1) % 20] ^= (v >> 8) as u8;
        }
        for (i, b) in self.len.to_le_bytes().iter().enumerate() {
            out[12 + i] ^= b;
        }
        base64(&out)
    }
}

fn base64(b: &[u8]) -> String {
    const A: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut o = String::new();
    for c in b.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..4 {
            o.push(if i <= c.len() { A[(n >> (18 - 6 * i) & 63) as usize] as char } else { '=' });
        }
    }
    o
}

/// The hash of a file, or an error when it can't be read (or `stop`).
pub fn of_file(f: &mut std::fs::File, stop: &dyn Fn() -> bool) -> Result<String, String> {
    let mut h = QuickXor::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        if stop() {
            return Err("stopped".into());
        }
        let n = f.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            return Ok(h.finish());
        }
        h.update(&buf[..n]);
    }
}
