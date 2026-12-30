// Receivers and cables whose exact USB IDs and collection shapes match a shared
// battery reader. The collection check keeps unrelated devices from receiving
// a family's request.
//
// Confirmed on hardware by an owner: HATOR Pulsar 3 PRO 379A:3904 (issue #4374),
// ENDORFY LIV Plus 3738:00AE with Compx frames 08 03 / 08 04 (issue #4413),
// and IQUNIX Receiver 320F:5048 (issue #4854). The IQUNIX reply does not echo
// the request ID: byte 7 is 01, byte 8 is the level, and byte 9 is not charging.
//
// From an owner's capture, without a hardware test: 258A:0138 uses feature
// request 09 0C 09 01 01 00 01 00 (issue #5110). Its reply repeats the request
// and adds the level at byte 8. Only 100% has been captured; charging is unknown.
//
// EVision receivers are asked at most once every ten minutes so a sleeping
// keyboard is not woken. A receiver that has never answered gets five tries
// before the same interval is applied.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use crate::devices::PollContext;
use crate::drivers::{
    atk_bitmouse, darmoshark, endorfy, headset_chips, kysona, lamzu, machenike,
    mchose_g3, mchose_v9pro, ml903_nearlink, pressplay_icarus, raigor, semico,
    sinowealth_receiver,
};
use crate::hid::{self, HidColl, HidDev};
use crate::model::{DeviceKind, DeviceStatus};
use crate::util::{ask_hid, hex4, sleep_ms, tick_ms};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Family {
    Compx,
    Bitmouse,
    Holtek,
    DriverCore,
    Launcher,
    Icarus,
    Raigor,
    Telink,
    Sinowealth,
    Evision,
    Iqunix,
    EvisionMouse,
    Semico,
    Yjx,
    Blk,
    SemicoMouse,
    NearLink,
    Xiberia,
    Hecate,
    Feature09,
}

#[derive(Clone, Copy)]
struct Known {
    vid: u16,
    pid: u16,
    family: Family,
    name: Option<&'static str>,
    cable: bool,
}

macro_rules! row {
    ($vid:expr, $pid:expr, $family:ident, $name:expr) => {
        Known {
            vid: $vid,
            pid: $pid,
            family: Family::$family,
            name: $name,
            cable: false,
        }
    };
    ($vid:expr, $pid:expr, $family:ident, $name:expr, cable) => {
        Known {
            vid: $vid,
            pid: $pid,
            family: Family::$family,
            name: $name,
            cable: true,
        }
    };
}

