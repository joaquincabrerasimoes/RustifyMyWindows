//! What the panel shows of a Logitech device, and what it changes.
//!
//! A mouse with a memory of its own has its settings there: changes are tried at once where that is possible (speed,
//! lights), and written with "Save on the mouse". Without one they last until it is turned off.

use crate::gear::{self, choice, Fail, Gear, Rgb};
use crate::camera::{self, Camera};
use crate::hidpp::{self, Charge, Unit};
use crate::panel::{Canvas, Content, Font, Item, Opt, Slider, What};
use crate::profile::{Light, Profile, BREATHING, CYCLE, FIXED, LIGHTS, OFF, SPEEDS};
use crate::rpc::Host;
use std::sync::Arc;
use std::time::Duration;

/// What a button can do: its four bytes, and a text to translate.
const TASKS: [([u8; 4], &str); 22] = [
    ([0x80, 1, 0, 0x01], "Left click"),
    ([0x80, 1, 0, 0x02], "Right click"),
    ([0x80, 1, 0, 0x04], "Middle click"),
    ([0x80, 1, 0, 0x08], "Back"),
    ([0x80, 1, 0, 0x10], "Forward"),
    ([0x90, 0x01, 0, 0], "Scroll left"),
    ([0x90, 0x02, 0, 0], "Scroll right"),
    ([0x90, 0x03, 0, 0], "Faster pointer"),
    ([0x90, 0x04, 0, 0], "Slower pointer"),
    ([0x90, 0x05, 0, 0], "Next pointer speed"),
    ([0x90, 0x06, 0, 0], "First pointer speed"),
    ([0x90, 0x07, 0, 0], "Shift speed while held"),
    ([0x90, 0x0A, 0, 0], "Next profile"),
    ([0x90, 0x0B, 0, 0], "G-Shift while held"),
    ([0x90, 0x0C, 0, 0], "Show the battery"),
    ([0x80, 3, 0, 0xCD], "Play or pause"),
    ([0x80, 3, 0, 0xB5], "Next track"),
    ([0x80, 3, 0, 0xB6], "Previous track"),
    ([0x80, 3, 0, 0xE9], "Volume up"),
    ([0x80, 3, 0, 0xEA], "Volume down"),
    ([0x80, 3, 0, 0xE2], "Mute"),
    ([0xFF; 4], "Nothing"),
];
fn task(b: [u8; 4]) -> &'static str {
    let same = |t: &[u8; 4]| *t == b || t[0] == 0x90 && t[..2] == b[..2] || t[0] == 0xFF && (b[0] == 0xFF || b == [0; 4]);
    match TASKS.iter().find(|t| same(&t.0)) {
        Some(t) => crate::i18n::tr(t.1),
        None if b[0] == 0 => tr!("A macro"),
        None if b[..2] == [0x80, 2] => tr!("A key"),
        None => tr!("Something else"),
    }
}
/// Seconds, for the menus of times.
const TIMES: [u16; 9] = [30, 60, 120, 300, 600, 900, 1800, 3600, 0];
fn time(s: u16) -> String {
    match s {
        0 | 0xFFFF => tr!("Never").into(),
        s if s < 60 || s % 60 != 0 => tn!(s, "{0} second", "{0} seconds", s),
        s => tn!(s / 60, "{0} minute", "{0} minutes", s / 60),
    }
}

/// The speeds the sensor can have.
struct Speeds {
    list: Vec<u16>,
    /// 0: only the ones of the list; else any from the first to the last, this apart.
    step: u16,
}
impl Speeds {
    fn nearest(&self, v: u16) -> u16 {
        let (min, max) = (self.list[0], self.list[self.list.len() - 1]);
        if self.step == 0 {
            return self.list.iter().copied().min_by_key(|x| x.abs_diff(v)).unwrap_or(v);
        }
        let v = v.clamp(min, max) - min;
        min + (v + self.step / 2) / self.step * self.step
    }
}

/// Its memory.
struct Memory {
    /// Sector, and is it used.
    list: Vec<(u16, bool)>,
    /// Which of the list is `edit`.
    now: usize,
    /// Settings come from here; else from a program on the PC.
    onboard: bool,
    buttons: usize,
    size: usize,
    saved: Profile,
    edit: Profile,
}

struct Mouse {
    unit: Unit,
    battery: Option<Charge>,
    speeds: Option<Speeds>,
    dpi: u16,
    /// Milliseconds between reports, and what there is.
    rate: u8,
    rates: Vec<u8>,
    memory: Option<Memory>,
    /// It has one, but not of a kind that is known.
    strange: bool,
    lights: usize,
    /// The effects each light has, in its order: the command that shows one takes its place here.
    effects: Vec<Vec<u16>>,
    /// What the lights do on a device that has no memory to read it from.
    loose: [Light; LIGHTS],
    /// Its lights show what we said, and not what it has saved.
    tried: bool,
}

pub struct Logitech {
    host: Arc<Host>,
    mouse: Option<Mouse>,
    /// Or a camera is shown.
    camera: Option<Camera>,
    /// All that were found.
    names: Vec<String>,
    chosen: usize,
    speed: usize,
    light: usize,
    /// A speed that waits for the slider to rest.
    wants: Option<u16>,
}

