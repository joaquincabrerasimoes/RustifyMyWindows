//! The devices are read in a process of its own: this exe again, with `ARG`. Windows' parts for controllers and
//! Bluetooth, and drivers of other companies, can crash or never answer, and nothing in the same process survives
//! that: no device would ever be shown. Here only the reading ends. What was being read is written in the log and left
//! out until the next start, and the rest is read again.
//!
//! They talk in lines. To it: a JSON for each reading. From it: `step <what is read now>`, `found <device>`,
//! `failed <driver>`, `info <subject>: <text>`, `detail <subject>: <text>` (trace.rs), `ble` (it listens to Bluetooth), and `done <all devices>`.
use crate::gui::crash;
use crate::json::{self, Json};
use crate::model::{BatteryBand, BatteryComponent, DeviceStatus};
use crate::store::{kind_id, kind_of};
use crate::util::hex4;
use crate::{devices, prefs, trace};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::io::{BufRead, BufReader, Write};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError};
use std::sync::Mutex;
use std::time::{Duration, Instant};

pub const ARG: &str = "--read-devices";
/// Listening to what Bluetooth devices broadcast. It goes on between two readings.
pub const BLE: &str = "ble_adverts";
/// Windows.Gaming.Input.
pub const GAMING: &str = "gaming_input";
const IDLE: &str = "idle";
/// Seconds without a word from it (counted while the PC is awake). The slowest driver needs far less.
const STUCK: u32 = 90;
/// In one reading; after that it is tried again at the time of the next one.
const MAX_FAILURES: u32 = 8;
/// Of one driver, until it is left out.
const MAX_PANICS: u32 = 3;

// ---- the process that reads --------------------------------------------------------------------

static SKIP: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());

#[link(name = "ole32", kind = "raw-dylib")]
extern "system" {
    fn CoIncrementMTAUsage(cookie: *mut isize) -> i32;
}

fn say(line: &str) {
    let mut o = std::io::stdout().lock();
    let _ = writeln!(o, "{line}").and_then(|_| o.flush());
}
/// Something is left out because it ended this process before.
pub fn skipped(what: &str) -> bool {
    SKIP.lock().unwrap_or_else(|p| p.into_inner()).contains(what)
}
/// What is about to be read. False: leave it out.
pub fn step(what: &str) -> bool {
    if skipped(what) {
        return false;
    }
    say(&format!("step {what}"));
    true
}
/// For the log, once for each new text about the same subject. Never names or addresses of devices.
pub fn info(subject: &str, text: &str) {
    say(&format!("info {subject}: {text}"));
}
/// The same for the detailed log.
pub fn detail(subject: &str, text: &str) {
    say(&format!("detail {subject}: {text}"));
}
pub fn listening() {
    say("ble");
}

/// `main` of the process that reads.
pub fn child(dir: PathBuf) {
    crash::install(dir, "Battery Monitor (reader)", env!("CARGO_PKG_VERSION"));
    // Threads that come and go use Bluetooth: without this, COM and its DLLs go with the last of them, also while
    // Windows still has something to tell.
    let mut cookie = 0;
    unsafe { CoIncrementMTAUsage(&mut cookie) };
    let (tx, jobs) = channel();
    std::thread::spawn(move || {
        for l in std::io::stdin().lock().lines().map_while(Result::ok) {
            if let Ok(j) = json::parse(&l) {
                let _ = tx.send(j);
            }
        }
        // the plugin has ended
        crate::drivers::airpods::shutdown();
        std::process::exit(0);
    });
    let mut panics: HashMap<&'static str, u32> = HashMap::new();
    while let Ok(job) = jobs.recv() {
        let texts = |k: &str| job.at(k).arr().iter().filter_map(|s| s.as_str().map(str::to_string)).collect::<Vec<_>>();
        *SKIP.lock().unwrap_or_else(|p| p.into_inner()) = {
            // (a panic doesn't end this process, but writes in crash.log each time)
            let tired = panics.iter().filter(|p| *p.1 >= MAX_PANICS).map(|p| p.0.to_string());
            texts("skip").into_iter().chain(tired).collect()
        };
        prefs::set_g435_read_during_audio(job.bool("g435"));
        trace::start(job.bool("verbose"));
        let mut failed = |name: &'static str| {
            *panics.entry(name).or_default() += 1;
            say(&format!("failed {name}"));
        };
        let list = devices::poll_all(texts("known").into_iter().collect(), &mut failed, &mut |by, s| {
            let mut j = to_json(s);
            j.set("by", by.into());
            say(&format!("found {}", j.to_string()));
        });
        step(IDLE);
        say(&format!("done {}", Json::Arr(list.iter().map(to_json).collect()).to_string()));
    }
}

