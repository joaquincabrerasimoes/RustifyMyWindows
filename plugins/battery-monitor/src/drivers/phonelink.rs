// Microsoft Phone Link stores a localized Adaptive Card in its package folder.
// The card is an undocumented format. Read only the card layout, bound parsing,
// and reject malformed or ambiguous battery readings.

use crate::devices::PollContext;
use crate::model::{DeviceKind, DeviceStatus};
use std::collections::BTreeMap;
use std::iter;
use std::ptr;

const MAX_PATH: usize = 260;
const MAX_CARD_BYTES: i64 = 4 * 1024 * 1024;
const STALE_SEC: u64 = 3 * 60 * 60;

const GENERIC_READ: u32 = 0x8000_0000;
const FILE_SHARE_READ: u32 = 0x0000_0001;
const FILE_SHARE_WRITE: u32 = 0x0000_0002;
const FILE_SHARE_DELETE: u32 = 0x0000_0004;
const OPEN_EXISTING: u32 = 3;
const FILE_ATTRIBUTE_NORMAL: u32 = 0x0000_0080;

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct FileTime {
    low: u32,
    high: u32,
}

impl FileTime {
    fn ticks(self) -> u64 {
        (u64::from(self.high) << 32) | u64::from(self.low)
    }
}

#[link(name = "kernel32", kind = "raw-dylib")]
extern "system" {
    fn GetEnvironmentVariableW(name: *const u16, buffer: *mut u16, size: u32) -> u32;
    fn CreateFileW(
        name: *const u16,
        access: u32,
        share: u32,
        security: *const core::ffi::c_void,
        creation: u32,
        flags: u32,
        template: isize,
    ) -> isize;
    fn GetFileSizeEx(file: isize, size: *mut i64) -> i32;
    fn GetFileTime(
        file: isize,
        created: *mut FileTime,
        accessed: *mut FileTime,
        written: *mut FileTime,
    ) -> i32;
    fn ReadFile(
        file: isize,
        buffer: *mut core::ffi::c_void,
        bytes: u32,
        read: *mut u32,
        overlapped: *mut core::ffi::c_void,
    ) -> i32;
    fn CloseHandle(handle: isize) -> i32;
    fn GetSystemTimeAsFileTime(time: *mut FileTime);
    fn MultiByteToWideChar(
        code_page: u32,
        flags: u32,
        input: *const u8,
        input_len: i32,
        output: *mut u16,
        output_len: i32,
    ) -> i32;
}

fn wide_z(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(iter::once(0)).collect()
}

fn read_card(path: &[u16]) -> Option<(Vec<u16>, FileTime)> {
    let handle = unsafe {
        CreateFileW(
            path.as_ptr(),
            GENERIC_READ,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            ptr::null(),
            OPEN_EXISTING,
            FILE_ATTRIBUTE_NORMAL,
            0,
        )
    };
    if handle == -1 {
        return None;
    }

    let result = (|| {
        let mut size = 0i64;
        let mut written = FileTime::default();
        if unsafe { GetFileSizeEx(handle, &mut size) } == 0
            || size <= 0
            || size >= MAX_CARD_BYTES
            || unsafe { GetFileTime(handle, ptr::null_mut(), ptr::null_mut(), &mut written) } == 0
        {
            return None;
        }

        let mut bytes = vec![0u8; size as usize];
        let mut got = 0u32;
        if unsafe {
            ReadFile(
                handle,
                bytes.as_mut_ptr().cast(),
                size as u32,
                &mut got,
                ptr::null_mut(),
            )
        } == 0
            || got != size as u32
        {
            return None;
        }

        // Match MultiByteToWideChar(CP_UTF8, 0), including its replacement
        // behavior for malformed UTF-8.
        let count =
            unsafe { MultiByteToWideChar(65001, 0, bytes.as_ptr(), size as i32, ptr::null_mut(), 0) };
        if count <= 0 {
            return None;
        }
        let mut wide = vec![0u16; count as usize];
        if unsafe {
            MultiByteToWideChar(65001, 0, bytes.as_ptr(), size as i32, wide.as_mut_ptr(), count)
        } != count
        {
            return None;
        }
        Some((wide, written))
    })();

    unsafe {
        CloseHandle(handle);
    }
    result
}

#[derive(Default)]
struct Value {
    kind: u16,
    text: Vec<u16>,
    object: BTreeMap<Vec<u16>, Value>,
    array: Vec<Value>,
}

struct Parser<'a> {
    input: &'a [u16],
    at: usize,
    nodes: usize,
}

impl<'a> Parser<'a> {
    fn space(&mut self) {
        while matches!(self.input.get(self.at).copied(), Some(32 | 13 | 10 | 9)) {
            self.at += 1;
        }
    }

    fn take(&mut self, expected: u16) -> bool {
        self.space();
        if self.input.get(self.at) == Some(&expected) {
            self.at += 1;
            true
        } else {
            false
        }
    }