impl Logitech {
    pub fn new(host: &Arc<Host>) -> Logitech {
        Logitech { host: host.clone(), mouse: None, camera: None, names: vec![], chosen: 0, speed: 0, light: 0, wants: None }
    }
    /// Takes one of the list as the one to show.
    fn choose(&mut self, i: usize) -> Result<(), Fail> {
        self.release();
        (self.mouse, self.camera) = (None, None);
        let name = self.names.get(i).cloned();
        let mut list = hidpp::find();
        let cameras = camera::list();
        self.names = list.iter().map(|u| u.name.clone()).chain(cameras.iter().map(|c| c.name.clone())).collect();
        if self.names.is_empty() {
            return Err(Fail::Gone);
        }
        // (by its name: a mouse that is asleep isn't in the list, and the others move up)
        self.chosen = if self.names.get(i) == name.as_ref() { i } else { self.names.iter().position(|n| Some(n) == name.as_ref()).unwrap_or(0) }.min(self.names.len() - 1);
        self.wants = None;
        if let Some(c) = self.chosen.checked_sub(list.len()).and_then(|n| cameras.get(n)) {
            self.camera = Some(Camera::open(c)?);
            return Ok(());
        }
        let mut m = Mouse::new(list.swap_remove(self.chosen));
        m.read(true)?;
        self.speed = m.memory.as_ref().map_or(0, |x| x.edit.first_speed().min(x.edit.speeds().saturating_sub(1)));
        self.light = 0;
        self.mouse = Some(m);
        Ok(())
    }
    fn release(&mut self) {
        if let Some(m) = &mut self.mouse {
            let _ = m.release();
        }
    }
    fn mouse(&mut self) -> Result<&mut Mouse, Fail> {
        self.mouse.as_mut().ok_or(Fail::Gone)
    }
    fn change_light(&mut self, f: impl FnOnce(&mut Light)) -> Result<(), Fail> {
        let i = self.light;
        let m = self.mouse()?;
        let mut l = m.light(i);
        f(&mut l);
        // (a light that was off, or had another effect, has none of these)
        if l.mode != OFF {
            l.bright = if l.bright == 0 { 100 } else { l.bright };
            l.period = if l.period == 0 { 3000 } else { l.period };
        }
        match &mut m.memory {
            Some(x) => x.edit.set_light(i, l),
            None => m.loose[i] = l,
        }
        m.try_light(i, l)
    }
}

impl Mouse {
    fn new(unit: Unit) -> Mouse {
        let l = Light { mode: FIXED, color: [255; 3], period: 3000, bright: 100 };
        Mouse { unit, battery: None, speeds: None, dpi: 0, rate: 0, rates: vec![], memory: None, strange: false, lights: 0, effects: vec![], loose: [l; LIGHTS], tried: false }
    }
    fn light(&self, i: usize) -> Light {
        self.memory.as_ref().map_or(self.loose[i], |m| m.edit.light(i))
    }
    fn light_name(&self, i: usize) -> String {
        // (which is which is only known of this one)
        match (self.unit.name.contains("G903"), i) {
            (true, 0) => tr!("Logo").into(),
            (true, _) => tr!("Speed lights").into(),
            _ => tf!("Light {0}", i + 1),
        }
    }
    fn unsaved(&self) -> bool {
        self.memory.as_ref().is_some_and(|m| m.edit != m.saved)
    }