const KNOWN: &[Known] = &[
    // HATOR and HELLYBERRY mice.
    row!(0x379A, 0x3904, Compx, Some("HATOR Pulsar 3 PRO")),
    row!(0x379A, 0x3907, Compx, Some("HATOR Pulsar 3")),
    row!(0x379A, 0x3906, Compx, Some("HATOR Pulsar 3")),
    row!(0x379A, 0x3901, Compx, Some("HATOR Pulsar 3 Ultra")),
    row!(0x379A, 0x3930, Compx, Some("HATOR Pulsar 4")),
    row!(0x379A, 0x0CF0, Compx, Some("HATOR Quasar 3")),
    row!(0x379A, 0x0CEF, Compx, Some("HATOR Quasar 3")),
    row!(0x379A, 0x3308, Compx, Some("HATOR Quasar 3 Ultra")),
    row!(0x379A, 0x3331, Compx, Some("HATOR Quasar 3S PRO")),
    row!(0x379A, 0x3608, Compx, Some("HATOR Stellar")),
    row!(0x379A, 0xA202, Compx, Some("HELLYBERRY HM47")),
    // DAREU.
    row!(0x260D, 0x1175, Compx, Some("DAREU A950 GM")),
    row!(0x260D, 0x1261, Compx, Some("DAREU AE6 V2")),
    row!(0x260D, 0x1257, Compx, Some("DAREU AE7")),
    row!(0x260D, 0x1118, Compx, Some("DAREU A950G")),
    row!(0x260D, 0x1112, Compx, Some("DAREU A950 Pro")),
    row!(0x260D, 0x1334, Compx, Some("DAREU A950 WING")),
    row!(0x260D, 0x1227, Compx, Some("DAREU wireless mouse")),
    row!(0x260D, 0x1156, Compx, Some("DAREU wireless mouse")),
    row!(0x260D, 0x1115, Compx, Some("DAREU wireless mouse")),
    row!(0x260D, 0x1219, Compx, Some("DAREU wireless mouse")),
    row!(0x260D, 0x1288, Compx, Some("DAREU wireless mouse")),
    row!(0x260D, 0x1108, Compx, Some("DAREU wireless mouse")),
    // HECATE mice; the 35BB headsets have no 17-byte collection.
    row!(0x35BB, 0xD011, Compx, Some("HECATE G2M PRO")),
    row!(0x35BB, 0xD013, Compx, Some("HECATE G5M Pro")),
    row!(0x35BB, 0xD017, Compx, Some("HECATE G5M Ultra")),
    // ENDORFY. The Celeris 1800 on 3738:00BB is read elsewhere.
    row!(0x3738, 0x00AE, Compx, Some("ENDORFY LIV Plus Wireless")),
    row!(0x3299, 0x00A6, Compx, Some("ENDORFY LIV Plus Wireless")),
    row!(0x3738, 0x00B0, Compx, Some("ENDORFY LIV Wireless")),
    row!(0x3738, 0x00B1, Compx, Some("ENDORFY LIV Wireless")),
    row!(0x3738, 0x00B2, Compx, Some("ENDORFY LIV Wireless")),
    row!(0x3738, 0x00BD, Evision, Some("ENDORFY Celeris 1800")),
    row!(0x3738, 0x00C1, Evision, Some("ENDORFY Thock V2 TKL Wireless")),
    row!(0x3738, 0x00C3, Evision, Some("ENDORFY Thock V2 Compact Wireless")),
    row!(0x3738, 0x00C5, Evision, Some("ENDORFY Thock V2 75% Wireless")),
    row!(0x3738, 0x00C7, Evision, Some("ENDORFY Thock V2 Wireless")),
    row!(0x25AA, 0x400F, Compx, Some("Philips Evnia mouse")),
    // ATK / VXE: protocol assigned by ATK HUB.
    row!(0x373B, 0x11DC, Bitmouse, Some("ATK / VXE NK mouse")),
    row!(0x373B, 0x12F5, Bitmouse, Some("ATK / VXE wireless mouse")),
    row!(0x373B, 0x12CD, Bitmouse, Some("ATK / VXE wireless mouse")),
    row!(0x373B, 0x11DB, Bitmouse, Some("ATK A9 PRO MAX 2.0 NK"), cable),
    row!(0x373B, 0x1264, Bitmouse, Some("ATK A9 PRO MAX 2.0 NK"), cable),
    row!(0x373B, 0x1224, Bitmouse, Some("ATK A9 PLUS 2.0 NK"), cable),
    row!(0x373B, 0x1263, Bitmouse, Some("ATK A9 PLUS 2.0 NK"), cable),
    row!(0x373B, 0x1223, Bitmouse, Some("ATK A9 2.0 NK"), cable),
    row!(0x373B, 0x1305, Bitmouse, Some("ATK A9 3.0 NK"), cable),
    row!(0x373B, 0x1312, Bitmouse, Some("ATK PHANTOM ULTIMATE"), cable),
    row!(0x373B, 0x12DC, Bitmouse, Some("VXE R1 SE+"), cable),
    row!(0x373B, 0x10F0, Holtek, Some("ATK wireless mouse")),
    row!(0x373B, 0x112D, Holtek, Some("ATK A9 PRO"), cable),
    // DriverCore ("XVI") products.
    row!(0x3662, 0x2004, DriverCore, Some("Pwnage StormBreaker")),
    row!(0x3662, 0x2006, DriverCore, Some("Pwnage Trinity CF")),
    row!(0x2022, 0x2865, DriverCore, Some("ThundeRobot ML903")),
    row!(0x2022, 0x2869, DriverCore, Some("ThundeRobot ML903")),
    row!(0x2022, 0x2867, DriverCore, Some("ThundeRobot ML903"), cable),
    row!(0x2023, 0xF024, DriverCore, Some("MCHOSE AX5")),
    row!(0x2023, 0xF006, DriverCore, Some("Darmoshark 4K dock mouse")),
    row!(0x2023, 0xF038, DriverCore, Some("Noir M2 Pro")),
    // Nordic shared vendor ID with the Darmoshark / WAIZOWL query.
    row!(0x1915, 0x0728, Launcher, Some("WAIZOWL OGM 8K")),
    row!(0x1915, 0x07A0, Launcher, Some("WAIZOWL OGM V2")),
    row!(0x1915, 0x07A3, Launcher, Some("WAIZOWL OGM Cloud XS")),
    row!(0x1915, 0x0805, Launcher, Some("Darmoshark M3 ULTRA")),
    row!(0x1915, 0x0801, Launcher, Some("Darmoshark wireless mouse")),
    row!(0x1915, 0x073A, Launcher, Some("Darmoshark M3 PRO MAX")),
    row!(0x1915, 0x073E, Launcher, Some("Darmoshark M3 Micro Pro")),
    row!(0x1915, 0x0809, Launcher, Some("Darmoshark M3 Micro V2")),
    row!(0x1915, 0x0746, Launcher, Some("Orbital Pathfinder")),
    row!(0x1915, 0x080C, Launcher, Some("Orbital Pathfinder 1A")),
    row!(0x1915, 0x0810, Launcher, Some("Beast One Pro")),
    row!(0x1915, 0x074E, Launcher, Some("HM420")),
    row!(0x1915, 0x0724, Launcher, Some("Lethal Gaming Gear LA-1")),
    row!(0x1915, 0x3301, Launcher, Some("TRIAINA 8K")),
    row!(0x7768, 0x642C, Icarus, Some("Inphic IN9 SLE")),
    // Other dongles of raigor.cpp's vendor IDs.
    row!(0x32C2, 0x0018, Raigor, None),
    row!(0x32C2, 0x0012, Raigor, None),
    row!(0x32C2, 0x0025, Raigor, None),
    row!(0x32C2, 0xFF00, Raigor, None),
    row!(0x1EA7, 0x0169, Raigor, None),
    row!(0x1EA7, 0x0067, Raigor, None),
    row!(0x1EA7, 0x0002, Raigor, None),
    // Telink receivers.
    row!(0x248A, 0xFF41, Telink, Some("Acer OMR404")),
    row!(0x248A, 0xFF43, Telink, Some("ARDOR GAMING Fury Plus")),
    row!(0x248A, 0xFF4B, Telink, Some("RAKK Kaptan")),
    // EWEADN A5 capture; this is not EWEADN's own ID.
    row!(0x258A, 0x0138, Feature09, None),
    row!(0x258A, 0x002E, Sinowealth, Some("HATOR Pulsar")),
    // EVision keyboards.
    row!(0x320F, 0x5048, Iqunix, Some("IQUNIX keyboard")),
    row!(0x320F, 0x511C, Evision, None), // Redragon K719 PRO.
    row!(0x320F, 0x22AA, Evision, None), // Redragon K552 Wireless.
    row!(0x320F, 0x5152, Evision, Some("Akko wireless keyboard")),
    row!(0x320F, 0x50BD, Evision, Some("FL ESPORTS CMK NX108")),
    row!(0x320F, 0x50C1, Evision, None),
    row!(0x320F, 0x50A0, Evision, None),
    row!(0x320F, 0x50E5, Evision, None),
    row!(0x320F, 0x5125, Evision, None),
    row!(0x388D, 0x0025, Evision, Some("Lofree Hyzen 67")),
    row!(0x3783, 0x9001, Evision, Some("Varmilo wireless keyboard")),
    row!(0x3233, 0x0018, Evision, Some("Ducky One X")),
    row!(0x3233, 0x001A, Evision, Some("Ducky One X")),
    row!(0x3233, 0x001C, Evision, Some("Ducky One X Mini")),
    row!(0x379A, 0x0903, Evision, Some("HATOR Icefall Mecha TKL")),
    row!(0x17EF, 0x614B, Evision, Some("Lenovo Legion K7")),
    row!(0x17EF, 0x61A2, Evision, Some("Lenovo XiaoXin K5 Pro")),
    row!(0x2717, 0x50A9, Evision, Some("Xiaomi MK71 Pro")),
    row!(0x24AE, 0x407B, Evision, Some("Rapoo V500PRO")),
    // Second batch: exact family collections, untested on hardware.
    row!(0x276D, 0x1101, Raigor, Some("HyeKu keyboard")),
    row!(0x276D, 0x3507, Raigor, Some("HP Engineer 1")),
    row!(0x276D, 0x2068, Raigor, Some("Vandrox Rush")),
    row!(0x276D, 0x1902, Raigor, Some("Rexus QZ10")),
    row!(0x276D, 0x3501, Raigor, None),
    row!(0x09DA, 0x0025, Raigor, Some("A4Tech wireless device")),
    row!(0x2B89, 0x0043, Raigor, Some("UGREEN wireless mouse")),
    row!(0x2B89, 0x6209, Raigor, Some("UGREEN MU006")),
    row!(0x2B89, 0x0912, Raigor, Some("UGREEN wireless mouse")),
    row!(0x2B89, 0x6206, Raigor, Some("UGREEN wireless mouse")),
    row!(0x03F0, 0x6341, Raigor, Some("HP 330 combo")),
    row!(0x03F0, 0x6241, Raigor, Some("HP 150 Wireless Mouse")),
    row!(0x03F0, 0x0066, Raigor, Some("HP M290")),
    row!(0x145F, 0x0326, Raigor, Some("Trust GXT 929 HELOX")),
    row!(0x145F, 0x0343, Raigor, Some("Trust VAIYA Keyboard")),
    row!(0x1956, 0x3005, Raigor, None),
    row!(0x17EF, 0x6242, Raigor, Some("Lenovo KN210")),
    row!(0x046A, 0xC124, Raigor, Some("CHERRY MW 2300")),
    row!(0x056E, 0x10AD, Raigor, Some("ELECOM Silent Keyboard")),
    row!(0x056E, 0x01C8, Raigor, Some("ELECOM Precisionist")),
    row!(0x3285, 0x0F04, Raigor, Some("Nacon GM-190")),
    row!(0x3938, 0x1283, Raigor, None),
    row!(0x3044, 0xEAC6, Raigor, Some("MIIIW wireless device")),
    row!(0x2717, 0x5023, Raigor, Some("Xiaomi wireless mouse")),
    row!(0x339B, 0x4702, Raigor, Some("HONOR wireless mouse")),
    row!(0x12D1, 0x10DD, Icarus, Some("HUAWEI Mouse GT")),
    row!(0x12D1, 0x10DB, Icarus, Some("HUAWEI Mouse CD28S")),
    row!(0x12D1, 0x10E5, Icarus, Some("HUAWEI wireless mouse")),
    row!(0x12D1, 0x10E3, Icarus, Some("HUAWEI Mouse HH26K")),
    row!(0x25AA, 0x2012, Yjx, Some("Philips Evnia mouse")),
    row!(0x25AA, 0x2010, Yjx, Some("Philips Evnia mouse")),
    row!(0x04E8, 0x7021, Yjx, Some("Armaggeddon GMK-100")),
    row!(0xA8A6, 0x3353, Yjx, Some("Firewing K81")),
    row!(0xA8A8, 0x3355, Yjx, None),
    row!(0xA8A4, 0x2266, Yjx, Some("AJAZZ wireless mouse")),
    row!(0x1209, 0x3A88, Yjx, Some("EXX 8K mouse")),
    row!(0x1209, 0x5A87, Yjx, Some("EWEADN 8K mouse")),
    row!(0x320F, 0x706E, EvisionMouse, Some("HECATE G3M PRO")),
    row!(0x320F, 0x706B, EvisionMouse, Some("HECATE G3M PRO")),
    row!(0x320F, 0x7065, EvisionMouse, Some("HECATE G3M PRO")),
    row!(0x320F, 0x7063, EvisionMouse, Some("HECATE G4M PRO")),
    row!(0x320F, 0x7067, EvisionMouse, Some("HECATE G4K")),
    row!(0x35BB, 0xD00B, EvisionMouse, Some("HECATE G5M Pro")),
    row!(0x35BB, 0xD00F, EvisionMouse, Some("HECATE RX01")),
    row!(0x320F, 0x225B, EvisionMouse, Some("Delux wireless mouse")),
    row!(0x320F, 0x228A, EvisionMouse, Some("Delux M700 PRO+")),
    row!(0x320F, 0x2260, EvisionMouse, Some("Delux wireless mouse")),
    row!(0x320F, 0x2284, EvisionMouse, Some("L8 Max")),
    row!(0x320F, 0x225F, EvisionMouse, Some("L8 Max")),
    row!(0x320F, 0x2261, EvisionMouse, None),
    row!(0x320F, 0x227C, EvisionMouse, None),
    row!(0x320F, 0x222F, EvisionMouse, None),
    row!(0x320F, 0x2298, EvisionMouse, Some("Kondor SG7")),
    row!(0x320F, 0x22B5, EvisionMouse, Some("CB Umbra")),
    row!(0x320F, 0x22AF, EvisionMouse, Some("F18 wireless mouse")),
    row!(0x320F, 0x2275, EvisionMouse, Some("AJAZZ AJ199 PRO")),
    row!(0x17EF, 0x6197, EvisionMouse, Some("Lenovo Legion M410")),
    row!(0x17EF, 0x6198, EvisionMouse, Some("Lenovo Legion M410")),
    row!(0x17EF, 0x627F, EvisionMouse, Some("Lenovo Legion M220")),
    row!(0x3879, 0x1110, EvisionMouse, Some("WALLHACK M-001")),
    row!(0x258A, 0x009A, Sinowealth, Some("Lenovo Legion M500")),
    row!(0x1A2C, 0xA047, Semico, None),
    row!(0x1A2C, 0x8FF0, Semico, None),
    row!(0x35AB, 0x0004, DriverCore, Some("Higround wireless mouse")),
    row!(0x35AB, 0x0005, DriverCore, Some("Higround wireless mouse")),
    row!(0x3842, 0x2402, DriverCore, Some("EVGA X20")),
    // Third batch, untested on hardware.
    row!(0x17EF, 0x617E, Sinowealth, Some("Lenovo Legion M5")),
    row!(0x17EF, 0x618B, Sinowealth, Some("Lenovo Legion M5 Pro")),
    row!(0x17EF, 0x6166, Sinowealth, Some("Lenovo Legion M7")),
    row!(0x0D8C, 0x0343, Blk, Some("MCHOSE V9 PRO")),
    row!(0x0D8C, 0x05C7, Blk, Some("MCHOSE G9 PRO")),
    row!(0x38EE, 0x0024, EvisionMouse, Some("Akko wireless mouse")),
    row!(0x320F, 0x22BA, EvisionMouse, Some("AULA X9 Pro")),
    row!(0x320F, 0x22B6, EvisionMouse, Some("AULA X9 Ultra")),
    row!(0x36A7, 0xA887, EvisionMouse, Some("WLMouse wireless mouse")),
    row!(0x38EE, 0x000D, EvisionMouse, Some("Akko wireless mouse")),
    row!(0x3662, 0x0002, EvisionMouse, Some("Wireless gaming mouse")),
    // C-Media Audio Center polls 55 65 01 on report-55 dongles (issue #867).
    // Owner probes got no reply from 39A5:3D21 and 10D6:4801/4802.
    row!(0x0D8C, 0x033B, Blk, Some("Lunacy Louder")),
    row!(0x0D8C, 0x0331, Blk, Some("XIBERIA S21GS PRO")),
    row!(0x0D8C, 0x0347, Blk, Some("XIBERIA K03S Wireless 7.1")),
    row!(0x0D8C, 0x0379, Blk, Some("Graphite 2 Pro")),
    row!(0x2B0D, 0x0168, Blk, Some("Lomz Clear W")),
    row!(0x3299, 0x2725, Blk, Some("Crave Pro Wireless")),
    row!(0x1B1C, 0x2A13, Blk, Some("Corsair HS35 v3 Wireless")),
    row!(0x10D6, 0x0019, Blk, Some("VXE V1")),
    row!(0x38A6, 0x0020, Blk, Some("AULA A8")),
    row!(0x38A6, 0x0002, Blk, Some("AULA A7")),
    // XIBERIA / crociris: the vendor ID's three documented queries.
    row!(0x36F9, 0xF016, Xiberia, Some("XIBERIA K03S")),
    row!(0x36F9, 0xF001, Xiberia, Some("XIBERIA T10 Wireless")),
    row!(0x36F9, 0xF002, Xiberia, Some("XIBERIA K06S Wireless")),
    row!(0x36F9, 0xF008, Xiberia, Some("crociris T7")),
    row!(0x36F9, 0xF009, Xiberia, Some("crociris T7 GT")),
    row!(0x36F9, 0xF027, Xiberia, Some("XIBERIA K03S V2 PRO")),
    row!(0x36F9, 0xC004, Xiberia, Some("XIBERIA DM01 MAX")),
    row!(0x36F9, 0xC006, Xiberia, Some("XIBERIA WG600S")),
    row!(0x36F9, 0xC007, Xiberia, Some("XIBERIA WG800")),
    row!(0x36F9, 0xC009, Xiberia, Some("XIBERIA K03S")),
    row!(0x36F9, 0xC010, Xiberia, Some("XIBERIA K03S")),
    row!(0x36F9, 0xD009, Xiberia, Some("XIBERIA WG550")),
    // HECATE G5 Max collection; owner probes of A009/A209 got no answer.
    row!(0x35BB, 0xA008, Hecate, Some("HECATE G5 Wireless")),
    row!(0x35BB, 0xA226, Hecate, Some("HECATE G3 Max Wireless")),
    row!(0x35BB, 0xA22B, Hecate, Some("HECATE G3 Max")),
    row!(0x35BB, 0xA22D, Hecate, Some("HECATE G4 Max")),
    row!(0x35BB, 0xA239, Hecate, Some("HECATE G2 Max Wireless")),
    row!(0x35BB, 0xA213, Hecate, Some("HECATE AIR 3")),
    row!(0x35BB, 0xA217, Hecate, Some("HECATE GX03 Ultra")),
    row!(0x35BB, 0xA220, Hecate, Some("HECATE G3 Wireless")),
    row!(0x35BB, 0xA221, Hecate, Some("HECATE GX05 Master")),
    row!(0x35BB, 0xA228, Hecate, Some("HECATE G5 Max")),
    row!(0x35BB, 0xA250, Hecate, Some("HECATE SX50")),
    // NearLink mice.
    row!(0x369B, 0x0014, NearLink, Some("L8 Max 8K")),
    row!(0x369B, 0x0023, NearLink, Some("Thunderobot ML903")),
    row!(0x369B, 0x0044, NearLink, Some("L8 Max")),
    row!(0x369B, 0x0144, NearLink, Some("L8 Max")),
    row!(0x369B, 0x00B3, NearLink, Some("Metapanda P1")),
    row!(0x369B, 0x0184, NearLink, Some("IQUNIX Q101 MS")),
    row!(0x369B, 0x0304, NearLink, Some("BlackShark mouse")),
    row!(0x363C, 0xED00, NearLink, Some("AJAZZ wireless mouse")),
    row!(0x363C, 0xFF93, NearLink, Some("G04 Air")),
    row!(0x363C, 0xFF99, NearLink, Some("G03 Pro 8K")),
    row!(0x363C, 0xFF9B, NearLink, Some("G04 Pro 8K")),
    row!(0x363C, 0xFF9D, NearLink, Some("G04 Ultra 8K")),
    row!(0x363C, 0xFF9F, NearLink, Some("G03 Ultra 8K")),
    row!(0x24AE, 0x186A, NearLink, Some("Rapoo NearLink mouse")),
    row!(0x12D1, 0x10D8, NearLink, Some("HUAWEI Mouse CD26-R")),
    row!(0x3973, 0x0213, NearLink, Some("X7s Pro Max")),
    row!(0xA8A9, 0x2222, NearLink, Some("AJAZZ wireless mouse")),
    row!(0x046A, 0x01D3, NearLink, Some("CHERRY M50 Wireless")),
    // Single IDs with the exact collection of a family above.
    row!(0x3770, 0x0300, Compx, Some("Hitscan 8K mouse")),
    row!(0x373B, 0x129E, Bitmouse, Some("ATK ZERO+")),
    row!(0x046A, 0x0133, Holtek, Some("CHERRY MW 5500")),
    row!(0x0DB0, 0xE52E, Launcher, Some("MSI VERSA WIRELESS MLG")),
    row!(0x145F, 0x0320, Sinowealth, Some("Trust REDEX V2")),
    row!(0x12D1, 0x10D1, EvisionMouse, Some("HUAWEI Mouse CD26 SE")),
    row!(0x38EE, 0x0028, EvisionMouse, Some("Akko 8K wireless mouse")),
    row!(0x0DB0, 0xCBE2, SemicoMouse, Some("MSI VERSA 300 WIRELESS")),
    row!(0x17EF, 0x61E7, SemicoMouse, Some("Lenovo MK9 Pro")),
];

