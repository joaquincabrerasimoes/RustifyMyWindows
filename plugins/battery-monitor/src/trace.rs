//! The detailed log (the setting `verbose`): after each reading, every device this PC has and what became of it, with
//! the reason: which driver took it and how it answered, or why nobody did. For the PCs of others, where nothing can be
//! tried. The layer under the drivers (hid.rs) notes what they do, so a new driver is in it by itself.
//!
//! Only the ids of a product, what we sent, and the number and length of what came back. Never what a device
//! answered (it can be its serial number), nor names, addresses or paths.
use crate::devices::PollContext;
use crate::devprops::{all_present_devices, DEVPKEY_DEVICE_CLASS, DEVPKEY_DEVICE_SERVICE};
use crate::drivers::generic::hid_container;
use crate::hid::{self, HidColl};
use crate::model::DeviceStatus;
use crate::reader;
use crate::store::kind_id;
use crate::util::hex4;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

type Product = (u16, u16);

/// These look at whatever is left: that one of them looked doesn't mean that it knows the device.
const GENERIC: [&str; 4] = ["poll_generic_hid", "poll_auto_detect", "poll_hid_battery_class", "poll_headset_control"];
/// It only lists what the others left.
const LEFT: &str = "poll_unsupported";
const MOST_QUERIES: usize = 6;

/// What one driver did with one product.
#[derive(Default)]
struct Look {
    /// Windows' errors when it was opened.
    refused: BTreeSet<u32>,
    opened: bool,
    asked: u32,
    /// Windows didn't take what was sent.
    unsent: u32,
    queries: BTreeSet<String>,
    silent: u32,
    answers: u32,
    /// Report number and length.
    replies: BTreeSet<(u8, usize)>,
}
#[derive(Default)]
struct Trace {
    driver: &'static str,
    looks: BTreeMap<Product, BTreeMap<&'static str, Look>>,
    /// The first driver that found its id in its list, and the one that kept it from the others.
    matched: BTreeMap<Product, &'static str>,
    claimed: BTreeMap<Product, &'static str>,
    /// Which driver each device comes from, by its place in the list.
    by: BTreeMap<usize, &'static str>,
    notes: BTreeMap<Product, BTreeSet<&'static str>>,
}

static ON: AtomicBool = AtomicBool::new(false);
static TRACE: Mutex<Option<Trace>> = Mutex::new(None);

pub fn on() -> bool {
    ON.load(Ordering::Relaxed)
}
/// A new reading.
pub fn start(on: bool) {
    *TRACE.lock().unwrap_or_else(|p| p.into_inner()) = on.then(Trace::default);
    ON.store(on, Ordering::Relaxed);
}
fn with(f: impl FnOnce(&mut Trace)) {
    if on() {
        if let Some(t) = TRACE.lock().unwrap_or_else(|p| p.into_inner()).as_mut() {
            f(t);
        }
    }
}
fn look(c: &HidColl, f: impl FnOnce(&mut Look)) {
    with(|t| f(t.looks.entry((c.vid, c.pid)).or_default().entry(t.driver).or_default()));
}

// ---- noted while they are read -----------------------------------------------------------------

pub fn driver(name: &'static str) {
    with(|t| t.driver = name);
}
pub fn matched(vid: u16, pid: u16) {
    with(|t| _ = t.matched.entry((vid, pid)).or_insert(t.driver));
}
pub fn claimed(vid: u16, pid: u16) {
    with(|t| _ = t.claimed.entry((vid, pid)).or_insert(t.driver));
}
pub fn found(at: usize) {
    with(|t| _ = t.by.insert(at, t.driver));
}
pub fn note(vid: u16, pid: u16, text: &'static str) {
    with(|t| _ = t.notes.entry((vid, pid)).or_default().insert(text));
}
/// `error`: 0 when it was opened.
pub fn opened(c: &HidColl, error: u32) {
    look(c, |l| {
        if error == 0 {
            l.opened = true;
        } else {
            l.refused.insert(error);
        }
    });
}
pub fn asked(c: &HidColl, data: &[u8], sent: bool) {
    look(c, |l| {
        l.asked += 1;
        l.unsent += !sent as u32;
        if l.queries.len() < MOST_QUERIES {
            // (the start of ours tells which question it is)
            l.queries.insert(data.iter().take(8).map(|b| format!("{b:02X}")).collect::<Vec<_>>().join(" "));
        }
    });
}
/// `None`: nothing came.
pub fn answer(c: &HidColl, report: Option<&[u8]>) {
    look(c, |l| match report {
        Some(r) => {
            l.answers += 1;
            if l.replies.len() < MOST_QUERIES {
                l.replies.insert((r.first().copied().unwrap_or(0), r.len()));
            }
        }
        None => l.silent += 1,
    });
}

