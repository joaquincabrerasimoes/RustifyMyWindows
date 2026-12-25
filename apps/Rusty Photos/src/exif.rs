//! The little EXIF reading that is done without WIC: the date of tens of thousands of photos, from
//! the first bytes of each, and turning a JPEG without encoding it again.

/// What the TIFF structure inside a photo says.
#[derive(Default, Debug, PartialEq)]
pub struct Exif {
    /// "2024:06:12 14:33:05", as seconds since 1970 on the camera's clock.
    pub taken: Option<i64>,
    pub orientation: Option<u16>,
    /// Where the orientation's two bytes are, from the start of the data, and whether they are
    /// big-endian.
    pub orientation_at: Option<(usize, bool)>,
}

struct Tiff<'a> {
    d: &'a [u8],
    big: bool,
}

impl Tiff<'_> {
    fn u16(&self, at: usize) -> Option<u16> {
        let b = self.d.get(at..at.checked_add(2)?)?.try_into().ok()?;
        Some(if self.big { u16::from_be_bytes(b) } else { u16::from_le_bytes(b) })
    }
    fn u32(&self, at: usize) -> Option<u32> {
        let b = self.d.get(at..at.checked_add(4)?)?.try_into().ok()?;
        Some(if self.big { u32::from_be_bytes(b) } else { u32::from_le_bytes(b) })
    }
    /// Entries of a directory: tag and position.
    fn entries(&self, ifd: usize) -> impl Iterator<Item = (u16, usize)> + '_ {
        let n = self.u16(ifd).unwrap_or(0).min(512) as usize;
        (0..n).map_while(move |i| {
            let at = ifd + 2 + i * 12;
            Some((self.u16(at)?, at))
        })
    }
    fn date(&self, entry: usize) -> Option<i64> {
        // ASCII, 20 bytes with the NUL: always stored elsewhere
        if self.u16(entry + 2)? != 2 || self.u32(entry + 4)? < 19 {
            return None;
        }
        let at = self.u32(entry + 8)? as usize;
        parse_date(self.d.get(at..at.checked_add(19)?)?)
    }
}

fn parse_date(s: &[u8]) -> Option<i64> {
    let n = |r: std::ops::Range<usize>| s[r].iter().try_fold(0i64, |a, c| c.is_ascii_digit().then(|| a * 10 + (c - b'0') as i64));
    if s.len() < 19 {
        return None;
    }
    let (y, mo, d, h, mi, sec) = (n(0..4)?, n(5..7)?, n(8..10)?, n(11..13)?, n(14..16)?, n(17..19)?);
    if !(1900..=2200).contains(&y) || !(1..=12).contains(&mo) || !(1..=31).contains(&d) || h > 23 || mi > 59 || sec > 60 {
        return None;
    }
    Some(crate::files::days(y, mo as u32, d as u32) * 86400 + h * 3600 + mi * 60 + sec)
}