fn band(b: BatteryBand) -> i64 {
    match b {
        BatteryBand::Unreported => 0,
        BatteryBand::Normal => 1,
        BatteryBand::Low => 2,
        BatteryBand::Critical => 3,
    }
}
/// What the rest of the plugin uses of a device.
fn to_json(s: &DeviceStatus) -> Json {
    let level = |p: Option<u8>| p.map_or(Json::Null, |p| (p as i64).into());
    let parts = s.batteries.iter().map(|b| Json::obj(vec![("name", b.name.as_str().into()), ("percent", level(b.percent)), ("charging", b.charging.into()), ("full", b.full.into())])).collect();
    Json::obj(vec![
        ("key", s.key.as_str().into()),
        ("name", s.name.as_str().into()),
        ("via", s.via.as_str().into()),
        ("kind", kind_id(s.kind).into()),
        ("percent", level(s.percent)),
        ("charging", s.charging.into()),
        ("full", s.full.into()),
        ("asleep", s.asleep.into()),
        ("connected", s.connected.into()),
        ("vid", (s.vid as i64).into()),
        ("pid", (s.pid as i64).into()),
        ("grace", (s.grace_sec as i64).into()),
        ("detail", s.detail.as_str().into()),
        ("level", s.level_text.as_str().into()),
        ("coarse", s.coarse.into()),
        ("note", s.note.as_str().into()),
        ("mv", (s.millivolts as i64).into()),
        ("unsupported", s.unsupported.into()),
        ("parts", Json::Arr(parts)),
        ("has_capacity", s.has_capacity.into()),
        ("design", (s.design_capacity_mwh as i64).into()),
        ("capacity", (s.full_charge_capacity_mwh as i64).into()),
        ("retry", (s.retry_after_ms as i64).into()),
        ("band", band(s.battery_band).into()),
        ("charge_known", s.charge_known.into()),
        ("raw", s.raw_report_policy.into()),
    ])
}
fn from_json(j: &Json) -> Option<DeviceStatus> {
    let text = |k: &str| j.str(k).unwrap_or("").to_string();
    let num = |k: &str| j.num(k).unwrap_or(0.0);
    let level = |j: &Json| j.num("percent").map(|p| p as u8);
    let mut s = DeviceStatus::new(j.str("key")?, j.str("name")?, &text("via"), j.str("kind").and_then(kind_of).unwrap_or_default());
    s.percent = level(j);
    (s.charging, s.full, s.asleep, s.connected) = (j.bool("charging"), j.bool("full"), j.bool("asleep"), j.bool("connected"));
    (s.vid, s.pid, s.grace_sec) = (num("vid") as u16, num("pid") as u16, num("grace") as u32);
    (s.detail, s.level_text, s.note) = (text("detail"), text("level"), text("note"));
    (s.millivolts, s.unsupported, s.coarse) = (num("mv") as u16, j.bool("unsupported"), j.bool("coarse"));
    s.batteries = j.at("parts").arr().iter().map(|b| BatteryComponent { name: b.str("name").unwrap_or("").into(), percent: level(b), charging: b.bool("charging"), full: b.bool("full") }).collect();
    (s.has_capacity, s.design_capacity_mwh, s.full_charge_capacity_mwh) = (j.bool("has_capacity"), num("design") as u32, num("capacity") as u32);
    s.retry_after_ms = num("retry") as u32;
    s.battery_band = [BatteryBand::Unreported, BatteryBand::Normal, BatteryBand::Low, BatteryBand::Critical].into_iter().find(|b| band(*b) == num("band") as i64).unwrap_or_default();
    (s.charge_known, s.raw_report_policy) = (j.bool("charge_known"), j.bool("raw"));
    Some(s)
}

// ---- the plugin's side -------------------------------------------------------------------------

