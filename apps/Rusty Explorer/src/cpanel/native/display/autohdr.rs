//! `AutoHDREnable` of one app: a number of flags, read and written the way Windows' own
//! DirectX settings do (directxdatabasehelper.dll). For all apps it is just 0 or 1.

/// Some(on or off) when the app has its own setting, None when it follows the one for all apps.
pub(super) fn read(value: Option<&str>) -> Option<bool> {
    let s = number(value)?;
    // two fields of 4 bits; 3 = not set
    let (low, mid, forced) = (s & 0xF, s >> 4 & 0xF, s & 0x1000 != 0);
    if low != 3 || forced {
        Some(forced || low != 0)
    } else {
        (mid != 3).then_some(mid != 0)
    }
}
/// The new value for on or off. None: the app needs none.
pub(super) fn write(old: Option<&str>, on: bool) -> Option<String> {
    let s = number(old).unwrap_or(0);
    let s = if on { s & !0xC | 3 | 0x1000 } else { s & !0x100F };
    let low = if s & 0xF != 0 && s & 0x800 != 0 { 1 } else { s & 0xF };
    let v = (s & 0xFFFF_FF3F | 0x30) & 0xFFFF_18F0 | low;
    (low != 3 || v & 0xFF00 != 0).then(|| v.to_string())
}
fn number(v: Option<&str>) -> Option<u32> {
    v?.trim().parse::<i64>().ok().map(|n| n as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn as_windows_writes_it() {
        assert_eq!(write(None, true).as_deref(), Some("4147"));
        assert_eq!(write(None, false).as_deref(), Some("48"));
        assert_eq!((read(Some("4147")), read(Some("48")), read(None)), (Some(true), Some(false), None));
        // a game Windows turned it on for
        assert_eq!(read(Some("2097")), Some(true));
        assert_eq!(read(write(Some("2097"), false).as_deref()), Some(false));
        assert_eq!(read(write(Some("2096"), true).as_deref()), Some(true));
        assert_eq!(read(Some("51")), None);
        assert_eq!(read(Some("x")), None);
    }
}