/// Read a TIFF structure (also most camera RAW files).
pub fn tiff(d: &[u8]) -> Option<Exif> {
    let big = match d.get(..2)? {
        b"MM" => true,
        b"II" => false,
        _ => return None,
    };
    let t = Tiff { d, big };
    let mut out = Exif::default();
    let mut plain = None;
    let ifd = t.u32(4)? as usize;
    for (tag, at) in t.entries(ifd) {
        match tag {
            0x0112 if t.u16(at + 2) == Some(3) => {
                out.orientation = t.u16(at + 8);
                out.orientation_at = Some((at + 8, big));
            }
            0x0132 => plain = t.date(at),
            0x8769 => {
                let sub = t.u32(at + 8)? as usize;
                for (tag, at) in t.entries(sub) {
                    match tag {
                        0x9003 => out.taken = t.date(at).or(out.taken),
                        0x9004 => out.taken = out.taken.or(t.date(at)),
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
    out.taken = out.taken.or(plain);
    Some(out)
}

/// The EXIF part of a JPEG, and where its TIFF structure starts and ends.
fn jpeg_part(d: &[u8]) -> Option<(usize, usize)> {
    if d.get(..2)? != [0xFF, 0xD8] {
        return None;
    }
    let mut at = 2;
    loop {
        let m = d.get(at..at + 4)?;
        if m[0] != 0xFF {
            return None;
        }
        if m[1] == 0xFF {
            at += 1;
            continue;
        }
        // the picture itself starts: no more headers
        if m[1] == 0xDA || m[1] == 0xD9 {
            return None;
        }
        let len = u16::from_be_bytes([m[2], m[3]]) as usize;
        if len < 2 {
            return None;
        }
        if m[1] == 0xE1 && d.get(at + 4..at + 10) == Some(b"Exif\0\0") {
            return Some((at + 10, (at + 2 + len).min(d.len())));
        }
        at += 2 + len;
    }
}

/// From the first bytes of a JPEG or TIFF based file.
pub fn read(d: &[u8]) -> Option<Exif> {
    if d.starts_with(&[0xFF, 0xD8]) {
        let (a, b) = jpeg_part(d)?;
        let mut e = tiff(d.get(a..b)?)?;
        if let Some((at, _)) = &mut e.orientation_at {
            *at += a;
        }
        return Some(e);
    }
    tiff(d)
}

/// The orientation after turning the picture by quarters, clockwise.
pub fn turned(orientation: u16, quarters: u8) -> u16 {
    // plain ones clockwise in turn, then the mirrored ones
    let order: [u16; 4] = if matches!(orientation, 2 | 4 | 5 | 7) { [2, 7, 4, 5] } else { [1, 6, 3, 8] };
    let i = order.iter().position(|&o| o == orientation).unwrap_or(0);
    order[(i + quarters as usize) % 4]
}

/// A JPEG file turned by quarters by changing only its orientation mark: the picture's own data
/// stays as it is. None when it isn't a JPEG or its headers make no sense.
pub fn turn_jpeg(mut d: Vec<u8>, quarters: u8) -> Option<Vec<u8>> {
    if !d.starts_with(&[0xFF, 0xD8, 0xFF]) {
        return None;
    }
    match read(&d) {
        Some(Exif { orientation: Some(o), orientation_at: Some((at, big)), .. }) => {
            let v = turned(o, quarters);
            d.get_mut(at..at + 2)?.copy_from_slice(&if big { v.to_be_bytes() } else { v.to_le_bytes() });
            Some(d)
        }
        // EXIF without an orientation: adding an entry would move everything in it
        Some(_) => None,
        None if jpeg_part(&d).is_some() => None,
        None => {
            let v = turned(1, quarters) as u8;
            let mut part = vec![0xFF, 0xE1, 0, 34];
            part.extend_from_slice(b"Exif\0\0MM\0\x2A\0\0\0\x08\0\x01");
            part.extend_from_slice(&[0x01, 0x12, 0, 3, 0, 0, 0, 1, 0, v, 0, 0]);
            part.extend_from_slice(&[0; 4]);
            // JFIF's own part has to stay first
            let mut at = 2;
            if d.get(2..4) == Some(&[0xFF, 0xE0]) {
                at = 4 + u16::from_be_bytes([*d.get(4)?, *d.get(5)?]) as usize;
            }
            if at > d.len() {
                return None;
            }
            d.splice(at..at, part);
            Some(d)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A JPEG header with a date and an orientation.
    pub fn sample(big: bool, orientation: u16) -> Vec<u8> {
        let n16 = |v: u16| if big { v.to_be_bytes() } else { v.to_le_bytes() };
        let n32 = |v: u32| if big { v.to_be_bytes() } else { v.to_le_bytes() };
        let mut t: Vec<u8> = if big { b"MM\0\x2A".to_vec() } else { b"II\x2A\0".to_vec() };
        t.extend(n32(8));
        t.extend(n16(2));
        let entry = |t: &mut Vec<u8>, tag: u16, ty: u16, n: u32, v: [u8; 4]| {
            t.extend(n16(tag));
            t.extend(n16(ty));
            t.extend(n32(n));
            t.extend(v);
        };
        let o = n16(orientation);
        entry(&mut t, 0x0112, 3, 1, [o[0], o[1], 0, 0]);
        entry(&mut t, 0x8769, 4, 1, n32(38));
        t.extend(n32(0));
        assert_eq!(t.len(), 38);
        t.extend(n16(1));
        entry(&mut t, 0x9003, 2, 20, n32(56));
        t.extend(n32(0));
        assert_eq!(t.len(), 56);
        t.extend(b"2024:06:12 14:33:05\0");
        let mut d = vec![0xFF, 0xD8, 0xFF, 0xE1];
        d.extend(((t.len() + 8) as u16).to_be_bytes());
        d.extend(b"Exif\0\0");
        d.extend(t);
        d.extend([0xFF, 0xD9]);
        d
    }

    #[test]
    fn dates_and_orientation() {
        for big in [true, false] {
            let e = read(&sample(big, 6)).unwrap();
            assert_eq!(e.orientation, Some(6));
            assert_eq!(e.taken, Some(1_718_202_785));
        }
        assert_eq!(parse_date(b"0000:00:00 00:00:00"), None);
        assert_eq!(parse_date(b"    :  :     :  :  "), None);
    }

    #[test]
    fn turning() {
        for big in [true, false] {
            let d = turn_jpeg(sample(big, 6), 1).unwrap();
            assert_eq!(read(&d).unwrap().orientation, Some(3));
            assert_eq!(d.len(), sample(big, 6).len());
        }
        for o in 1..=8 {
            assert_eq!(turned(turned(o, 1), 3), o);
            assert_eq!(turned(o, 4), o);
        }
        // no EXIF: a part is added after JFIF's
        let plain = [0xFF, 0xD8, 0xFF, 0xE0, 0, 4, 1, 2, 0xFF, 0xD9].to_vec();
        let d = turn_jpeg(plain, 3).unwrap();
        assert_eq!(read(&d).unwrap().orientation, Some(8));
        assert_eq!(d[..8], [0xFF, 0xD8, 0xFF, 0xE0, 0, 4, 1, 2]);
        assert!(turn_jpeg(b"GIF89a".to_vec(), 1).is_none());
    }

    #[test]
    fn damaged_headers() {
        let d = sample(true, 1);
        for n in 0..d.len() {
            let _ = read(&d[..n]);
        }
        // every byte wrong in turn: any answer will do, but no crash
        for i in 0..d.len() {
            for v in [0, 1, 0x7F, 0xFF] {
                let mut x = d.clone();
                x[i] = v;
                let _ = read(&x);
                let _ = turn_jpeg(x, 1);
            }
        }
    }
}
