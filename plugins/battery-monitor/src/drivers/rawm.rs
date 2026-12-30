// RAWM mice and the SADES Dagger on Nordic receivers or USB cable.
// Protocol and product list: RAWM HUB web app (https://www.rawmtech.com/hub.html),
// hub.miracletek.net/hub/js/library.min.js, and www.miracletek.net/game/device.php.
// Verified against a Leviathan V4 on the RAWM HS Receiver (1915:2346).
// Only the device-info query and pings sent by the app on connect are used.

use std::time::{SystemTime, UNIX_EPOCH};

use crate::devices::PollContext;
use crate::hid::{HidColl, HidDev};
use crate::model::{DeviceKind, DeviceStatus};
use crate::util::{hex4, tick_ms};

const VID: u16 = 0x1915;
const NO_CHANNEL: i32 = -1;
const CMD_QUERY: u8 = 0x01;
const CMD_QUERY_RESULT: u8 = 0x02;
const CMD_NOTIFY: u8 = 0x0B;
const CMD_PING: u8 = 0x0E;
const NOTIFY_BATTERY: u8 = 0x17;
const OS_PC: u8 = 0x03;

fn is_receiver(pid: u16) -> bool {
    matches!(
        pid,
        0x232A | 0x232B | 0x2335 | 0x2336 | 0x233B | 0x233C
            | 0x2346 | 0x2347 | 0x234B
    )
}

fn is_mouse(pid: u16) -> bool {
    matches!(
        pid,
        0x2328 | 0x2329 | 0x232C | 0x232D | 0x232E | 0x232F | 0x2330
            | 0x2331 | 0x2332 | 0x2333 | 0x2334 | 0x2337 | 0x2338 | 0x2339
            | 0x233A | 0x233E | 0x233F | 0x2340 | 0x2341 | 0x2343 | 0x2344
            | 0x2348 | 0x2349 | 0x234A | 0x2352
    )
}

// The leading zero is the output report ID.
fn packet(event: &[u8], channel: i32) -> Vec<u8> {
    let mut result = vec![0];
    if channel >= 0 {
        result.push(0xC0 | ((channel as u8) & 0x3F));
    }
    result.push(0x80 | ((event.len() as u8) & 0x3F));
    result.extend_from_slice(event);
    result
}

fn query_event(unix_seconds: u64) -> Vec<u8> {
    let mut event = vec![CMD_QUERY, 0, OS_PC, 0, 0];
    event.extend_from_slice(&unix_seconds.to_le_bytes());
    event[1] = event.len() as u8;
    event
}

// The app's ping sync string collapses to one zero byte.
fn ping_event() -> [u8; 4] {
    [CMD_PING, 4, 0, 0]
}

#[derive(Default)]
struct Status {
    have_info: bool,
    json: String,
    percent: Option<u8>,
    charging: bool,
}

// Windows long is 32 bits. Match strtol's decimal prefix and saturation.
fn json_int(json: &str, key: &str) -> Option<i32> {
    let pattern = format!("\"{key}\":");
    let start = json.find(&pattern)? + pattern.len();
    let bytes = json.as_bytes();
    let mut pos = start;
    while bytes.get(pos).is_some_and(u8::is_ascii_whitespace) {
        pos += 1;
    }
    let negative = match bytes.get(pos) {
        Some(b'-') => {
            pos += 1;
            true
        }
        Some(b'+') => {
            pos += 1;
            false
        }
        _ => false,
    };
    let digit_start = pos;
    let mut value = 0_i64;
    while let Some(digit) = bytes
        .get(pos)
        .and_then(|byte| byte.is_ascii_digit().then_some(*byte - b'0'))
    {
        value = value.saturating_mul(10).saturating_add(i64::from(digit));
        pos += 1;
    }
    if pos == digit_start {
        return None;
    }
    let signed = if negative { -value } else { value };
    Some(signed.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32)
}

fn json_string(json: &str, key: &str) -> String {
    let pattern = format!("\"{key}\":\"");
    let Some(start) = json.find(&pattern).map(|p| p + pattern.len()) else {
        return String::new();
    };
    let Some(end) = json[start..].find('"').map(|p| start + p) else {
        return String::new();
    };
    json[start..end].to_owned()
}

#[derive(Default)]
struct Stream {
    buf: Vec<u8>,
    status: Status,
}

impl Stream {
    fn append(&mut self, data: &[u8]) {
        self.buf.extend_from_slice(data);
        if self.buf.len() > 8192 {
            let discard = self.buf.len() - 4096;
            self.buf.drain(..discard);
        }
        self.parse();
    }

    fn parse(&mut self) {
        let mut offset = 0;
        while offset + 6 <= self.buf.len() {
            if self.buf[offset..offset + 4] != [0xFF; 4] {
                offset += 1;
                continue;
            }
            let header = offset + 4;
            let command = self.buf[header] & 0x0F;
            let length = (usize::from(self.buf[header] & 0xF0) << 4)
                | usize::from(self.buf[header + 1]);
            if length < 2 {
                offset = header;
                continue;
            }
            if header + length > self.buf.len() {
                break;
            }
            let body = self.buf[header + 2..header + length].to_vec();
            if command == CMD_QUERY_RESULT {
                self.on_info(&body);
            } else if command == CMD_NOTIFY
                && body.len() >= 3
                && body[0] == NOTIFY_BATTERY
                && body[1] <= 100
            {
                self.status.percent = Some(body[1]);
                self.status.charging = body[2] == 1;
            }
            offset = header + length;
        }
        self.buf.drain(..offset);
    }