const SLOW_INTERVAL_MS: u64 = 10 * 60 * 1000;
const FIRST_TRIES: u32 = 5;

fn is_keyboard(family: Family) -> bool {
    matches!(family, Family::Evision | Family::Iqunix | Family::Semico)
}

fn matches_collection(family: Family, c: &HidColl) -> bool {
    let at = |page, usage| c.page == page && c.usage == usage;
    match family {
        Family::Compx => at(0xFF02, 0x0002) && c.in_len == 17 && c.out_len == 17,
        Family::Bitmouse => at(0xFF05, 0x0001) && c.in_len == 64 && c.out_len == 64,
        Family::Holtek => {
            at(0xFF10, 0x0001) && c.in_len == 65 && c.out_len == 65 && c.feat_len == 9
        }
        Family::DriverCore => {
            at(0xFFFF, 0x0000) && c.in_len == 0 && c.out_len == 0 && c.feat_len == 65
        }
        Family::Launcher => at(0xFF0A, 0x0001) && c.in_len == 65 && c.out_len == 65,
        Family::Icarus => at(0xFFB2, 0x0001) && c.in_len == 64 && c.out_len == 64,
        Family::Raigor => at(0xFFB5, 0x0001) && c.in_len == 8 && c.out_len == 8,
        Family::Telink => {
            at(0x008C, 0x0001) && c.in_len == 33 && c.out_len == 33 && c.feat_len == 1001
        }
        Family::Sinowealth => {
            c.iface == 1
                && at(0xFF00, 0x0001)
                && c.feat_len == 8
                && c.in_len == 0
                && c.out_len == 0
        }
        Family::Feature09 => {
            c.iface == 1
                && at(0xFF02, 0x0002)
                && c.feat_len == 520
                && c.in_len == 8
                && c.out_len == 0
        }
        Family::SemicoMouse | Family::Semico => {
            c.iface == 0 && at(0xFF02, 0x0002) && c.in_len == 65 && c.out_len == 65
        }
        Family::Xiberia | Family::Blk => {
            at(0xFF90, 0x0001) && c.in_len == 64 && c.out_len == 64
        }
        Family::NearLink => {
            at(0xFFA0, 0x0002) && c.in_len == 64 && (c.out_len == 64 || c.out_len == 256)
        }
        Family::Hecate => at(0xFF02, 0x0002) && c.in_len == 64 && c.out_len == 64,
        Family::Yjx => at(0xFF01, 0x0010) && c.in_len == 65 && c.out_len == 65,
        Family::EvisionMouse | Family::Evision | Family::Iqunix => {
            at(0xFF1C, 0x0092) && c.in_len == 64 && c.out_len == 64
        }
    }
}