    fn read(&mut self, all: bool) -> Result<(), Fail> {
        self.battery = self.unit.battery()?;
        if self.unit.has(hidpp::DPI)? {
            if self.speeds.is_none() {
                self.speeds = self.read_speeds()?;
            }
            self.dpi = self.read_dpi()?;
        }
        if !all {
            return Ok(());
        }
        if self.unit.has(hidpp::RATE)? {
            let bits = self.unit.call(hidpp::RATE, 0, &[])?[0];
            self.rates = (1..=8).filter(|ms| matches!(ms, 1 | 2 | 4 | 8) && bits >> (ms - 1) & 1 != 0).collect();
            self.rate = self.unit.call(hidpp::RATE, 1, &[])?[0];
        }
        if self.unit.has(hidpp::RGB)? {
            // (the number is the third of the answer; a mouse with a memory has two there)
            let n = self.unit.call(hidpp::RGB, 0, &[0xFF, 0xFF, 0]).map_or(0, |r| r[2] as usize);
            self.lights = if (1..=16).contains(&n) { n.min(LIGHTS) } else { LIGHTS };
            self.effects = (0..self.lights).map(|i| self.read_effects(i as u8)).collect::<Result<_, _>>()?;
        }
        if self.unit.has(hidpp::PROFILES)? {
            self.memory = self.read_memory(None)?;
            self.strange = self.memory.is_none();
        }
        Ok(())
    }
    fn read_effects(&mut self, light: u8) -> Result<Vec<u16>, Fail> {
        let n = match self.unit.call(hidpp::RGB, 0, &[light, 0xFF, 0]) {
            Ok(r) => r.get(4).map_or(0, |n| *n.min(&24)),
            // (a light it doesn't have)
            Err(Fail::Refused) => 0,
            Err(e) => return Err(e),
        };
        let mut v = vec![];
        for i in 0..n {
            let r = self.unit.call(hidpp::RGB, 0, &[light, i, 0])?;
            v.push(r.get(2..4).map_or(0xFFFF, |b| u16::from_be_bytes([b[0], b[1]])));
        }
        Ok(v)
    }
    fn read_speeds(&mut self) -> Result<Option<Speeds>, Fail> {
        let r = self.unit.call(hidpp::DPI, 1, &[0])?;
        let (mut list, mut step) = (vec![], 0);
        for w in r[1..].chunks_exact(2).map(|c| u16::from_be_bytes([c[0], c[1]])).take_while(|w| *w != 0) {
            if w & 0xE000 == 0xE000 { step = w & 0x1FFF } else { list.push(w) }
        }
        Ok((!list.is_empty()).then_some(Speeds { list, step }))
    }
    fn read_dpi(&mut self) -> Result<u16, Fail> {
        let r = self.unit.call(hidpp::DPI, 2, &[0])?;
        Ok(u16::from_be_bytes([r[1], r[2]]))
    }
    fn set_dpi(&mut self, v: u16) -> Result<(), Fail> {
        let b = v.to_be_bytes();
        self.unit.call(hidpp::DPI, 3, &[0, b[0], b[1]])?;
        // (its answer doesn't say what it did)
        self.dpi = self.read_dpi()?;
        if self.dpi == v { Ok(()) } else { Err(Fail::Different) }
    }
    /// `which`: of the list, else the one in use.
    fn read_memory(&mut self, which: Option<usize>) -> Result<Option<Memory>, Fail> {
        let r = self.unit.call(hidpp::PROFILES, 0, &[])?;
        if r.len() < 9 {
            return Ok(None);
        }
        let (kind, buttons, size) = (r[1], r[5] as usize, u16::from_be_bytes([r[7], r[8]]) as usize);
        if !(1..=4).contains(&kind) || !(0xFF..=0x100).contains(&size) {
            return Ok(None);
        }
        let table = self.unit.read_sector(0, 64)?;
        let list: Vec<(u16, bool)> = table.chunks_exact(4).map(|e| (u16::from_be_bytes([e[0], e[1]]), e[2] != 0)).take_while(|e| !matches!(e.0, 0 | 0xFFFF)).collect();
        if list.is_empty() {
            return Ok(None);
        }
        let onboard = self.unit.call(hidpp::PROFILES, 2, &[])?[0] == 1;
        let current = self.unit.call(hidpp::PROFILES, 4, &[])?[1] as usize;
        let now = which.or(current.checked_sub(1)).filter(|i| *i < list.len()).or(list.iter().position(|e| e.1)).unwrap_or(0);
        let Some(p) = Profile::read(self.unit.read_sector(list[now].0, size)?) else { return Ok(None) };
        Ok(Some(Memory { list, now, onboard, buttons: buttons.min(16), size, saved: p.clone(), edit: p }))
    }

    /// Shows it, without keeping it.
    fn try_light(&mut self, i: usize, l: Light) -> Result<(), Fail> {
        if self.lights == 0 {
            return Ok(());
        }
        if !self.tried {
            // The lights and their power are ours (3), or its own effect goes on over ours. (Some don't have this, and
            // don't need it.)
            let _ = self.unit.call(hidpp::RGB, 5, &[1, 3, 5]);
            self.tried = true;
        }
        self.send_light(i, l)
    }
    fn send_light(&mut self, i: usize, l: Light) -> Result<(), Fail> {
        // (one it doesn't have can only be saved)
        let Some(place) = self.effects.get(i).and_then(|e| e.iter().position(|id| *id == l.mode as u16)) else { return Ok(()) };
        let mut p = [0u8; 16];
        p[0] = i as u8;
        p[1] = place as u8;
        p[2..12].copy_from_slice(&l.params());
        // until it is turned off; with 0 here nothing is shown
        p[12] = 1;
        self.unit.call(hidpp::RGB, 1, &p).map(|_| ())
    }
    /// Its lights are its own again, and as it has them saved.
    fn release(&mut self) -> Result<(), Fail> {
        if !std::mem::take(&mut self.tried) {
            return Ok(());
        }
        // (first how they were: it may leave them as they are)
        let mut r = Ok(());
        if let Some(saved) = self.memory.as_ref().map(|m| m.saved.clone()) {
            r = (0..self.lights).try_for_each(|i| self.send_light(i, saved.light(i)));
        }
        let _ = self.unit.call(hidpp::RGB, 5, &[1, 0, 0]);
        r
    }
    /// Makes it read a profile again. It ignores being told to use the one it uses already: it goes to another and
    /// back, or without another, to a program's settings and back to its own.
    fn reload(&mut self, now: usize) -> Result<(), Fail> {
        let other = self.memory.as_ref().and_then(|m| m.list.iter().enumerate().position(|(i, e)| i != now && e.1));
        // (whatever becomes of this, it has to end in the right one)
        let _ = match other {
            Some(i) => self.unit.call(hidpp::PROFILES, 3, &[0, i as u8 + 1]),
            None => self.unit.call(hidpp::PROFILES, 1, &[2]),
        };
        std::thread::sleep(Duration::from_millis(100));
        if other.is_none() {
            self.unit.call(hidpp::PROFILES, 1, &[1])?;
        }
        let back = [0, now as u8 + 1];
        if self.unit.call(hidpp::PROFILES, 3, &back).is_err() {
            std::thread::sleep(Duration::from_millis(300));
            self.unit.call(hidpp::PROFILES, 3, &back)?;
        }
        // (it is at the speed the profile starts with)
        if self.speeds.is_some() && self.dpi != 0 {
            let _ = self.set_dpi(self.dpi);
        }
        Ok(())
    }
    fn save(&mut self, folder: &str) -> Result<(), Fail> {
        let Some(m) = &self.memory else { return Ok(()) };
        let (sector, size, now, onboard, data) = (m.list[m.now].0, m.size, m.now, m.onboard, m.edit.sealed());
        let was = self.unit.read_sector(sector, size)?;
        if was != m.saved.0 {
            self.memory = self.read_memory(Some(now))?;
            self.release()?;
            return Err(Fail::Changed);
        }
        gear::keep_copy(folder, &format!("profile-{}", now + 1), &was)?;
        self.unit.write_sector(sector, &data)?;
        if let Some(m) = &mut self.memory {
            m.saved = Profile(data);
            m.edit = m.saved.clone();
        }
        self.release()?;
        if onboard { self.reload(now) } else { Ok(()) }
    }
}

