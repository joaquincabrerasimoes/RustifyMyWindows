// GameSir SAPJoy "device info" frame (usage page 0xFFA0).
// Wire format taken from captured traffic of GameSir's own client on a
// NovaPro / Super Nova (T4NPro) and cross-checked with its main.js decoder.
// This query does not write flash, a profile, or lighting.
//
// The frame has no checksum. Its length byte excludes the report ID and
// counts itself. A battery byte of 0xFF means charging without a usable level.

pub const OUTPUT_REPORT_ID: u8 = 0x07;
pub const INPUT_REPORT_ID: u8 = 0x06;
pub const CMD_DEVICE_INFO: u8 = 0x0A;
pub const SUB_DEVICE_INFO: u8 = 0x01;
pub const OUTPUT_REPORT_LEN: usize = 32;

#[derive(Clone, Copy, Debug, Default)]
pub struct Reading {
    pub address: [u8; 6],
    pub answered: bool,
    pub percent: Option<u8>,
    pub charging: bool,
    pub device_id: u8,
    pub device_type: u8,
}

pub fn build_device_info_request(out: &mut [u8]) -> bool {
    let Some(frame) = out.get_mut(..OUTPUT_REPORT_LEN) else {
        return false;
    };
    frame.fill(0);
    frame[0] = OUTPUT_REPORT_ID;
    frame[1] = 0x03;
    frame[2] = CMD_DEVICE_INFO;
    frame[3] = SUB_DEVICE_INFO;
    true
}

pub fn decode_device_info(reply: &[u8]) -> Reading {
    let mut reading = Reading::default();

    // State frames share this collection, so check the full header and the
    // length through byte 14 before accepting a device-info reply.
    if reply.len() < 15
        || reply.get(0) != Some(&INPUT_REPORT_ID)
        || reply.get(2) != Some(&CMD_DEVICE_INFO)
        || reply.get(3) != Some(&SUB_DEVICE_INFO)
    {
        return reading;
    }

    let Some(&length) = reply.get(1) else {
        return reading;
    };
    if length < 14 || usize::from(length) + 1 > reply.len() {
        return reading;
    }

    let Some(address) = reply.get(7..13) else {
        return reading;
    };
    reading.address.copy_from_slice(address);
    reading.answered = true;
    reading.device_id = reply.get(4).copied().unwrap_or_default();
    reading.device_type = reply.get(14).copied().unwrap_or_default();

    if let Some(&battery) = reply.get(13) {
        if battery == 0xFF {
            reading.charging = true;
        } else {
            reading.percent = Some(battery.min(100));
        }
    }

    reading
}