fn read_compx(dev: &HidDev, status: &mut DeviceStatus) -> bool {
    let mut answered = false;
    if let Some(reply) = kysona::kysona_query(dev, 0x03) {
        if let Some(&online) = reply.get(6) {
            answered = true;
            status.connected = online != 0;
        }
    }
    if !answered || status.connected {
        if let Some(reply) = kysona::kysona_query(dev, 0x04) {
            if let (Some(&level), Some(&charging), Some(&high), Some(&low)) =
                (reply.get(6), reply.get(7), reply.get(8), reply.get(9))
            {
                status.connected = true;
                if level <= 100 {
                    status.percent = Some(level);
                }
                status.charging = charging != 0;
                status.millivolts = u16::from_be_bytes([high, low]);
                return true;
            }
        }
        if answered && status.connected {
            // Receiver online, mouse did not answer: retain its last value.
            status.asleep = true;
        }
    }
    answered
}

fn read_iqunix(dev: &HidDev, status: &mut DeviceStatus) -> bool {
    ask_hid(dev, &[0x04, 0x00, 0x00, 0x1A], 1000, true, |reply| {
        if reply.len() < 10
            || reply.get(0) != Some(&0x04)
            || reply.get(3) != Some(&0x1A)
            || reply.get(5) != Some(&0)
            || reply.get(6) != Some(&0)
        {
            return false;
        }
        let Some(&level) = reply.get(8) else {
            return false;
        };
        if level > 100 {
            return false;
        }
        status.percent = Some(level);
        true
    })
}