impl Gear for Logitech {
    fn read(&mut self, all: bool) -> Result<(), Fail> {
        if let Some(m) = self.mouse.as_mut().filter(|_| !all) {
            // (asleep: what is known of it stays on the panel)
            let r = m.read(false);
            if r != Err(Fail::Gone) {
                return r;
            }
        }
        if let Some(c) = self.camera.as_mut().filter(|_| !all) {
            if c.read(false).is_ok() {
                return Ok(());
            }
        }
        self.choose(self.chosen)
    }
    fn there(&self) -> bool {
        self.mouse.is_some() || self.camera.is_some()
    }
    fn missing(&self) -> String {
        tr!("Connect it or its receiver, move it to wake it up, and look again.").into()
    }
    fn every(&self) -> Option<Duration> {
        if self.camera.is_some() {
            // (what is automatic moves)
            return Some(Duration::from_secs(4));
        }
        // (seldom: each question goes over the air)
        self.mouse.is_some().then_some(Duration::from_secs(60))
    }
    fn state(&self) -> String {
        match &self.mouse {
            Some(Mouse { unit, battery: Some(b), .. }) => format!("{} · {}%", unit.name, b.percent),
            Some(m) => m.unit.name.clone(),
            None => self.camera.as_ref().map_or(String::new(), |c| c.name().to_string()),
        }
    }
    fn color(&self) -> Option<Rgb> {
        self.mouse.as_ref().map(|m| m.light(self.light)).filter(|l| !matches!(l.mode, OFF | CYCLE)).map(|l| l.color)
    }
    fn set_color(&mut self, c: Rgb) -> Result<(), Fail> {
        self.change_light(|l| {
            l.color = c;
            if matches!(l.mode, OFF | CYCLE) {
                l.mode = FIXED;
            }
        })
    }
    fn unsettled(&self) -> bool {
        self.wants.is_some()
    }
    fn settle(&mut self) -> Result<(), Fail> {
        match self.wants.take() {
            Some(v) => self.mouse()?.set_dpi(v),
            None => Ok(()),
        }
    }
    fn slow(&self, item: &str, _: &What) -> bool {
        matches!(item, "save" | "device" | "profile")
    }
    fn rest(&mut self) {
        if let Some(c) = &mut self.camera {
            c.close();
        }
    }
    fn leave(&mut self) {
        self.release();
    }

