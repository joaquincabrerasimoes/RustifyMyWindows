#[derive(Clone, Copy, Debug, Default)]
pub struct BatteryReport {
    pub model: u8,
    pub state: u8,
    pub level: u8,
}

pub fn parse_battery_report(bytes: &[u8]) -> Option<BatteryReport> {
    if bytes.len() < 5
        || bytes.get(0) != Some(&0x03)
        || !matches!(bytes.get(2).copied(), Some(0x40 | 0x41))
    {
        return None;
    }

    Some(BatteryReport {
        model: *bytes.get(1)?,
        state: *bytes.get(3)?,
        level: *bytes.get(4)?,
    })
}

// Status frames use usage page 000A on most receivers. The FA65 "2.4G 8K HS
// Receiver" uses FF00:0001 with five input bytes and no output report.
pub fn is_status_collection(pid: u16, page: u16, usage: u16, in_len: u16, out_len: u16) -> bool {
    if page == 0x000A {
        return in_len >= 5;
    }
    pid == 0xFA65 && page == 0xFF00 && usage == 0x0001 && in_len == 5 && out_len == 0
}