static EVISION_MOUSE_ID: Mutex<u16> = Mutex::new(0);

fn read_evision_mouse(dev: &HidDev, status: &mut DeviceStatus) -> bool {
    // Redragon M999 software uses command 1A with byte 4 set to 02.
    let id = {
        let mut next = EVISION_MOUSE_ID.lock().unwrap_or_else(|p| p.into_inner());
        *next = if *next == u16::MAX { 1 } else { *next + 1 };
        *next
    };
    let [lo, hi] = id.to_le_bytes();
    ask_hid(dev, &[0x04, lo, hi, 0x1A, 0x02], 1000, true, |reply| {
        if reply.len() < 10
            || reply.get(0) != Some(&0x04)
            || reply.get(1) != Some(&lo)
            || reply.get(2) != Some(&hi)
            || reply.get(3) != Some(&0x1A)
            || reply.get(5) != Some(&0)
            || reply.get(6) != Some(&0)
        {
            return false;
        }
        let (Some(&level), Some(&charge)) = (reply.get(8), reply.get(9)) else {
            return false;
        };
        if !(1..=100).contains(&level) || charge > 2 {
            return false;
        }
        status.percent = Some(level);
        status.charging = charge != 0;
        true
    })
}

fn read_hecate(dev: &HidDev, status: &mut DeviceStatus) -> bool {
    // G5 Max: D0 on receivers, E0 on cables. Check the descriptor first.
    for (report, kind) in [(0xD0, 0x0A), (0xE0, 0x07)] {
        if !dev.has_input_output_report(report) {
            continue;
        }
        if ask_hid(dev, &[report, 0x35, 0xBB, 0x01], 600, true, |reply| {
            if reply.len() < 8
                || reply.get(0) != Some(&report)
                || reply.get(1) != Some(&0x35)
                || reply.get(2) != Some(&0xBB)
                || reply.get(3) != Some(&kind)
                || reply.get(4) != Some(&0)
                || reply.get(5) != Some(&1)
            {
                return false;
            }
            let (Some(&level), Some(&charge)) = (reply.get(6), reply.get(7)) else {
                return false;
            };
            if !(1..=100).contains(&level) {
                return false;
            }
            status.percent = Some(level);
            status.charging = charge != 0;
            true
        }) {
            return true;
        }
    }
    false
}

