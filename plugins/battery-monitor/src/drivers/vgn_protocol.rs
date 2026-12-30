// VGN wireless mice and keyboards: read-only battery queries.
//
// Protocol layouts and device IDs come from VGN VHUB 4.0.11's Electron
// renderer; the same client is served at drive.vgnlab.com.cn. Only its Get
// commands are used.
//
// HidDev keeps a numbered report ID at byte zero and drops a leading zero
// ID. Callers select the collection with the usage page and usage in the table.
// A refused Weisheng reply means the board may be asleep, not at 0%.

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Family {
    Da,
    King,
    Kc2,
    LdMs,
    Yongjiaxin,
    Tjx,
    Weisheng,
    Beiying,
    Rongyuan,
    ByKeyboard,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Channel {
    Output,
    Feature,
}

#[derive(Clone, Copy, Debug)]
pub struct DeviceEntry {
    pub vid: u16,
    pub pid: u16,
    pub family: Family,
    pub channel: Channel,
    pub usage_page: u16,
    pub usage: i32,
    pub report_id: u8,
    pub receiver: bool,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Reading {
    pub answered: bool,
    pub percent: Option<u8>,
    pub charging: bool,
    pub millivolts: i32,
    pub wired: bool,
}

pub fn family_key(family: Family) -> &'static str {
    match family {
        Family::Da => "da",
        Family::King => "king",
        Family::Kc2 => "kc2",
        Family::LdMs => "ldms",
        Family::Yongjiaxin => "yongjiaxin",
        Family::Tjx => "tjx",
        Family::Weisheng => "weisheng",
        Family::Beiying => "beiying",
        Family::Rongyuan => "rongyuan",
        Family::ByKeyboard => "bykeyboard",
    }
}

macro_rules! device {
    ($vid:expr, $pid:expr, $family:ident, $channel:ident, $page:expr, $usage:expr, $id:expr, $receiver:expr) => {
        DeviceEntry {
            vid: $vid,
            pid: $pid,
            family: Family::$family,
            channel: Channel::$channel,
            usage_page: $page,
            usage: $usage,
            report_id: $id,
            receiver: $receiver,
        }
    };
}

// Exported from VGN VHUB 4.0.11's deviceList. Earlier drivers handle
// 3151:5038, 320F:5055, 320F:5088, 3554:F505, 3554:F506 and 3554:FA09.
pub const DEVICES: &[DeviceEntry] = &[
    device!(0x258A, 0x010C, Beiying, Feature, 0xFF00, 1, 6, false),
    device!(0x258A, 0x024E, Beiying, Feature, 0xFF00, 1, 9, false),
    device!(0x258A, 0x024F, Beiying, Output, 0xFF02, 2, 19, true),
    device!(0x258A, 0x026A, Beiying, Feature, 0xFF00, 1, 9, false),
    device!(0x258A, 0x027B, Beiying, Output, 0xFF02, 2, 19, true),
    device!(0x258A, 0x027E, Beiying, Feature, 0xFF00, 1, 9, false),
    device!(0x258A, 0x027F, Beiying, Output, 0xFF02, 2, 19, true),
    device!(0x3151, 0x502D, Rongyuan, Feature, 0xFFFF, 2, 0, false),
    device!(0x3151, 0x502F, Rongyuan, Feature, 0xFFFF, 2, 0, false),
    device!(0x3151, 0x5054, Rongyuan, Feature, 0xFFFF, 2, 0, false),
    device!(0x3151, 0x5055, Rongyuan, Feature, 0xFFFF, 2, 0, true),
    device!(0x3554, 0xF502, Da, Output, 0xFF02, 2, 8, false),
    device!(0x3554, 0xF503, Da, Output, 0xFF02, 2, 8, true),
    device!(0x3554, 0xF50A, Da, Output, 0xFF02, 2, 8, false),
    device!(0x3554, 0xF50B, Da, Output, 0xFF02, 2, 8, true),
    device!(0x3554, 0xF511, Da, Output, 0xFF02, 2, 8, false),
    device!(0x3554, 0xFB3D, Da, Output, 0xFF02, 2, 8, false),
    device!(0x3554, 0xFB3E, Da, Output, 0xFF02, 2, 8, true),
    device!(0x3554, 0xFB49, Da, Output, 0xFF02, 2, 8, true),
    device!(0x3554, 0xFB4A, Da, Output, 0xFF02, 2, 8, true),
    device!(0x3554, 0xFB4B, Da, Output, 0xFF02, 2, 8, true),
    device!(0x3554, 0xFB50, Da, Output, 0xFF02, 2, 8, true),
    device!(0x3554, 0xFB51, Da, Output, 0xFF02, 2, 8, false),
    device!(0x3554, 0xFB52, Da, Output, 0xFF02, 2, 8, true),
    device!(0x3554, 0xFB53, Da, Output, 0xFF02, 2, 8, false),
    device!(0x3554, 0xFB54, Da, Output, 0xFF02, 2, 8, true),
    device!(0x3554, 0xFB55, Da, Output, 0xFF02, 2, 8, false),
    device!(0x3554, 0xFB56, Da, Output, 0xFF02, 2, 8, true),
    device!(0x3554, 0xFB57, Da, Output, 0xFF02, 2, 8, false),
    device!(0x3554, 0xFB58, Da, Output, 0xFF02, 2, 8, true),
    device!(0x3554, 0xFB59, Da, Output, 0xFF02, 2, 8, false),
    device!(0x372E, 0x10AC, King, Output, 0xFF10, 16, 32, false),
    device!(0x372E, 0x10AD, King, Output, 0xFF10, 16, 32, true),
    device!(0x373B, 0x1028, Weisheng, Output, 0xFF1C, 146, 4, false),
    device!(0x373B, 0x1029, Weisheng, Output, 0xFF1C, 146, 4, true),
    device!(0x3837, 0x4042, Yongjiaxin, Output, 0xFF01, 16, 0, false),
    device!(0x391D, 0x1001, Yongjiaxin, Output, 0xFF01, 16, 0, false),
    device!(0x391D, 0x1003, Yongjiaxin, Output, 0xFF01, 16, 0, false),
    device!(0x391D, 0x1005, Da, Output, 0xFF02, 2, 8, false),
    device!(0x391D, 0x100A, Yongjiaxin, Output, 0xFF01, 16, 0, false),
    device!(0x391D, 0x100B, Yongjiaxin, Output, 0xFF01, 16, 0, false),
    device!(0x391D, 0x1017, Yongjiaxin, Output, 0xFF01, 16, 0, false),
    device!(0x391D, 0x1019, Yongjiaxin, Output, 0xFF01, 16, 0, false),
    device!(0x391D, 0x101B, LdMs, Output, 0xFFA0, 2, 160, false),
    device!(0x391D, 0x101D, Da, Output, 0xFF02, 2, 8, false),
    device!(0x391D, 0x1023, Kc2, Output, 0xFFC1, 1, 0, false),
    device!(0x391D, 0x1024, Kc2, Output, 0xFFC1, 1, 0, false),
    device!(0x391D, 0x1025, Kc2, Output, 0xFFC1, 1, 0, false),
    device!(0x391D, 0x1026, Kc2, Output, 0xFFC1, 1, 0, false),
    device!(0x391D, 0x102D, Da, Output, 0xFF02, 2, 8, true),
    device!(0x391D, 0x102E, LdMs, Output, 0xFFA0, 2, 160, false),
    device!(0x391D, 0x1032, Da, Output, 0xFF02, 2, 8, false),
    device!(0x391D, 0x1034, Da, Output, 0xFF02, 2, 8, false),
    device!(0x391D, 0x1035, Da, Output, 0xFF02, 2, 8, false),
    device!(0x391D, 0x1036, Da, Output, 0xFF02, 2, 8, false),
    device!(0x391D, 0x1037, LdMs, Output, 0xFFA0, 2, 160, false),
    device!(0x391D, 0x1038, Da, Output, 0xFF02, 2, 8, false),
    device!(0x391D, 0x1039, Da, Output, 0xFF02, 2, 8, true),
    device!(0x391D, 0x103C, Kc2, Output, 0xFFC1, 1, 0, false),
    device!(0x391D, 0x103D, Kc2, Output, 0xFFC1, 1, 0, false),
    device!(0x391D, 0x1042, Kc2, Output, 0xFFC1, 1, 0, false),
    device!(0x391D, 0x1043, Kc2, Output, 0xFFC1, 1, 0, false),
    device!(0x391D, 0x1045, Kc2, Output, 0xFFC1, 1, 0, false),
    device!(0x391D, 0x1A01, Yongjiaxin, Output, 0xFF01, 16, 0, true),
    device!(0x391D, 0x1A03, Yongjiaxin, Output, 0xFF01, 16, 0, true),
    device!(0x391D, 0x1A05, Da, Output, 0xFF02, 2, 8, true),
    device!(0x391D, 0x1A09, Yongjiaxin, Output, 0xFF01, 16, 0, true),
    device!(0x391D, 0x1A0A, Yongjiaxin, Output, 0xFF01, 16, 0, true),
    device!(0x391D, 0x1A14, Yongjiaxin, Output, 0xFF01, 16, 0, true),
    device!(0x391D, 0x1A16, Yongjiaxin, Output, 0xFF01, 16, 0, true),
    device!(0x391D, 0x1A18, LdMs, Output, 0xFFA0, 2, 160, true),
    device!(0x391D, 0x1A1A, Da, Output, 0xFF02, 2, 8, true),
    device!(0x391D, 0x1A20, Kc2, Output, 0xFFC1, 1, 0, true),
    device!(0x391D, 0x1A21, Kc2, Output, 0xFFC1, 1, 0, true),
    device!(0x391D, 0x1A22, Kc2, Output, 0xFFC1, 1, 0, true),
    device!(0x391D, 0x1A23, Kc2, Output, 0xFFC1, 1, 0, true),
    device!(0x391D, 0x1A29, LdMs, Output, 0xFFA0, 2, 160, true),
    device!(0x391D, 0x1A2A, LdMs, Output, 0xFFA0, 2, 160, true),
    device!(0x391D, 0x1A2F, Da, Output, 0xFF02, 2, 8, true),
    device!(0x391D, 0x1A30, Da, Output, 0xFF02, 2, 8, true),
    device!(0x391D, 0x1A31, Da, Output, 0xFF02, 2, 8, true),
    device!(0x391D, 0x1A32, Da, Output, 0xFF02, 2, 8, true),
    device!(0x391D, 0x1A33, Da, Output, 0xFF02, 2, 8, false),
    device!(0x391D, 0x1A35, Kc2, Output, 0xFFC1, 1, 0, true),
    device!(0x391D, 0x1A36, Kc2, Output, 0xFFC1, 1, 0, true),
    device!(0x391D, 0x1A3B, Kc2, Output, 0xFFC1, 1, 0, true),
    device!(0x391D, 0x1A3C, Kc2, Output, 0xFFC1, 1, 0, true),
    device!(0x391D, 0x1A3E, Kc2, Output, 0xFFC1, 1, 0, true),
    device!(0x391D, 0x2001, Rongyuan, Feature, 0xFFFF, 2, 0, false),
    device!(0x391D, 0x2003, Beiying, Feature, 0xFF00, 1, 9, false),
    device!(0x391D, 0x2004, Beiying, Feature, 0xFF00, 1, 9, false),
    device!(0x391D, 0x2005, Beiying, Feature, 0xFF00, 1, 9, false),
    device!(0x391D, 0x2006, Beiying, Feature, 0xFF00, 1, 9, false),
    device!(0x391D, 0x200B, ByKeyboard, Output, 0xFF60, 97, 9, false),
    device!(0x391D, 0x200C, ByKeyboard, Output, 0xFF60, 97, 9, false),
    device!(0x391D, 0x200D, Rongyuan, Feature, 0xFFFF, 2, 0, false),
    device!(0x391D, 0x200F, Rongyuan, Feature, 0xFFFF, 2, 0, false),
    device!(0x391D, 0x2016, Rongyuan, Feature, 0xFFFF, 2, 0, false),
    device!(0x391D, 0x2A01, Beiying, Output, 0xFF02, 2, 19, true),
    device!(0x391D, 0x2A02, Beiying, Output, 0xFF02, 2, 19, true),
    device!(0x391D, 0x2A03, ByKeyboard, Output, 0xFF60, 97, 9, true),
    device!(0x391D, 0x2A04, ByKeyboard, Output, 0xFF60, 97, 9, true),
    device!(0x391D, 0x2A05, Rongyuan, Feature, 0xFFFF, 2, 0, true),
    // Absent from the client; mapped to the 2A03 dongle's collections.
    // These three mappings are untested.
    device!(0x391D, 0x2A06, ByKeyboard, Output, 0xFF60, 97, 9, true),
    device!(0x391D, 0x2A0A, ByKeyboard, Output, 0xFF60, 97, 9, true),
    device!(0x258A, 0x02D7, ByKeyboard, Output, 0xFF60, 97, 9, true),
    device!(0x391D, 0x2A07, Rongyuan, Feature, 0xFFFF, 2, 0, true),
    device!(0x9981, 0x6002, King, Output, 0xFF10, 16, 32, false),
    device!(0x9981, 0x7002, King, Output, 0xFF10, 16, 32, true),
    device!(0xA8A4, 0x2355, Tjx, Output, 0xFF01, 16, 240, false),
    device!(0xA8A5, 0x2255, Tjx, Output, 0xFF01, 16, 240, true),
];

pub fn find(vid: u16, pid: u16) -> Option<&'static DeviceEntry> {
    DEVICES.iter().find(|entry| entry.vid == vid && entry.pid == pid)
}