    fn string(&mut self) -> Option<Vec<u16>> {
        if !self.take(b'"' as u16) {
            return None;
        }
        let mut out = Vec::new();
        while let Some(&c) = self.input.get(self.at) {
            self.at += 1;
            if c == b'"' as u16 {
                return Some(out);
            }
            if c < 32 {
                return None;
            }
            if c != b'\\' as u16 {
                out.push(c);
                continue;
            }
            let escaped = *self.input.get(self.at)?;
            self.at += 1;
            if escaped == b'u' as u16 {
                let mut value = 0u16;
                for _ in 0..4 {
                    let digit = *self.input.get(self.at)?;
                    self.at += 1;
                    let nibble = match digit {
                        48..=57 => digit - 48,
                        97..=102 => digit - 97 + 10,
                        65..=70 => digit - 65 + 10,
                        _ => return None,
                    };
                    value = value * 16 + nibble;
                }
                out.push(value);
            } else {
                out.push(match escaped {
                    34 | 47 | 92 => escaped,
                    110 => 10,
                    116 => 9,
                    114 => 13,
                    98 => 8,
                    102 => 12,
                    _ => return None,
                });
            }
        }
        None
    }

    fn read(&mut self, depth: usize) -> Option<Value> {
        self.space();
        self.nodes += 1;
        if depth > 64 || self.nodes > 20_000 {
            return None;
        }
        let kind = *self.input.get(self.at)?;
        let mut value = Value {
            kind,
            ..Value::default()
        };

        if kind == b'"' as u16 {
            value.text = self.string()?;
            return Some(value);
        }
        if kind == b'{' as u16 {
            self.at += 1;
            if self.take(b'}' as u16) {
                return Some(value);
            }
            loop {
                let key = self.string()?;
                if !self.take(b':' as u16) {
                    return None;
                }
                let child = self.read(depth + 1)?;
                if value.object.insert(key, child).is_some() {
                    return None;
                }
                if self.take(b'}' as u16) {
                    return Some(value);
                }
                if !self.take(b',' as u16) {
                    return None;
                }
            }
        }
        if kind == b'[' as u16 {
            self.at += 1;
            if self.take(b']' as u16) {
                return Some(value);
            }
            loop {
                value.array.push(self.read(depth + 1)?);
                if self.take(b']' as u16) {
                    return Some(value);
                }
                if !self.take(b',' as u16) {
                    return None;
                }
            }
        }

        for literal in ["true", "false", "null"] {
            let units: Vec<u16> = literal.encode_utf16().collect();
            if self.input.get(self.at..self.at + units.len()) == Some(units.as_slice()) {
                self.at += units.len();
                return Some(value);
            }
        }

        if self.input.get(self.at) == Some(&(b'-' as u16)) {
            self.at += 1;
        }
        match self.input.get(self.at) {
            Some(&48) => self.at += 1,
            Some(&digit) if (49..=57).contains(&digit) => {
                self.at += 1;
                while matches!(self.input.get(self.at).copied(), Some(48..=57)) {
                    self.at += 1;
                }
            }
            _ => return None,
        }
        if self.input.get(self.at) == Some(&(b'.' as u16)) {
            self.at += 1;
            let start = self.at;
            while matches!(self.input.get(self.at).copied(), Some(48..=57)) {
                self.at += 1;
            }
            if self.at == start {
                return None;
            }
        }
        if matches!(self.input.get(self.at).copied(), Some(69 | 101)) {
            self.at += 1;
            if matches!(self.input.get(self.at).copied(), Some(43 | 45)) {
                self.at += 1;
            }
            let start = self.at;
            while matches!(self.input.get(self.at).copied(), Some(48..=57)) {
                self.at += 1;
            }
            if self.at == start {
                return None;
            }
        }
        Some(value)
    }

    fn parse(input: &'a [u16]) -> Option<Value> {
        if input.len() > 4 * 1024 * 1024 {
            return None;
        }
        let mut parser = Self {
            input,
            at: 0,
            nodes: 0,
        };
        let value = parser.read(0)?;
        parser.space();
        (parser.at == input.len()).then_some(value)
    }
}

fn field<'a>(value: &'a Value, key: &str) -> Option<&'a [u16]> {
    let child = value.object.get(&key.encode_utf16().collect::<Vec<_>>())?;
    (child.kind == b'"' as u16).then_some(child.text.as_slice())
}

fn suffix_name<'a>(speak: &'a [u16], suffix: &str) -> Option<&'a [u16]> {
    let ending: Vec<u16> = suffix.encode_utf16().collect();
    if speak.len() > ending.len() && speak.ends_with(&ending) {
        Some(&speak[..speak.len() - ending.len()])
    } else {
        None
    }
}