fn read_blk(coll: &HidColl, status: &mut DeviceStatus) -> bool {
    let reading = mchose_v9pro::blk_query(coll);
    status.percent = reading.percent;
    status.charging = reading.charging;
    status.full = reading.full;
    reading.answered && !reading.off && reading.percent.is_some()
}

fn read_feature09(dev: &HidDev, status: &mut DeviceStatus) -> bool {
    let request = [0x09, 0x0C, 0x09, 0x01, 0x01, 0x00, 0x01, 0x00];
    if !dev.set_feature(&request) {
        return false;
    }
    for _ in 0..3 {
        sleep_ms(60); // The app reads 20 to 60 ms after asking.
        let Some(reply) = dev.get_feature(0x09) else {
            continue;
        };
        if reply.len() < 9 || !reply.starts_with(&request) {
            continue;
        }
        let Some(&level) = reply.get(8) else {
            continue;
        };
        // Zero can be the padded request read back, so it is not a level.
        if !(1..=100).contains(&level) {
            continue;
        }
        status.percent = Some(level);
        return true;
    }
    false
}

fn read_battery(family: Family, coll: &HidColl, status: &mut DeviceStatus) -> bool {
    match family {
        Family::Compx => HidDev::open(coll).is_some_and(|dev| read_compx(&dev, status)),
        Family::Holtek => HidDev::open(coll)
            .is_some_and(|dev| atk_bitmouse::holtek_query_battery(&dev, status)),
        Family::Evision => HidDev::open(coll)
            .is_some_and(|dev| endorfy::evision_read_battery(&dev, status)),
        Family::Iqunix => HidDev::open(coll).is_some_and(|dev| read_iqunix(&dev, status)),
        Family::EvisionMouse => HidDev::open(coll)
            .is_some_and(|dev| read_evision_mouse(&dev, status)),
        Family::SemicoMouse | Family::Semico => {
            HidDev::open(coll).is_some_and(|dev| semico::semico_query(&dev, status))
        }
        Family::Sinowealth => HidDev::open_feature_only(coll)
            .is_some_and(|dev| sinowealth_receiver::sinowealth_query(&dev, status)),
        Family::Feature09 => HidDev::open_feature_only(coll)
            .is_some_and(|dev| read_feature09(&dev, status)),
        Family::Telink => machenike::telink_status_read(coll, coll.vid, status),
        Family::Bitmouse => {
            let Some(dev) = HidDev::open(coll) else {
                return false;
            };
            let Some(level) = atk_bitmouse::bitmouse_query(&dev, 0x07) else {
                return false;
            };
            if !(1..=100).contains(&level) {
                return false;
            }
            status.percent = Some(level);
            status.charging = atk_bitmouse::bitmouse_query(&dev, 0x0F) == Some(1);
            true
        }
        Family::DriverCore => {
            let Some(dev) = HidDev::open_feature_only(coll) else {
                return false;
            };
            let Some((level, charging)) = lamzu::driver_core_read(&dev) else {
                return false;
            };
            status.connected = level > 0; // Zero means a dongle without its mouse.
            if status.connected {
                status.percent = Some(level);
                status.charging = charging;
            }
            true
        }
        Family::Launcher => {
            let Some(level) = darmoshark::darmoshark_nrf_query(coll) else {
                return false;
            };
            status.percent = Some(level);
            true
        }
        Family::Blk => read_blk(coll, status),
        Family::Xiberia => {
            if let Some((level, charging)) = headset_chips::xiberia_query_battery(coll) {
                status.percent = Some(level);
                status.charging = charging;
                true
            } else {
                read_blk(coll, status)
            }
        }
        Family::Hecate => HidDev::open(coll).is_some_and(|dev| read_hecate(&dev, status)),
        Family::NearLink => {
            let Some(level) = ml903_nearlink::nearlink_query_battery(coll) else {
                return false;
            };
            status.percent = Some(level);
            true
        }
        Family::Yjx => {
            let Some((level, charging)) = mchose_g3::mchose_g3_query(coll) else {
                return false;
            };
            status.percent = Some(level);
            status.charging = charging;
            true
        }
        Family::Icarus => {
            let Some(level) = pressplay_icarus::icarus_query_battery(coll) else {
                return false;
            };
            status.percent = Some(level);
            true
        }
        Family::Raigor => {
            let Some(dev) = HidDev::open(coll) else {
                return false;
            };
            let Some(level) = raigor::raigor_query_battery(&dev) else {
                return false;
            };
            // An all-zero status page means nothing heard from the mouse yet.
            if level < 1 {
                return false;
            }
            status.percent = Some(level);
            true
        }
    }
}