fn da_checksum(frame: &[u8; 16], report_id: u8) -> u8 {
    let sum = frame[..15]
        .iter()
        .fold(0u8, |sum, byte| sum.wrapping_add(*byte));
    85u8.wrapping_sub(sum).wrapping_sub(report_id)
}

fn rongyuan_checksum(frame: &[u8; 64]) -> u8 {
    let sum = frame[..7]
        .iter()
        .fold(0u8, |sum, byte| sum.wrapping_add(*byte));
    255u8.wrapping_sub(sum)
}

fn skip_report_id(reply: &[u8], report_id: u8) -> usize {
    usize::from(
        reply.len() >= 2 && report_id != 0 && reply.first() == Some(&report_id),
    )
}

fn skip_one_of_report_ids(reply: &[u8], ids: &[u8]) -> usize {
    usize::from(
        reply.len() >= 2
            && reply
                .first()
                .is_some_and(|first| ids.iter().any(|id| *id != 0 && first == id)),
    )
}

fn level(value: u8) -> Option<u8> {
    (value <= 100).then_some(value)
}

// Request bodies exclude the report ID. Callers prepend it before using HidDev.

pub fn build_da_request(cmd: u8, report_id: u8) -> Vec<u8> {
    let mut frame = [0u8; 16];
    frame[0] = cmd;
    frame[15] = da_checksum(&frame, report_id);
    frame.to_vec()
}