// ---- the report --------------------------------------------------------------------------------

fn say(subject: &str, text: &str) {
    if on() {
        reader::detail(subject, text);
    }
}
/// For what isn't HID: the drivers that read it say it themselves.
pub fn other(subject: &str, text: impl FnOnce() -> String) {
    if on() {
        reader::detail(subject, &text());
    }
}

fn error_text(e: u32) -> String {
    match e {
        2 | 3 | 1167 => format!("error {e}: it isn't there any more"),
        5 => "error 5: Windows doesn't let it be opened, as it does with keyboards and mice themselves".into(),
        32 => "error 32: another program has it for itself".into(),
        _ => format!("error {e}"),
    }
}
/// Did it do more than open it?
fn tried(l: &Look) -> bool {
    l.asked + l.silent + l.answers > 0 || !l.refused.is_empty() && !l.opened
}
fn did(name: &str, l: &Look) -> String {
    let list = |v: Vec<String>| v.join(", ");
    let mut parts = vec![];
    if !l.refused.is_empty() {
        let errors = list(l.refused.iter().map(|e| error_text(*e)).collect());
        parts.push(format!("couldn't open {} ({errors})", if l.opened { "a part of it" } else { "it" }));
    }
    if l.asked > 0 {
        let unsent = if l.unsent > 0 { format!(", {} of them not taken", l.unsent) } else { String::new() };
        parts.push(format!("asked {} times [{}]{unsent}", l.asked, list(l.queries.iter().cloned().collect())));
    }
    if l.answers > 0 {
        parts.push(format!("got {} answers (report and length: {})", l.answers, list(l.replies.iter().map(|(id, n)| format!("{id:02X}/{n}")).collect())));
    } else if l.silent > 0 {
        parts.push("got no answer: it is off, asleep, or doesn't know the question".into());
    }
    format!("{name} {}", if parts.is_empty() { "only looked at what it is".into() } else { parts.join(", ") })
}
fn state(s: &DeviceStatus) -> String {
    let mut text = match s.percent {
        _ if s.retry_after_ms > 0 => "is asked again soon".to_string(),
        Some(p) => format!("{p}%"),
        None => "no level".into(),
    };
    for (on, what) in [(s.charging, ", charging"), (s.full, ", full"), (s.asleep, ", asleep"), (!s.connected, ", not connected")] {
        text += if on { what } else { "" };
    }
    text
}

/// Windows' own numbers of the Device Manager.
fn problem_text(n: u32) -> String {
    match n {
        10 => "problem 10: it can't start".into(),
        22 => "problem 22: it is turned off in the Device Manager".into(),
        28 => "problem 28: Windows has no driver for it".into(),
        43 => "problem 43: it stopped because it reported an error".into(),
        _ => format!("problem {n}"),
    }
}