    fn on_info(&mut self, body: &[u8]) {
        // The C++ string stores bytes and widens each device-name byte separately.
        let text: String = body
            .iter()
            .take_while(|&&byte| byte != 0)
            .map(|&byte| char::from(byte))
            .collect();
        if !text.starts_with('{') {
            return;
        }
        self.status.have_info = true;
        self.status.json = text;
        if let Some(value @ 0..=100) = json_int(&self.status.json, "battery") {
            self.status.percent = Some(value as u8);
        }
        if let Some(value) = json_int(&self.status.json, "chr") {
            self.status.charging = value == 1;
        }
    }
}

#[derive(Default)]
struct Link {
    direct: Stream,
    channel0: Stream,
}

impl Link {
    // Input report ID zero has already been stripped by HidDev.
    fn feed(&mut self, report: &[u8]) {
        let Some(&first) = report.first() else {
            return;
        };
        let (stream, data) = if first & 0xC0 == 0xC0 {
            if first & 0x3F != 0 {
                return;
            }
            (&mut self.channel0, &report[1..])
        } else {
            (&mut self.direct, report)
        };
        let Some(&header) = data.first() else {
            return;
        };
        if header & 0xC0 != 0x80 {
            return;
        }
        let length = usize::from(header & 0x3F).min(data.len() - 1);
        stream.append(&data[1..1 + length]);
    }

    fn status(&self, channel: i32) -> &Status {
        if channel == NO_CHANNEL {
            &self.direct.status
        } else {
            &self.channel0.status
        }
    }
}

fn send(dev: &HidDev, event: &[u8], channel: i32) -> bool {
    dev.write(&packet(event, channel), 200)
}

// Read every report within this interval, without passing the absolute deadline.
fn pump(dev: &HidDev, link: &mut Link, milliseconds: u64, deadline: u64) {
    let end = tick_ms().saturating_add(milliseconds).min(deadline);
    loop {
        let left = end.saturating_sub(tick_ms());
        if left == 0 {
            return;
        }
        let Some(report) = dev.read(left.min(u64::from(u32::MAX)) as u32) else {
            return;
        };
        link.feed(&report);
    }
}

fn unix_seconds() -> u64 {
    match SystemTime::now().duration_since(UNIX_EPOCH) {
        Ok(elapsed) => elapsed.as_secs(),
        Err(early) => 0_u64.wrapping_sub(early.duration().as_secs()),
    }
}

// The device only returns data while the host keeps sending pings.
fn query(dev: &HidDev, link: &mut Link, channel: i32, deadline: u64) -> bool {
    if !send(dev, &query_event(unix_seconds()), channel) {
        return false;
    }
    while tick_ms() < deadline {
        if !send(dev, &ping_event(), channel) {
            return false;
        }
        pump(dev, link, 80, deadline);
        if link.status(channel).have_info {
            return true;
        }
    }
    false
}

pub fn poll_rawm(ctx: &mut PollContext) {
    for (vid, pid) in ctx.products(VID) {
        let receiver = is_receiver(pid);
        if !receiver && !is_mouse(pid) {
            continue;
        }
        let collections: Vec<HidColl> = ctx
            .find(vid, pid, |coll| {
                coll.page == 0xFF00
                    && coll.usage == 0x0001
                    && coll.in_len == 65
                    && coll.out_len == 65
            })
            .into_iter()
            .cloned()
            .collect();

        for coll in collections {
            let Some(dev) = HidDev::open(&coll) else {
                continue;
            };
            dev.flush();

            // One deadline covers the receiver hello and the mouse's ESB info.
            let deadline = tick_ms().saturating_add(1200);
            let mut link = Link::default();
            if !query(&dev, &mut link, NO_CHANNEL, deadline) {
                continue;
            }
            let channel = if receiver {
                // The receiver must answer before querying its mouse on ESB channel zero.
                if !query(&dev, &mut link, 0, deadline) {
                    ctx.claim(vid, pid);
                    break;
                }
                0
            } else {
                NO_CHANNEL
            };
            let info = link.status(channel);
            let Some(percent) = info.percent else {
                continue;
            };

            let mouse_pid = json_int(&info.json, "pi");
            let name_from_device = json_string(&info.json, "dn");
            let mut name = if name_from_device.is_empty() {
                "wireless mouse".to_owned()
            } else {
                name_from_device
            };
            if !name.contains("RAWM") && !name.contains("SADES") {
                name = format!("RAWM {name}");
            }

            let key_pid = match mouse_pid {
                Some(value @ 1..=65535) => value as u16,
                _ => pid,
            };
            let key = format!("rawm:{}", hex4(key_pid));
            let mut status = DeviceStatus::new(
                &key,
                &name,
                if receiver { "2.4 GHz receiver" } else { "USB cable" },
                DeviceKind::Mouse,
            );
            status.percent = Some(percent);
            status.charging = info.charging;
            // A sleeping mouse stops answering; keep its last reading dimmed.
            status.grace_sec = 1800;

            // Prefer the cable's charging state when both transports are reachable.
            if let Some(existing) = ctx.out.iter_mut().find(|item| item.key == status.key) {
                if !receiver {
                    *existing = status;
                }
                ctx.claim(vid, pid);
            } else {
                ctx.add(status, vid, pid);
            }
            break;
        }
    }
}