pub fn build_king_request(cmd: u8) -> Vec<u8> {
    let mut frame = [0u8; 8];
    frame[0] = 0x11;
    frame[2] = 0x01;
    frame[3] = 0x01;
    frame[5] = 0x01;
    frame[7] = cmd;
    frame.to_vec()
}

pub fn build_kc2_request(cmd: u8) -> Vec<u8> {
    let mut frame = [0u8; 32];
    frame[0] = cmd;
    frame.to_vec()
}

pub fn build_ld_ms_request(cmd: u8, sub: u8) -> Vec<u8> {
    let mut frame = [0u8; 32];
    frame[0] = cmd;
    frame[1] = sub;
    frame.to_vec()
}

pub fn build_yongjiaxin_request(cmd: u8) -> Vec<u8> {
    let mut frame = [0u8; 64];
    frame[0] = 0x55;
    frame[1] = cmd;
    frame.to_vec()
}

pub fn build_tjx_request(cmd: u8) -> Vec<u8> {
    let mut frame = [0u8; 63];
    frame[0] = cmd;
    frame[1] = 0x02;
    frame[3] = 2;
    frame.to_vec()
}

pub fn build_weisheng_request(cmd: u8) -> Vec<u8> {
    let mut frame = [0u8; 7];
    frame[2] = cmd;
    frame[3] = 6;
    frame.to_vec()
}