/// After all of them: one line for each device.
pub fn report(ctx: &PollContext) {
    let Some(t) = TRACE.lock().unwrap_or_else(|p| p.into_inner()).take() else { return };
    let mut products: BTreeMap<Product, Vec<&HidColl>> = BTreeMap::new();
    for c in &ctx.colls {
        products.entry((c.vid, c.pid)).or_default().push(c);
    }
    let (mut accepted, mut without, mut rejected) = (0, 0, 0);
    for (&(vid, pid), colls) in &products {
        let containers: BTreeSet<String> = colls.iter().map(|c| hid_container(&c.path)).filter(|c| !c.is_empty()).collect();
        let mine: Vec<(usize, &DeviceStatus)> = ctx
            .out
            .iter()
            .enumerate()
            .filter(|(_, s)| !s.unsupported && ((s.vid, s.pid) == (vid, pid) || !s.bt_container.is_empty() && containers.contains(&s.bt_container)))
            .collect();
        let nobody = BTreeMap::new();
        let looks = t.looks.get(&(vid, pid)).unwrap_or(&nobody);
        let took = t.claimed.get(&(vid, pid)).copied();
        let mut why: Vec<String> = vec![];
        let verdict = if !mine.is_empty() {
            let list = mine.iter().map(|(i, s)| format!("{} by {}", state(s), t.by.get(i).copied().unwrap_or("?"))).collect::<Vec<_>>().join("; ");
            if mine.iter().any(|(_, s)| s.percent.is_some()) {
                accepted += 1;
                format!("ACCEPTED: {list}")
            } else {
                without += 1;
                format!("KNOWN, WITHOUT A LEVEL: {list}")
            }
        } else {
            rejected += 1;
            // (a driver that asked it something, or has its id)
            let own: Vec<&str> = looks.iter().filter(|(n, l)| tried(l) && !GENERIC.contains(n) && **n != LEFT).map(|(n, _)| *n).collect();
            let has_id = t.matched.get(&(vid, pid)).copied().filter(|n| !GENERIC.contains(n));
            match (took, has_id) {
                (Some(n), _) => format!("REJECTED: {n} knows it, but got no battery from it"),
                (None, Some(n)) => format!("REJECTED: {n} has its id, but got no battery from it"),
                (None, None) if !own.is_empty() => format!("REJECTED: {} tried and found no battery", own.join(", ")),
                (None, None) => {
                    why.push("the general checks found no battery in it either".into());
                    "REJECTED: no driver for it".into()
                }
            }
        };
        for (name, l) in looks.iter().filter(|(n, l)| **n != LEFT && (tried(l) || mine.is_empty() && !l.refused.is_empty())) {
            why.push(did(name, l));
        }
        why.extend(t.notes.get(&(vid, pid)).into_iter().flatten().map(|n| n.to_string()));
        if colls.iter().any(|c| c.bt_disconnected) {
            why.push("Windows says that it isn't connected".into());
        }
        let mut parts: Vec<String> = colls.iter().map(|c| format!("{}{:04X}/{:04X} in {} out {} feature {}", if c.iface >= 0 { format!("mi_{:02X} ", c.iface) } else { String::new() }, c.page, c.usage, c.in_len, c.out_len, c.feat_len)).collect();
        parts.dedup();
        let subject = format!("device {}:{} {}", hex4(vid), hex4(pid), kind_id(hid::kind_from_collections(&ctx.colls, vid, pid)));
        say(&subject, &format!("{verdict}{}{}. Its parts: {}", if why.is_empty() { "" } else { ". " }, why.join("; "), parts.join(" | ")));
    }
    // the ones that aren't found through HID
    for (i, s) in ctx.out.iter().enumerate().filter(|(_, s)| !s.unsupported && s.bt_container.is_empty() && !products.contains_key(&(s.vid, s.pid))) {
        accepted += 1;
        say(&format!("device {} in another way, {i}", kind_id(s.kind)), &format!("ACCEPTED: {} by {}", state(s), t.by.get(&i).copied().unwrap_or("?")));
    }
    others(&products);
    say("result", &format!("{accepted} devices accepted, {without} known without a level, {rejected} rejected"));
}

/// USB devices that have nothing for HID, and those Windows itself has a problem with.
fn others(products: &BTreeMap<Product, Vec<&HidColl>>) {
    let mut lines: BTreeMap<Product, BTreeSet<String>> = BTreeMap::new();
    for d in all_present_devices() {
        // (only the start: the rest of it is a serial number)
        let id = d.instance_id.to_uppercase();
        let number = |mark: &str| id.find(mark).and_then(|i| id.get(i + 4..i + 8)).and_then(|h| u16::from_str_radix(h, 16).ok());
        let (true, Some(vid), Some(pid)) = (id.starts_with("USB\\"), number("VID_"), number("PID_")) else { continue };
        let service = d.string_property(&DEVPKEY_DEVICE_SERVICE).unwrap_or_default();
        let problem = d.node_status().filter(|(_, problem)| *problem != 0).map(|(_, problem)| problem_text(problem));
        let hub = service.to_lowercase().starts_with("usbhub");
        if problem.is_none() && (hub || products.contains_key(&(vid, pid))) {
            continue;
        }
        let class = d.string_property(&DEVPKEY_DEVICE_CLASS).filter(|c| !c.is_empty()).unwrap_or_else(|| "none".into());
        let line = format!("class {class}, Windows' driver {}{}", if service.is_empty() { "none" } else { &service }, problem.map_or(String::new(), |p| format!(", {p}")));
        lines.entry((vid, pid)).or_default().insert(line);
    }
    for (p, l) in lines {
        let hid = if products.contains_key(&p) { "a part of it has a problem in Windows" } else { "REJECTED unless it is read in another way: it has no HID part, which is where batteries are read" };
        say(&format!("USB device {}:{}", hex4(p.0), hex4(p.1)), &format!("{hid}. {}", l.into_iter().collect::<Vec<_>>().join(" | ")));
    }
}
