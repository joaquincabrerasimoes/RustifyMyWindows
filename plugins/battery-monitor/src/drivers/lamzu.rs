// LAMZU wireless mice on vendor IDs 373E and 37B0. Atlantis devices on
// Compx 3554 use the Kysona driver.
// Protocol from LAMZU's Aurora web driver (lamzu.net, "IsNewProtocol" models):
// SET_FEATURE report 0, 65 bytes, then GET_FEATURE report 0 after about 100 ms.
// Aurora accepts the response with or without its leading report ID.
// Model IDs from lamzu.net/Config/env-models.json. Some newer models share a
// dongle ID, so those dongles use a generic name.

use crate::devices::PollContext;
use crate::hid::HidDev;
use crate::model::{DeviceKind, DeviceStatus};
use crate::util::{hex4, sleep_ms};

fn model_name(vid: u16, pid: u16) -> Option<&'static str> {
    const MODELS: &[(u16, [u16; 3], &str)] = &[
        (0x373E, [0x001C, 0x001D, 0x001E], "LAMZU Maya X"),
        (0x373E, [0x0016, 0, 0], "LAMZU Maya X V2"),
        (0x37B0, [0x001F, 0, 0], "LAMZU Maya X V2"),
        (0x37B0, [0x0005, 0x000B, 0x000C], "LAMZU Tachi"),
        (0x37B0, [0x001C, 0x001E, 0], "LAMZU Tachi Lite"),
        (0x37B0, [0x0009, 0x000F, 0x0010], "LAMZU Inca"),
        (0x37B0, [0x0011, 0x0013, 0x0015], "LAMZU Maya"),
        (0x37B0, [0x0007, 0x000D, 0x000E], "LAMZU Paro"),
        (0x37B0, [0x0017, 0x0019, 0x001B], "LAMZU Thorn"),
        (0x37B0, [0x0021, 0x0003, 0x0023], "LAMZU Thorn V2"),
        (0x37B0, [0x0030, 0x0032, 0x0040], "LAMZU Thorn V2"),
        (0x37B0, [0x0025, 0x0027, 0], "LAMZU Atlantis OG Champion"),
        (0x37B0, [0x0028, 0x002B, 0x002A], "LAMZU Atlantis Mini"),
        (0x37B0, [0x003E, 0x003F, 0], "LAMZU Atlantis Mini"),
        (0x37B0, [0x002C, 0x0052, 0], "LAMZU Maya M"),
        (0x37B0, [0x003A, 0x003B, 0x0044], "LAMZU Maya X"),
        (0x37B0, [0x003C, 0x0050, 0], "LAMZU Maya"),
        (0x37B0, [0x0042, 0x0056, 0], "LAMZU Orcus"),
        (0x37B0, [0x0046, 0x0054, 0], "LAMZU Mini"),
    ];

    MODELS.iter().find_map(|(model_vid, pids, name)| {
        (*model_vid == vid && pids.iter().any(|&model_pid| model_pid != 0 && model_pid == pid))
            .then_some(*name)
    })
}

// Wired product IDs: the mouse itself on the USB cable.
fn is_cable(vid: u16, pid: u16) -> bool {
    if vid == 0x373E {
        return pid == 0x001C;
    }
    matches!(
        pid,
        0x0005
            | 0x0007
            | 0x0009
            | 0x0011
            | 0x0017
            | 0x001C
            | 0x001F
            | 0x0021
            | 0x0025
            | 0x0028
            | 0x002C
            | 0x0030
            | 0x0034
            | 0x0038
            | 0x003A
            | 0x003C
            | 0x003E
            | 0x0040
            | 0x0042
            | 0x0044
            | 0x0046
            | 0x0050
            | 0x0052
            | 0x0056
    )
}

pub fn driver_core_read(dev: &HidDev) -> Option<(u8, bool)> {
    let mut req = [0u8; 65];
    req[3] = 0x02;
    req[4] = 0x02;
    req[6] = 0x83;
    if !dev.set_feature(&req) {
        return None;
    }

    sleep_ms(100);
    let response = dev.get_feature(0x00)?;
    if response.len() < 10 {
        return None;
    }

    let (charging, percent) = if response.get(1) == Some(&0xA1)
        && response.get(4) == Some(&0x02)
        && response.get(6) == Some(&0x83)
    {
        (*response.get(7)?, *response.get(8)?)
    } else if response.first() == Some(&0xA1)
        && response.get(3) == Some(&0x02)
        && response.get(5) == Some(&0x83)
    {
        (*response.get(6)?, *response.get(7)?)
    } else {
        return None;
    };

    if percent > 100 {
        return None;
    }
    Some((percent, charging == 1))
}

pub fn poll_lamzu(ctx: &mut PollContext) {
    for vendor in [0x373E, 0x37B0] {
        for (vid, pid) in ctx.products(vendor) {
            let colls = ctx
                .find(vid, pid, |coll| coll.feat_len == 65)
                .into_iter()
                .cloned()
                .collect::<Vec<_>>();

            for coll in colls {
                let Some(dev) = HidDev::open_feature_only(&coll) else {
                    continue;
                };
                let Some((percent, charging)) = driver_core_read(&dev) else {
                    continue;
                };

                let cable = is_cable(vid, pid);
                let key = format!("lamzu:{}:{}", hex4(vid), hex4(pid));
                let name = model_name(vid, pid).unwrap_or("LAMZU wireless mouse");
                let via = if cable { "USB cable" } else { "2.4 GHz receiver" };
                let mut status = DeviceStatus::new(&key, name, via, DeviceKind::Mouse);
                status.connected = percent > 0 || cable;
                if percent > 0 {
                    status.percent = Some(percent);
                }
                status.charging = charging;
                ctx.add(status, vid, pid);
                break;
            }
        }
    }
}