pub fn build_beiying_feature_request(cmd: u8) -> Vec<u8> {
    let mut frame = [0u8; 520];
    frame[0] = cmd;
    frame[3] = 0x01;
    frame[5] = 0x02;
    frame.to_vec()
}

pub fn build_beiying_output_request(cmd: u8, sub: u8, report_id: u8) -> Vec<u8> {
    let mut frame = [0u8; 19];
    frame[0] = cmd;
    frame[1] = sub;
    frame[18] = frame[..18]
        .iter()
        .fold(report_id, |sum, byte| sum.wrapping_add(*byte));
    frame.to_vec()
}

pub fn build_rongyuan_request(cmd: u8) -> Vec<u8> {
    let mut frame = [0u8; 64];
    frame[0] = cmd;
    frame[7] = rongyuan_checksum(&frame);
    frame.to_vec()
}

pub fn build_by_keyboard_request(cmd: u8, report_id: u8) -> Vec<u8> {
    let mut frame = [0u8; 63];
    frame[0] = cmd;
    frame[3] = 0x01;
    let sum = frame[..62]
        .iter()
        .fold(report_id, |sum, byte| sum.wrapping_add(*byte));
    frame[62] = 255u8.wrapping_sub(sum);
    frame.to_vec()
}

pub fn decode_da(reply: &[u8], report_id: u8) -> Reading {
    let Some(d) = reply.get(skip_report_id(reply, report_id)..) else {
        return Reading::default();
    };
    let (Some(&4), Some(&raw), Some(&charge), Some(&high), Some(&low)) =
        (d.first(), d.get(5), d.get(6), d.get(7), d.get(8))
    else {
        return Reading::default();
    };
    let Some(percent) = level(raw) else {
        return Reading::default();
    };
    Reading {
        answered: true,
        percent: Some(percent),
        charging: charge == 1,
        millivolts: i32::from(u16::from_be_bytes([high, low])),
        ..Reading::default()
    }
}