    fn act(&mut self, item: &str, what: &What) -> Result<(), Fail> {
        let (speed, light) = (self.speed, self.light);
        if let ("device", What::Choose(id)) = (item, what) {
            return self.choose(id.parse().unwrap_or(0));
        }
        if let Some(c) = &mut self.camera {
            return c.act(item, what);
        }
        match (item, what) {
            ("dpi", What::Slide(v)) => {
                let m = self.mouse()?;
                let v = m.speeds.as_ref().map_or(*v as u16, |s| s.nearest(*v as u16));
                if let Some(x) = &mut m.memory {
                    x.edit.set_speed(speed, v);
                }
                self.wants = Some(v);
            }
            ("dpi", What::Toggle(id, _)) => {
                self.settle()?;
                let m = self.mouse()?;
                let now = m.dpi;
                let Some(x) = &mut m.memory else { return Ok(()) };
                let n = x.edit.speeds();
                let go = match id.as_str() {
                    "add" if n < SPEEDS => {
                        x.edit.set_speed(n, x.edit.speed(speed).unwrap_or(now));
                        n
                    }
                    "remove" => {
                        x.edit.remove_speed(speed);
                        speed.min(x.edit.speeds() - 1)
                    }
                    id => id.parse().unwrap_or(0).min(n - 1),
                };
                let v = x.edit.speed(go).unwrap_or(now);
                self.speed = go;
                return self.mouse()?.set_dpi(v);
            }
            ("first", What::Toggle(..)) => {
                if let Some(x) = &mut self.mouse()?.memory {
                    x.edit.set_first_speed(speed);
                }
            }
            ("rate", What::Toggle(id, _)) => {
                let m = self.mouse()?;
                let ms: u8 = id.parse().ok().filter(|v| m.rates.contains(v)).ok_or(Fail::Refused)?;
                if let Some(x) = &mut m.memory {
                    x.edit.set_rate(ms);
                    // (it refuses the command while it goes by its memory: this comes with saving)
                    if x.onboard {
                        return Ok(());
                    }
                }
                m.unit.call(hidpp::RATE, 2, &[ms])?;
                m.rate = m.unit.call(hidpp::RATE, 1, &[])?[0];
            }
            ("light", What::Toggle(id, _)) => self.light = id.parse().unwrap_or(0).min(LIGHTS - 1),
            (i, What::Click) if i.starts_with("light:") => self.light = i[6..].parse().unwrap_or(0).min(LIGHTS - 1),
            ("effect", What::Choose(id)) => {
                let mode = id.parse().map_err(|_| Fail::Refused)?;
                return self.change_light(|l| {
                    if l.color == [0; 3] {
                        l.color = [255; 3];
                    }
                    l.mode = mode;
                });
            }
            ("bright", What::Slide(v)) => return self.change_light(|l| l.bright = (*v as u8).clamp(1, 100)),
            ("period", What::Slide(v)) => return self.change_light(|l| l.period = (*v * 1000.0) as u16),
            ("both", What::Click) => {
                let l = self.mouse()?.light(light);
                for i in 0..self.mouse()?.lights {
                    self.light = i;
                    self.change_light(|x| *x = l)?;
                }
                self.light = light;
            }
            ("dims", What::Choose(id)) | ("off", What::Choose(id)) => {
                let s = id.parse().map_err(|_| Fail::Refused)?;
                if let Some(x) = &mut self.mouse()?.memory {
                    if item == "off" { x.edit.set_turns_off(s) } else { x.edit.set_dims(s) }
                }
            }
            ("profile", What::Choose(id)) => {
                let m = self.mouse()?;
                let i: usize = id.parse().map_err(|_| Fail::Refused)?;
                if m.memory.as_ref().is_none_or(|x| i >= x.list.len()) {
                    return Err(Fail::Refused);
                }
                // (before it changes: what is given back are the lights of this one)
                m.release()?;
                m.unit.call(hidpp::PROFILES, 3, &[0, i as u8 + 1])?;
                m.memory = m.read_memory(Some(i))?;
                m.dpi = m.read_dpi()?;
                self.speed = self.mouse()?.memory.as_ref().map_or(0, |x| x.edit.first_speed().min(x.edit.speeds().saturating_sub(1)));
            }
            ("onboard", What::Toggle(_, on)) => {
                let m = self.mouse()?;
                m.unit.call(hidpp::PROFILES, 1, &[if *on { 1 } else { 2 }])?;
                let now = m.unit.call(hidpp::PROFILES, 2, &[])?[0] == 1;
                if let Some(x) = &mut m.memory {
                    x.onboard = now;
                }
            }
            (b, What::Choose(id)) if b.starts_with("button:") => {
                let i: usize = b[7..].parse().map_err(|_| Fail::Refused)?;
                let t = id.parse().ok().and_then(|n: usize| TASKS.get(n)).ok_or(Fail::Refused)?;
                if let Some(x) = self.mouse()?.memory.as_mut().filter(|x| i < x.buttons) {
                    x.edit.set_button(i, t.0, x.buttons)?;
                }
            }
            ("save", What::Link) => {
                self.settle()?;
                let folder = self.host.data_dir();
                return self.mouse()?.save(&folder);
            }
            ("undo", What::Link) => {
                self.wants = None;
                let m = self.mouse()?;
                let Some(x) = &mut m.memory else { return Ok(()) };
                x.edit = x.saved.clone();
                let go = speed.min(x.edit.speeds() - 1);
                let v = x.edit.speed(go);
                m.release()?;
                self.speed = go;
                if let Some(v) = v {
                    return self.mouse()?.set_dpi(v);
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn show(&self, c: Content) -> Content {
        let folder = self.host.data_dir();
        if let Some(x) = &self.camera {
            return x.show(devices(c, &self.names), &folder, device(&self.names, self.chosen));
        }
        let Some(m) = &self.mouse else { return c };
        let most = self.host.setting("top_speed").parse::<u16>().unwrap_or(u16::MAX);
        show(c, m, &self.names, [self.chosen, self.speed, self.light], self.wants, most, &folder)
    }
}

/// The row to choose another device, when there are more.
fn device(names: &[String], chosen: usize) -> Option<Item> {
    (names.len() > 1).then(|| Item::new("device", tr!("Device")).menu(names.get(chosen).map_or("", |n| n.as_str()), "devices", &chosen.to_string()))
}
fn devices(c: Content, names: &[String]) -> Content {
    c.menu("devices", names.iter().enumerate().map(|(i, n)| Opt::new(&i.to_string(), n)).collect())
}

/// `at`: which device, speed and light are chosen. `most`: the end of the slider of the speed.
fn show(mut c: Content, m: &Mouse, names: &[String], at: [usize; 3], wants: Option<u16>, most: u16, folder: &str) -> Content {
    let [chosen, speed, light] = at;
    if m.unsaved() {
        c = c.badge(tr!("Not saved"));
    }
    c = c.canvas(picture(m, light, folder));
    if let Some(i) = device(names, chosen) {
        c = devices(c.section("", vec![i]), names);
    }

    // ---- the pointer
    let mut items = vec![];
    if let Some(s) = &m.speeds {
        let v = wants.or(m.memory.as_ref().and_then(|x| x.edit.speed(speed))).unwrap_or(m.dpi);
        let (min, max) = (s.list[0], s.list[s.list.len() - 1]);
        let max = if v > most { max } else { max.min(most) };
        let mut i = Item::new("dpi", tr!("Pointer speed")).slider(Slider::new(v as f32, min as f32, max as f32, s.step.max(1) as f32, "DPI"));
        if let Some(x) = &m.memory {
            let n = x.edit.speeds();
            let mut t = choice((0..n).filter_map(|k| Some((k.to_string(), x.edit.speed(k)?.to_string()))).collect(), &speed.to_string());
            if n < SPEEDS {
                t.push(("add".into(), "+".into(), false));
            }
            if n > 1 {
                t.push(("remove".into(), "−".into(), false));
            }
            i = i.toggles(t);
        }
        items.push(i);
        if let Some(x) = m.memory.as_ref().filter(|x| x.edit.speeds() > 1) {
            items.push(Item::new("first", tr!("Start with this speed")).toggles(vec![("on".into(), if x.edit.first_speed() == speed { tr!("Yes") } else { tr!("No") }.into(), x.edit.first_speed() == speed)]));
        }
    }
    if m.rates.len() > 1 {
        let now = m.memory.as_ref().map_or(m.rate, |x| x.edit.rate());
        items.push(Item::new("rate", tr!("Reports each second")).toggles(choice(m.rates.iter().map(|ms| (ms.to_string(), format!("{} Hz", 1000 / *ms as u32))).collect(), &now.to_string())));
    }
    if !items.is_empty() {
        c = c.section(tr!("Pointer"), items);
    }

    // ---- the lights
    c = c.column();
    if m.lights > 0 {
        let l = m.light(light);
        let effects = [(OFF, tr!("Off")), (FIXED, tr!("One color")), (BREATHING, tr!("Breathing")), (CYCLE, tr!("All colors"))];
        let name = effects.iter().find(|e| e.0 == l.mode).map_or(tr!("Something else"), |e| e.1);
        let mut items = vec![];
        if m.lights > 1 {
            items.push(Item::new("light", tr!("Change")).toggles(choice((0..m.lights).map(|i| (i.to_string(), m.light_name(i))).collect(), &light.to_string())));
        }
        items.push(Item::new("effect", tr!("Effect")).menu(name, "effects", &l.mode.to_string()));
        if l.mode != OFF {
            // (one color has none: a darker one is chosen instead)
            if l.mode != FIXED {
                items.push(Item::new("bright", tr!("Brightness")).slider(Slider::percent(l.bright as f32)));
                items.push(Item::new("period", tr!("Time of a turn")).slider(Slider::new(l.period as f32 / 1000.0, 1.0, 20.0, 0.5, "s")));
            }
        }
        if m.lights > 1 {
            items.push(Item::new("both", tr!("Use this for all the lights")).glyph("E8C8").click());
        }
        c = c.section(tr!("Lights"), items).menu("effects", effects.iter().map(|e| Opt::new(&e.0.to_string(), e.1)).collect());
    }

    // ---- what only its memory has
    if let Some(x) = &m.memory {
        let buttons = (0..x.buttons).map(|i| {
            let b = x.edit.button(i);
            let id = TASKS.iter().position(|t| t.0 == b).map_or(String::new(), |n| n.to_string());
            Item::new(&format!("button:{i}"), &tf!("Button {0}", i + 1)).menu(task(b), "tasks", &id)
        });
        let buttons = buttons.collect();
        c = c.menu("tasks", TASKS.iter().enumerate().map(|(i, t)| Opt::new(&i.to_string(), crate::i18n::tr(t.1))).collect());
        let label = |i: usize| match x.saved.name() {
            n if i == x.now && !n.is_empty() => format!("{} · {n}", i + 1),
            _ => (i + 1).to_string(),
        };
        let mut items = vec![];
        if x.list.len() > 1 {
            items.push(Item::new("profile", tr!("Profile")).menu(&label(x.now), "profiles", &x.now.to_string()));
            c = c.menu("profiles", x.list.iter().enumerate().filter(|(i, e)| e.1 || *i == x.now).map(|(i, _)| Opt::new(&i.to_string(), &label(i))).collect());
        }
        items.push(Item::new("onboard", tr!("Go by what is saved on the mouse")).toggles(vec![("on".into(), if x.onboard { tr!("Yes") } else { tr!("No") }.into(), x.onboard)]));
        items.push(Item::new("dims", tr!("Dim the lights after")).menu(&time(x.edit.dims()), "times", &x.edit.dims().to_string()));
        items.push(Item::new("off", tr!("Turn off after")).menu(&time(x.edit.turns_off()), "times", &x.edit.turns_off().to_string()));
        c = c.section(tr!("On the mouse"), items).column().section(tr!("Buttons"), buttons).menu("times", TIMES.iter().map(|s| Opt::new(&s.to_string(), &time(*s))).collect());
    } else if m.strange {
        c = c.section("", vec![Item::new("strange", tr!("What it has saved can't be changed")).glyph("E946").detail(tr!("Its memory is of a kind that isn't known yet."))]);
    }
    if m.unsaved() {
        c = c.link("save", tr!("Save on the mouse")).link("undo", tr!("Undo"));
    }
    c.link("again", tr!("Read again"))
}

/// What it uses, in milliwatts. The mouse doesn't say: it is calculated from its settings.
struct Power {
    mouse: f32,
    reports: f32,
    lights: f32,
}
impl Power {
    fn total(&self) -> f32 {
        self.mouse + self.reports + self.lights
    }
}
/// What its battery holds, in milliwatt hours.
const HOLDS: f32 = 2528.0;
/// Only for the G903 with the HERO sensor: the numbers were measured with one (PeriControl), and are others in any other mouse.
fn power(m: &Mouse) -> Option<Power> {
    let hero = m.speeds.as_ref().is_some_and(|s| s.list.last().is_some_and(|v| *v > 16000));
    let ms = m.memory.as_ref().filter(|x| x.onboard).map_or(m.rate, |x| x.edit.rate());
    if !m.unit.name.contains("G903") || !hero || ms == 0 {
        return None;
    }
    let light = |l: Light| {
        let bright = l.bright.min(100) as f32 / 100.0;
        2.0 * match l.mode {
            OFF => 0.0,
            FIXED if l.color == [0; 3] => 0.0,
            FIXED => 1.0,
            BREATHING => 0.5 * bright,
            CYCLE => bright,
            _ => 0.8 * bright,
        }
    };
    Some(Power { mouse: 7.0, reports: 8.0 / ms as f32, lights: (0..m.lights).map(|i| light(m.light(i))).sum() })
}

/// The mouse with its lights, which can be clicked, its name, its battery and what it uses, and the colors.
fn picture(m: &Mouse, light: usize, folder: &str) -> Canvas {
    let lit = m.lights > 0;
    let font = |size, weight, align, color| Font { size, weight, align, color };
    let photo = m.unit.name.contains("G903").then(|| gear::art(folder, "g903", include_bytes!("../art/g903.png"))).flatten();
    // (how high the mouse is, and where the text begins)
    let (high, x) = if photo.is_some() { (262.0, 150.0) } else { (112.0, 96.0) };
    let wide = gear::WIDTH - x;
    let mut c = Canvas::new(gear::WIDTH, high + if lit { 34.0 } else { 0.0 });
    // the logo and the speed lights
    let spots = if photo.is_some() { [[48.3, 188.8, 39.7, 33.2], [56.9, 125.2, 22.8, 22.8]] } else { [[33.0, 72.0, 24.0, 20.0], [33.0, 48.0, 24.0, 10.0]] };
    if photo.is_none() {
        c.fill([14.0, 4.0, 62.0, 104.0], 31.0, "border");
        c.fill([16.0, 6.0, 58.0, 100.0], 29.0, "card");
        c.line(&[(45.0, 8.0), (45.0, 44.0)], 1.0, "border");
        c.fill([41.0, 20.0, 8.0, 18.0], 4.0, "dim");
    }
    for (i, a) in spots.iter().enumerate().take(m.lights) {
        let l = m.light(i);
        let on = match l.mode {
            OFF if photo.is_some() => "#17191C".to_string(),
            OFF => "text/15".into(),
            CYCLE => "accent".into(),
            _ => gear::hex(l.color),
        };
        c.fill(*a, 5.0, &on);
    }
    // (its lights are holes of the picture: the colors are seen through them)
    if let Some(p) = &photo {
        c.picture([2.0, 4.0, 130.0, 258.0], p, [0.0, 0.0, 1.0, 1.0]);
    }
    for (i, a) in spots.iter().enumerate().take(m.lights) {
        if i == light {
            c.frame([a[0] - 2.0, a[1] - 2.0, a[2] + 4.0, a[3] + 4.0], 7.0, 1.5, if photo.is_some() { "accent" } else { "text" });
        }
        c.place(&format!("light:{i}"), *a, true);
    }

    c.text([x, 4.0, wide, 26.0], &m.unit.name, font(17.0, 600, "left", "text"));
    if let Some(b) = m.battery {
        let mv = b.mv.map_or(String::new(), |v| format!("{v} mV"));
        gear::battery(&mut c, [x, 36.0, wide, 70.0], tr!("Battery"), Some(b.percent), if b.charging { tr!("Charging") } else { tr!("In use") }, &mv);
    }
    if let Some(p) = power(m).filter(|_| photo.is_some()) {
        let top = 114.0;
        c.fill([x, top, wide, 148.0], 6.0, "card");
        let mut row = |y: f32, name: &str, value: &str, strong: bool| {
            let (weight, color) = if strong { (600, "text") } else { (400, "dim") };
            c.text([x + 10.0, top + y, wide - 80.0, 16.0], name, font(12.0, weight, "left", color));
            c.text([x + wide - 80.0, top + y, 70.0, 16.0], value, font(12.0, weight, "right", "text"));
        };
        let mw = |v: f32| format!("{v:.1} mW");
        row(5.0, tr!("What it uses"), "", true);
        row(24.0, tr!("Mouse"), &mw(p.mouse), false);
        row(40.0, tr!("Reports"), &mw(p.reports), false);
        row(56.0, tr!("Lights"), &mw(p.lights), false);
        row(74.0, tr!("Together"), &mw(p.total()), true);
        let hours = |part: f32| tf!("{0} h", (HOLDS * part / p.total()).round() as u32);
        let left = m.battery.filter(|b| !b.charging);
        if let Some(b) = left {
            row(92.0, tr!("Left"), &hours(b.percent as f32 / 100.0), true);
        }
        row(if left.is_some() { 108.0 } else { 92.0 }, tr!("When full"), &hours(1.0), false);
        c.text([x + 10.0, top + 127.0, wide - 20.0, 15.0], tr!("Calculated, not measured"), font(10.5, 400, "left", "dim"));
    }
    if lit {
        let l = m.light(light);
        gear::palette(&mut c, (0.0, high + 8.0), (!matches!(l.mode, OFF | CYCLE)).then_some(l.color));
    }
    c
}

/// A made-up one, to look at.
pub fn sample() -> Content {
    let mut b = vec![0u8; 255];
    b[0] = 1;
    for (i, v) in [400u16, 800, 1600, 3200].iter().enumerate() {
        b[3 + 2 * i..5 + 2 * i].copy_from_slice(&v.to_le_bytes());
    }
    b[0x1C] = 60;
    b[0x1E..0x20].copy_from_slice(&300u16.to_le_bytes());
    for (i, t) in [0, 1, 2, 3, 4, 9, 18].iter().enumerate() {
        b[0x20 + 4 * i..0x24 + 4 * i].copy_from_slice(&TASKS[*t].0);
    }
    let saved = Profile(b);
    let mut edit = saved.clone();
    edit.set_light(0, Light { mode: BREATHING, color: [0, 90, 255], period: 4000, bright: 80 });
    edit.set_light(1, Light { mode: FIXED, color: [255, 80, 0], period: 0, bright: 100 });
    let mut m = Mouse::new(Unit::made_up("G903 LIGHTSPEED"));
    m.battery = Some(Charge { percent: 82, charging: false, mv: Some(4004) });
    m.speeds = Some(Speeds { list: vec![100, 25600], step: 50 });
    m.rates = vec![1, 2, 4, 8];
    m.lights = 2;
    m.memory = Some(Memory { list: vec![(1, true), (2, true)], now: 0, onboard: true, buttons: 7, size: 255, saved, edit });
    show(Content::new("Logitech").grid(), &m, &["G903 LIGHTSPEED".into(), "Logitech BRIO".into()], [0, 1, 0], None, 6400, &std::env::temp_dir().to_string_lossy())
}
/// A camera, the same.
pub fn sample_camera() -> Content {
    let names = ["G903 LIGHTSPEED".to_string(), "Logitech BRIO".to_string()];
    Camera::sample().show(devices(Content::new("Logitech").grid(), &names), &std::env::temp_dir().to_string_lossy(), device(&names, 1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_estimate_of_a_g903() {
        let mut m = Mouse::new(Unit::made_up("G903 LIGHTSPEED"));
        m.speeds = Some(Speeds { list: vec![100, 25600], step: 50 });
        m.rate = 1;
        let p = power(&m).unwrap();
        assert_eq!((p.total() * 10.0).round(), 150.0);
        // (an older sensor uses more)
        m.speeds = Some(Speeds { list: vec![200, 12000], step: 50 });
        assert!(power(&m).is_none());
    }
    #[test]
    fn speeds_are_ones_the_sensor_has() {
        let s = Speeds { list: vec![100, 25600], step: 50 };
        assert_eq!((s.nearest(1), s.nearest(824), s.nearest(826), s.nearest(u16::MAX)), (100, 800, 850, 25600));
        assert_eq!(Speeds { list: vec![400, 800, 1600], step: 0 }.nearest(1100), 800);
    }
    #[test]
    fn every_task_has_its_name() {
        assert!(TASKS.iter().all(|t| task(t.0) == crate::i18n::tr(t.1)));
    }
}
