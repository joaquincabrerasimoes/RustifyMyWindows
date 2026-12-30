//! `battery-monitor.log` in the plugin's data folder: what each reading did. Everything but the details goes to
//! Rusty Explorer's log too. Never names, serial numbers or addresses of devices: people send these files.
use crate::rpc::Host;
use std::fs::OpenOptions;
use std::io::Write;
use std::path::Path;

pub const FILE: &str = "battery-monitor.log";
/// Then it becomes `battery-monitor.old.log`.
const MAX: u64 = 1 << 20;

#[link(name = "kernel32", kind = "raw-dylib")]
extern "system" {
    fn GetLocalTime(t: *mut [u16; 8]);
}
#[link(name = "ntdll", kind = "raw-dylib")]
extern "system" {
    fn RtlGetNtVersionNumbers(major: *mut u32, minor: *mut u32, build: *mut u32);
}

pub fn windows() -> String {
    let (mut a, mut b, mut c) = (0, 0, 0);
    unsafe { RtlGetNtVersionNumbers(&mut a, &mut b, &mut c) };
    format!("Windows {a}.{b} build {}", c & 0xFFFF)
}
/// `level`: error, warn, info, or debug, which stays in the plugin's file.
pub fn write(host: &Host, dir: &Path, level: &str, text: &str) {
    if level != "debug" {
        host.log(level, text);
    }
    let file = dir.join(FILE);
    if std::fs::metadata(&file).is_ok_and(|m| m.len() > MAX) {
        let _ = std::fs::rename(&file, file.with_extension("old.log"));
    }
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(&file) {
        let mut t = [0u16; 8];
        unsafe { GetLocalTime(&mut t) };
        let line = format!("{:04}-{:02}-{:02} {:02}:{:02}:{:02}.{:03} {:5} {text}\r\n", t[0], t[1], t[3], t[4], t[5], t[6], t[7], level.to_uppercase());
        let _ = f.write_all(line.as_bytes());
    }
}