pub fn decode_king(reply: &[u8], report_id: u8) -> Reading {
    let Some(d) = reply.get(skip_report_id(reply, report_id) + 7..) else {
        return Reading::default();
    };
    let (Some(&8), Some(&link), Some(&raw)) = (d.first(), d.get(8), d.get(9))
    else {
        return Reading::default();
    };
    let Some(percent) = level(raw) else {
        return Reading::default();
    };
    let wired = link & 0x02 == 0;
    Reading {
        answered: true,
        percent: Some(percent),
        charging: wired,
        wired,
        ..Reading::default()
    }
}

pub fn decode_kc2(reply: &[u8], report_id: u8) -> Reading {
    let Some(d) = reply.get(skip_report_id(reply, report_id)..) else {
        return Reading::default();
    };
    let (Some(&6), Some(&raw)) = (d.first(), d.get(19)) else {
        return Reading::default();
    };
    let Some(percent) = level(raw & 127) else {
        return Reading::default();
    };
    Reading {
        answered: true,
        percent: Some(percent),
        ..Reading::default()
    }
}

pub fn decode_ld_ms(reply: &[u8], report_id: u8) -> Reading {
    let Some(d) = reply.get(skip_report_id(reply, report_id)..) else {
        return Reading::default();
    };
    let (Some(&cmd), Some(&sub), Some(&third)) = (d.first(), d.get(1), d.get(2))
    else {
        return Reading::default();
    };
    if cmd == 2 && sub == 37 {
        return level(third).map_or_else(Reading::default, |percent| Reading {
            answered: true,
            percent: Some(percent),
            ..Reading::default()
        });
    }
    if cmd == 0x50 {
        let Some(&raw) = d.get(7) else {
            return Reading::default();
        };
        let Some(percent) = level(raw) else {
            return Reading::default();
        };
        let wired = sub == 0 && third == 0;
        return Reading {
            answered: true,
            percent: Some(percent),
            charging: wired,
            wired,
            ..Reading::default()
        };
    }
    Reading::default()
}

pub fn decode_yongjiaxin(reply: &[u8], report_id: u8) -> Reading {
    let Some(d) = reply.get(skip_report_id(reply, report_id)..) else {
        return Reading::default();
    };
    let (Some(&prefix), Some(&0x30), Some(&raw), Some(&link)) =
        (d.first(), d.get(1), d.get(8), d.get(9))
    else {
        return Reading::default();
    };
    // Dragonfly 3 SE receivers can answer AA 30 to a 55 30 query.
    if prefix != 0x55 && prefix != 0xAA {
        return Reading::default();
    }
    let Some(percent) = level(raw) else {
        return Reading::default();
    };
    let wired = link == 1;
    Reading {
        answered: true,
        percent: Some(percent),
        charging: wired,
        wired,
        ..Reading::default()
    }
}