fn tooltip_battery(tooltip: &[u16]) -> Option<(u8, bool)> {
    let english: Vec<u16> = "Battery ".encode_utf16().collect();
    let japanese: Vec<u16> = "バッテリー 残量 ".encode_utf16().collect();
    let (start, en) = if tooltip.starts_with(&english) {
        (english.len(), true)
    } else if tooltip.starts_with(&japanese) {
        (japanese.len(), false)
    } else {
        return None;
    };

    let mut end = start;
    while end < tooltip.len()
        && end - start < 3
        && matches!(tooltip.get(end).copied(), Some(48..=57))
    {
        end += 1;
    }
    if end == start || tooltip.get(end) != Some(&(b'%' as u16)) {
        return None;
    }
    let mut level = 0u16;
    for &digit in &tooltip[start..end] {
        level = level * 10 + digit - 48;
    }
    if level > 100 {
        return None;
    }
    let remainder = &tooltip[end + 1..];
    let remaining: Vec<u16> = " remaining".encode_utf16().collect();
    let charging: Vec<u16> = " remaining, charging".encode_utf16().collect();
    if en {
        if remainder == remaining {
            Some((level as u8, false))
        } else if remainder == charging {
            Some((level as u8, true))
        } else {
            None
        }
    } else if remainder.is_empty() {
        // Charging state is not established for Japanese cards.
        Some((level as u8, false))
    } else {
        None
    }
}

fn battery(
    value: &Value,
    japanese: bool,
    percent: &mut Option<u8>,
    charging: &mut bool,
    ambiguous: &mut bool,
) {
    if value.kind == b'[' as u16 {
        for child in &value.array {
            battery(child, japanese, percent, charging, ambiguous);
        }
        return;
    }
    if value.kind != b'{' as u16 {
        return;
    }

    if let Some(card_type) = field(value, "type") {
        let allowed = [
            "AdaptiveCard",
            "Container",
            "ColumnSet",
            "Column",
            "TextBlock",
            "Image",
        ];
        if !allowed
            .iter()
            .any(|candidate| card_type.iter().copied().eq(candidate.encode_utf16()))
        {
            return;
        }
    }

    if let Some(tooltip) = field(value, "tooltip") {
        let ja_prefix: Vec<u16> = "バッテリー 残量 ".encode_utf16().collect();
        let ja = tooltip.starts_with(&ja_prefix);
        if ja == japanese {
            if let Some((level, charge)) = tooltip_battery(tooltip) {
                let expected: Vec<u16> = format!("{level}%").encode_utf16().collect();
                if field(value, "text").is_none_or(|text| text == expected.as_slice()) {
                    if percent.is_some_and(|old| old != level || *charging != charge) {
                        *ambiguous = true;
                    }
                    *percent = Some(level);
                    *charging = charge;
                }
            }
        }
    }

    // Traverse card layout only, never actions, metadata or notification payloads.
    for key in ["body", "items", "columns"] {
        if let Some(child) = value.object.get(&key.encode_utf16().collect::<Vec<_>>()) {
            battery(child, japanese, percent, charging, ambiguous);
        }
    }
}

fn parse_reading(json: &[u16]) -> Option<(String, u8, bool)> {
    let root = Parser::parse(json)?;
    if root.kind != b'{' as u16 {
        return None;
    }
    let speak = field(&root, "speak")?;
    let japanese = " - PC に接続しました";
    let name = suffix_name(speak, " - Connected to your PC")
        .or_else(|| suffix_name(speak, japanese))?;
    let ja = suffix_name(speak, japanese).is_some();

    let mut percent = None;
    let mut charging = false;
    let mut ambiguous = false;
    battery(&root, ja, &mut percent, &mut charging, &mut ambiguous);
    if ambiguous {
        return None;
    }
    Some((String::from_utf16_lossy(name), percent?, charging))
}

pub fn poll_phone_link(ctx: &mut PollContext) {
    let mut base = [0u16; MAX_PATH];
    let variable = wide_z("LOCALAPPDATA");
    let length =
        unsafe { GetEnvironmentVariableW(variable.as_ptr(), base.as_mut_ptr(), MAX_PATH as u32) }
            as usize;
    if length == 0 || length >= MAX_PATH {
        return;
    }

    let mut path = base[..length].to_vec();
    path.extend(
        "\\Packages\\Microsoft.YourPhone_8wekyb3d8bbwe\\LocalState\\StartMenu\\StartMenuCompanion.json"
            .encode_utf16(),
    );
    path.push(0);

    let Some((json, written)) = read_card(&path) else {
        return;
    };
    let Some((name, percent, charging)) = parse_reading(&json) else {
        return;
    };

    let mut now = FileTime::default();
    unsafe {
        GetSystemTimeAsFileTime(&mut now);
    }
    let age_sec = now.ticks().saturating_sub(written.ticks()) / 10_000_000;

    let mut status = DeviceStatus::new("phonelink", &name, "Phone Link", DeviceKind::Phone);
    status.percent = Some(percent);
    status.charging = charging;
    status.asleep = age_sec > STALE_SEC;
    ctx.out.push(status);
}