fn name(known: Known, coll: &HidColl) -> String {
    if let Some(fixed) = known.name {
        return fixed.to_owned();
    }
    let product = hid::hid_product(coll);
    if !product.is_empty() {
        product
    } else if is_keyboard(known.family) {
        "Wireless keyboard".to_owned()
    } else {
        "Wireless mouse".to_owned()
    }
}

#[derive(Default)]
struct Pace {
    next_ask: u64,
    misses: u32,
    answered: bool,
    last: Option<DeviceStatus>,
}

static PACES: OnceLock<Mutex<HashMap<(u16, u16), Pace>>> = OnceLock::new();

pub fn poll_known_receivers(ctx: &mut PollContext) {
    let mutex = PACES.get_or_init(|| Mutex::new(HashMap::new()));
    let mut paces = mutex.lock().unwrap_or_else(|p| p.into_inner());

    for &known in KNOWN {
        let id = (known.vid, known.pid);
        if ctx.is_claimed(known.vid, known.pid) {
            continue;
        }
        let colls: Vec<HidColl> = ctx
            .find(known.vid, known.pid, |c| matches_collection(known.family, c))
            .into_iter()
            .cloned()
            .collect();
        if colls.is_empty() {
            // A reconnected receiver is asked immediately.
            paces.remove(&id);
            continue;
        }

        let pace = paces.entry(id).or_default();
        let now = tick_ms();
        if now < pace.next_ask {
            if pace.answered {
                if let Some(last) = &pace.last {
                    ctx.add(last.clone(), known.vid, known.pid);
                }
            }
            continue;
        }

        let mut accepted = None;
        for coll in &colls {
            let mut status = DeviceStatus::new("", "", "", DeviceKind::Other);
            status.connected = true;
            if !read_battery(known.family, coll, &mut status) {
                continue;
            }
            status.name = name(known, coll);
            accepted = Some(status);
            break;
        }

        let slow = is_keyboard(known.family);
        let Some(mut status) = accepted else {
            pace.misses = pace.misses.saturating_add(1);
            if (pace.answered && slow) || (!pace.answered && pace.misses >= FIRST_TRIES) {
                pace.next_ask = now.saturating_add(SLOW_INTERVAL_MS);
            }
            if pace.answered && slow {
                if let Some(last) = &pace.last {
                    // Sleeping keyboard: keep its last level until the next ask.
                    ctx.add(last.clone(), known.vid, known.pid);
                }
            }
            continue;
        };

        pace.misses = 0;
        pace.answered = true;
        if !status.connected {
            // Receiver answered for an off mouse; the tray keeps its last level.
            ctx.claim(known.vid, known.pid);
            continue;
        }

        status.key = format!("known:{}:{}", hex4(known.vid), hex4(known.pid));
        status.kind = if slow {
            DeviceKind::Keyboard
        } else {
            DeviceKind::Mouse
        };
        if matches!(known.family, Family::Blk | Family::Xiberia | Family::Hecate) {
            status.kind = DeviceKind::Headset;
        }
        if known.family == Family::Raigor
            && hid::kind_from_collections(&ctx.colls, known.vid, known.pid)
                == DeviceKind::Keyboard
        {
            // These dongles are sold with keyboards as well.
            status.kind = DeviceKind::Keyboard;
        }
        status.via = if known.cable {
            "USB cable".to_owned()
        } else {
            "2.4 GHz receiver".to_owned()
        };
        status.grace_sec = 1800;
        if slow {
            pace.next_ask = now.saturating_add(SLOW_INTERVAL_MS);
            pace.last = Some(status.clone());
        }
        ctx.add(status, known.vid, known.pid);
    }
}