pub fn decode_tjx(reply: &[u8], report_id: u8) -> Reading {
    let Some(d) = reply.get(skip_report_id(reply, report_id)..) else {
        return Reading::default();
    };
    let (Some(&0x30), Some(&0x02), Some(&length), Some(&raw), Some(&charge)) =
        (d.first(), d.get(1), d.get(3), d.get(7), d.get(8))
    else {
        return Reading::default();
    };
    if length < 2 {
        return Reading::default();
    }
    let Some(percent) = level(raw) else {
        return Reading::default();
    };
    Reading {
        answered: true,
        percent: Some(percent),
        charging: charge == 1,
        ..Reading::default()
    }
}

pub fn decode_weisheng(reply: &[u8], report_id: u8) -> Reading {
    let Some(d) = reply.get(skip_report_id(reply, report_id)..) else {
        return Reading::default();
    };
    let (Some(&26), Some(&length), Some(&raw), Some(_)) =
        (d.get(2), d.get(3), d.get(7), d.get(8))
    else {
        return Reading::default();
    };
    if length == 0xFF {
        return Reading::default();
    }
    level(raw).map_or_else(Reading::default, |percent| Reading {
        answered: true,
        percent: Some(percent),
        ..Reading::default()
    })
}

pub fn decode_beiying_feature(reply: &[u8], _report_id: u8) -> Reading {
    let Some(&raw) = reply.get(skip_one_of_report_ids(reply, &[6, 9]) + 8) else {
        return Reading::default();
    };
    level(raw).map_or_else(Reading::default, |percent| Reading {
        answered: true,
        percent: Some(percent),
        ..Reading::default()
    })
}

pub fn decode_beiying_output(reply: &[u8], _report_id: u8) -> Reading {
    let Some(d) = reply.get(skip_one_of_report_ids(reply, &[19])..) else {
        return Reading::default();
    };
    let (Some(&0x4A), Some(&raw)) = (d.first(), d.get(4)) else {
        return Reading::default();
    };
    level(raw).map_or_else(Reading::default, |percent| Reading {
        answered: true,
        percent: Some(percent),
        ..Reading::default()
    })
}

pub fn decode_rongyuan(reply: &[u8], _report_id: u8) -> Reading {
    // Report ID zero is already removed by HidDev. Some SKUs echo command
    // 130 before the level; others send the bare level.
    let Some(&first) = reply.first() else {
        return Reading::default();
    };
    let raw = if first == 130 {
        let Some(&second) = reply.get(1) else {
            return Reading::default();
        };
        second
    } else {
        first
    };
    level(raw).map_or_else(Reading::default, |percent| Reading {
        answered: true,
        percent: Some(percent),
        ..Reading::default()
    })
}

pub fn decode_by_keyboard(reply: &[u8], report_id: u8) -> Reading {
    let Some(d) = reply.get(skip_report_id(reply, report_id)..) else {
        return Reading::default();
    };
    let (
        Some(&0x87),
        Some(&0x00),
        Some(&0x01),
        Some(&0x00),
        Some(&length),
        Some(&raw),
        Some(&flags),
        Some(&checksum),
    ) = (
        d.first(),
        d.get(1),
        d.get(3),
        d.get(4),
        d.get(5),
        d.get(6),
        d.get(7),
        d.get(62),
    )
    else {
        return Reading::default();
    };
    if length < 2 {
        return Reading::default();
    }
    let sum = d[..62]
        .iter()
        .fold(report_id, |sum, byte| sum.wrapping_add(*byte));
    if checksum != 255u8.wrapping_sub(sum) {
        return Reading::default();
    }
    let Some(percent) = level(raw) else {
        return Reading::default();
    };
    Reading {
        answered: true,
        percent: Some(percent),
        charging: flags & 0xF0 != 0,
        ..Reading::default()
    }
}