struct Proc {
    child: Child,
    to: ChildStdin,
    from: Receiver<String>,
    step: String,
    ble: bool,
}
impl Drop for Proc {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
enum End {
    Done(Vec<DeviceStatus>),
    Ended,
    Stuck,
}
type Log<'a> = &'a dyn Fn(&str, &str);

pub struct Reader {
    dir: PathBuf,
    proc: Option<Proc>,
    skip: BTreeSet<String>,
    /// It ended before while it listened to Bluetooth.
    ble_ended: bool,
    /// The last text of each subject in the log.
    told: BTreeMap<String, String>,
    /// The same of the detailed log, while it is on.
    details: Option<BTreeMap<String, String>>,
    /// The devices of the last reading, as they are in the log.
    devices: BTreeMap<String, String>,
    /// A whole reading is in the log, step by step.
    detailed: bool,
}
impl Reader {
    pub fn new(dir: PathBuf) -> Reader {
        Reader { dir, proc: None, skip: BTreeSet::new(), ble_ended: false, told: BTreeMap::new(), details: None, devices: BTreeMap::new(), detailed: false }
    }
    fn start(&self) -> std::io::Result<Proc> {
        // CREATE_NO_WINDOW
        let mut child = Command::new(std::env::current_exe()?).arg(ARG).arg(&self.dir).stdin(Stdio::piped()).stdout(Stdio::piped()).creation_flags(0x0800_0000).spawn()?;
        let (Some(to), Some(out)) = (child.stdin.take(), child.stdout.take()) else { return Err(std::io::ErrorKind::BrokenPipe.into()) };
        let (tx, from) = channel();
        std::thread::spawn(move || {
            for l in BufReader::new(out).lines().map_while(Result::ok) {
                if tx.send(l).is_err() {
                    break;
                }
            }
        });
        Ok(Proc { child, to, from, step: "start".into(), ble: false })
    }
    fn tell(&mut self, log: Log, subject: &str, text: &str) {
        if self.told.get(subject).map(String::as_str) != Some(text) {
            self.told.insert(subject.into(), text.into());
            log("info", &format!("{subject}: {text}"));
        }
    }
    /// One reading. `verbose`: with what became of each device (trace.rs). `found` gets each device at once. None: it couldn't be finished.
    pub fn read(&mut self, known: &HashSet<String>, g435: bool, verbose: bool, log: Log, found: &mut dyn FnMut(DeviceStatus)) -> Option<Vec<DeviceStatus>> {
        if verbose != self.details.is_some() {
            log("info", if verbose { "the detailed log is on: every device, and what became of it. Only what changes is written again" } else { "the detailed log is off" });
            self.details = verbose.then(BTreeMap::new);
        }
        for _ in 0..MAX_FAILURES {
            if self.proc.is_none() {
                match self.start() {
                    Ok(p) => self.proc = Some(p),
                    Err(e) => {
                        log("error", &format!("the process that reads the devices couldn't be started: {e}"));
                        return None;
                    }
                }
            }
            let list = |v: Vec<&String>| Json::Arr(v.into_iter().map(|s| s.into()).collect());
            let job = Json::obj(vec![("known", list(known.iter().collect())), ("skip", list(self.skip.iter().collect())), ("g435", g435.into()), ("verbose", verbose.into())]);
            let p = self.proc.as_mut()?;
            // (when it has ended already, its lines are over too)
            let _ = writeln!(p.to, "{}", job.to_string()).and_then(|_| p.to.flush());
            match self.listen(log, found) {
                End::Done(v) => return Some(v),
                End::Ended => self.ended(false, log),
                End::Stuck => self.ended(true, log),
            }
        }
        log("error", "the devices couldn't be read: it is tried again later");
        None
    }
    fn listen(&mut self, log: Log, found: &mut dyn FnMut(DeviceStatus)) -> End {
        let mut quiet = 0;
        let mut by: BTreeMap<String, String> = BTreeMap::new();
        let start = Instant::now();
        let mut since = start;
        let mut times: Vec<(u128, String)> = vec![];
        loop {
            let Some(p) = self.proc.as_mut() else { return End::Ended };
            let line = match p.from.recv_timeout(Duration::from_secs(1)) {
                Ok(l) => l,
                Err(RecvTimeoutError::Disconnected) => return End::Ended,
                Err(RecvTimeoutError::Timeout) => {
                    quiet += 1;
                    if quiet >= STUCK {
                        return End::Stuck;
                    }
                    continue;
                }
            };
            quiet = 0;
            let (what, rest) = line.split_once(' ').unwrap_or((line.as_str(), ""));
            match what {
                "step" => {
                    let before = std::mem::replace(&mut p.step, rest.into());
                    let ms = since.elapsed().as_millis();
                    since = Instant::now();
                    if !self.detailed {
                        log("debug", &format!("{before} took {ms} ms; now {rest}"));
                    }
                    times.push((ms, before));
                }
                "ble" => p.ble = true,
                "failed" => log("warn", &format!("{rest} failed; the details are in crash.log")),
                "info" => {
                    if let Some((subject, text)) = rest.split_once(": ") {
                        self.tell(log, subject, text);
                    }
                }
                "detail" => {
                    if let (Some(d), Some((subject, text))) = (self.details.as_mut(), rest.split_once(": ")) {
                        if d.get(subject).map(String::as_str) != Some(text) {
                            d.insert(subject.into(), text.into());
                            log("debug", &format!("{subject}: {text}"));
                        }
                    }
                }
                "found" => {
                    if let Ok(j) = json::parse(rest) {
                        if let Some(s) = from_json(&j) {
                            by.insert(s.key.clone(), j.str("by").unwrap_or("").into());
                            found(s);
                        }
                    }
                }
                "done" => {
                    let list: Vec<DeviceStatus> = json::parse(rest).map(|j| j.arr().iter().filter_map(from_json).collect()).unwrap_or_default();
                    self.tell_devices(log, &list, &by);
                    times.sort_by(|a, b| b.0.cmp(&a.0));
                    let slow: Vec<String> = times.iter().take(3).map(|(ms, what)| format!("{what} {ms} ms")).collect();
                    log("debug", &format!("read in {} ms; the slowest: {}", start.elapsed().as_millis(), slow.join(", ")));
                    self.detailed = true;
                    return End::Done(list);
                }
                _ => {}
            }
        }
    }
    /// What changed since the last reading: which driver found what. No names and no keys: they can have the name of a
    /// person or an address.
    fn tell_devices(&mut self, log: Log, list: &[DeviceStatus], by: &BTreeMap<String, String>) {
        let mut now = BTreeMap::new();
        for s in list {
            let mut text = format!("{} {}:{} by {}: ", kind_id(s.kind), hex4(s.vid), hex4(s.pid), by.get(&s.key).map_or("?", String::as_str));
            text += &match s.percent {
                _ if s.unsupported => "says no level".to_string(),
                _ if s.retry_after_ms > 0 => "is asked again".to_string(),
                Some(p) => format!("{p}%"),
                None => "without a level".to_string(),
            };
            for (on, what) in [(s.coarse, ", only a rough level"), (s.charging, ", charging"), (s.full, ", full"), (s.asleep, ", asleep"), (!s.connected, ", not connected")] {
                text += if on { what } else { "" };
            }
            if self.devices.get(&s.key) != Some(&text) {
                log("info", &text);
            }
            now.insert(s.key.clone(), text);
        }
        for (key, text) in &self.devices {
            if !now.contains_key(key) {
                log("info", &format!("not there any more: {text}"));
            }
        }
        self.devices = now;
        self.tell(log, "devices found", &list.len().to_string());
    }
    /// The process is gone or doesn't answer: leave out what did it.
    fn ended(&mut self, stuck: bool, log: Log) {
        let Some(mut p) = self.proc.take() else { return };
        let step = p.step.clone();
        let why = if stuck {
            let _ = p.child.kill();
            format!("didn't answer for {STUCK} s")
        } else {
            let code = p.child.wait().ok().and_then(|s| s.code()).unwrap_or(0) as u32;
            format!("ended the process that reads (0x{code:08X}). {}", last_crash(&self.dir))
        };
        let blame = if !stuck && p.ble && self.ble_ended {
            // the second time with it: the drivers that happened to run then weren't it
            BLE
        } else if step == IDLE {
            // between two readings only these go on
            if p.ble { BLE } else { GAMING }
        } else {
            step.as_str()
        };
        self.ble_ended |= !stuck && p.ble;
        // the next one step by step again
        self.detailed = false;
        self.skip.insert(blame.to_string());
        log("error", &format!("{step} {why}. Left out until the next start: {blame}"));
    }
}
/// The line of the last crash in crash.log: what, and in which DLL.
fn last_crash(dir: &Path) -> String {
    let log = std::fs::read(dir.join("crash.log")).unwrap_or_default();
    let log = String::from_utf8_lossy(&log[log.len().saturating_sub(64 << 10)..]).into_owned();
    log.lines().rev().find(|l| l.contains(" crashed: ")).map_or("No crash was written".into(), |l| format!("Last crash: {}", l.trim()))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_device_gets_across() {
        let mut s = DeviceStatus::new("k:1", "Ratón \"x\"", "USB", crate::model::DeviceKind::Mouse);
        (s.percent, s.vid, s.battery_band, s.grace_sec) = (Some(42), 0x046D, BatteryBand::Low, 1800);
        s.batteries.push(BatteryComponent { name: "Left".into(), percent: None, charging: true, full: false });
        let t = from_json(&json::parse(&to_json(&s).to_string()).unwrap()).unwrap();
        assert_eq!(format!("{s:?}"), format!("{t:?}"));
    }
}
