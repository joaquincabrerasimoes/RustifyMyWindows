//! Dynamic Lighting, for everything or for one device. The values are the ones Windows' settings
//! write (SettingsHandlers_Lighting.dll) and its input service reads and draws. As there, a change
//! for everything is written to each device too.
use super::*;

#[link(name = "cfgmgr32", kind = "raw-dylib")]
extern "system" {
    fn CM_Locate_DevNodeW(dev: *mut u32, id: *const u16, flags: u32) -> u32;
    fn CM_Get_Parent(parent: *mut u32, dev: u32, flags: u32) -> u32;
    fn CM_Get_DevNode_PropertyW(dev: u32, key: *const PropKey, ty: *mut u32, buf: *mut u8, size: *mut u32, flags: u32) -> u32;
}
#[repr(C)]
struct PropKey {
    id: GUID,
    pid: u32,
}
const FRIENDLY: PropKey = PropKey { id: iid("a45c254e-df1c-4efd-8020-67d146a850e0"), pid: 14 };
const REPORTED: PropKey = PropKey { id: iid("540b947e-8b40-45bc-a8a2-6a0b894cbda2"), pid: 4 };

const EFFECTS: &[(u32, &str)] = &[(0, "Solid color"), (1, "Breathing"), (2, "Rainbow"), (4, "Wave"), (5, "Wheel"), (6, "Gradient")];
/// EffectMode's names, for the effects that have it.
fn directions(effect: u32) -> &'static [&'static str] {
    match effect {
        2 => &["Forward", "Reverse"],
        4 => &["Right", "Left", "Backward", "Forward", "Down", "Up", "Outward", "Inward"],
        5 => &["Clockwise", "Counterclockwise"],
        6 => &["Horizontal", "Forward", "Outward", "Vertical"],
        _ => &[],
    }
}

#[derive(Clone)]
struct Dev {
    /// Its key under Lighting\Devices.
    key: String,
    name: String,
}
/// "HID#VID_1#8&1&0#{class}" is the device HID\VID_1\8&1&0.
fn instance(key: &str) -> Option<String> {
    let v: Vec<&str> = key.split('#').collect();
    (v.len() >= 4 && v[..3].iter().all(|s| !s.is_empty())).then(|| v[..3].join("\\"))
}
/// The name of a device that is connected now.
fn name_of(id: &str) -> Option<String> {
    unsafe {
        let mut d = 0;
        if CM_Locate_DevNodeW(&mut d, wz(id).as_ptr(), 0 /*only if present*/) != 0 {
            return None;
        }
        let text = |d: u32, k: &PropKey| {
            let (mut t, mut b) = (0u32, [0u16; 256]);
            let mut n = 510;
            (CM_Get_DevNode_PropertyW(d, k, &mut t, b.as_mut_ptr() as *mut u8, &mut n, 0) == 0 && t == 0x12 /*DEVPROP_TYPE_STRING*/).then(|| from_wz(&b)).filter(|s| !s.trim().is_empty())
        };
        // the part that has the lights rarely has a name; what it is part of does
        for _ in 0..3 {
            if let Some(s) = text(d, &REPORTED).or_else(|| text(d, &FRIENDLY)) {
                return Some(s);
            }
            let mut up = 0;
            if CM_Get_Parent(&mut up, d, 0) != 0 {
                break;
            }
            d = up;
        }
        Some(tr!("Lighting device").into())
    }
}
fn device_keys() -> Vec<String> {
    Key::open(HKEY_CURRENT_USER, &format!("{LIGHTING}\\Devices"), 0).map(|k| k.subkeys().into_iter().map(|s| s.0).collect()).unwrap_or_default()
}
fn devices() -> Vec<Dev> {
    let mut v: Vec<Dev> = device_keys().into_iter().filter_map(|key| Some(Dev { name: name_of(&instance(&key)?)?, key })).collect();
    v.sort_by(|a, b| (&a.name, &a.key).cmp(&(&b.name, &b.key)));
    // two of the same get a number
    let names: Vec<String> = v.iter().map(|d| d.name.clone()).collect();
    for (i, d) in v.iter_mut().enumerate() {
        if names.iter().filter(|n| **n == names[i]).count() > 1 {
            d.name = format!("{} ({})", names[i], names[..i].iter().filter(|n| **n == names[i]).count() + 1);
        }
    }
    v
}
fn key_of(dev: &Option<String>) -> String {
    dev.as_ref().map_or(LIGHTING.to_string(), |d| format!("{LIGHTING}\\Devices\\{d}"))
}
/// A value of one device, or of everything and every device.
fn put(dev: &Option<String>, values: &[(&str, u32)]) -> bool {
    let mut keys = vec![key_of(dev)];
    if dev.is_none() {
        keys.extend(device_keys().into_iter().map(|d| key_of(&Some(d))));
    }
    keys.iter().all(|k| values.iter().all(|(n, v)| set_dword(k, n, *v)))
}

// ---- which app controls the lights: values "1", "2"... in order
fn providers(dev: &Option<String>) -> Vec<String> {
    let k = format!("{}\\Providers", key_of(dev));
    let mut v: Vec<(u32, String)> = reg_values(HKEY_CURRENT_USER, &k, false).into_iter().filter_map(|(n, s)| Some((n.parse().ok()?, s))).collect();
    v.sort();
    v.into_iter().map(|x| x.1).collect()
}
/// `list` in the order of `order`; what that doesn't have goes last, as it was.
fn reorder(list: &[String], order: &[String]) -> Vec<String> {
    let mut v = list.to_vec();
    v.sort_by_key(|p| order.iter().position(|o| o.eq_ignore_ascii_case(p)).unwrap_or(usize::MAX));
    v
}
fn set_providers(dev: &Option<String>, order: &[String]) -> bool {
    let write = |d: &Option<String>| {
        let k = format!("{}\\Providers", key_of(d));
        reorder(&providers(d), order).iter().enumerate().all(|(i, p)| reg_set_string(HKEY_CURRENT_USER, &k, &(i + 1).to_string(), p))
    };
    write(dev) && (dev.is_some() || device_keys().into_iter().all(|d| write(&Some(d))))
}
fn provider_name(p: &str) -> String {
    if p.eq_ignore_ascii_case("WindowsLighting") {
        return tr!("Windows' own effects").into();
    }
    // the name of a package: Publisher.App_hash
    let s = p.split(['_', '!']).next().unwrap_or(p);
    s.rsplit('.').next().filter(|s| !s.is_empty()).unwrap_or(p).to_string()
}

pub struct Lighting {
    list: Load<Vec<Dev>>,
    /// The device whose settings are shown; None = everything's.
    one: Option<Dev>,
}
const BACK: u32 = 1;
const DEVICE: u32 = 100;
impl Lighting {
    pub fn new(hwnd: HWND) -> Lighting {
        Lighting { list: Load::new(hwnd, devices), one: None }
    }
}
impl Sheet for Lighting {
    fn rows(&self) -> Vec<Row<'_>> {
        let g = self.list.get();
        let Some(list) = g.as_ref() else { return vec![Row::para(tr!("Loading..."))] };
        let web = Row::new(tr!("Learn more about Dynamic Lighting"), "", Kind::Nav(open("https://go.microsoft.com/fwlink/?linkid=2241372")));
        if list.is_empty() {
            return vec![Row::para(tr!("No device with Dynamic Lighting is connected. Its settings appear here when there is one.")), web];
        }
        let mut v = vec![];
        match &self.one {
            None => {
                v.push(Row::para(tr!("Choose a device to change only that one.")));
                for (i, d) in list.iter().enumerate() {
                    let on = dword(&key_of(&Some(d.key.clone())), "AmbientLightingEnabled", 1) != 0;
                    v.push(Row::new(&d.name, if on { tr!("On") } else { tr!("Off") }, Kind::Nav(Hot::Native(DEVICE + i as u32, false))));
                }
                v.push(Row::section(tr!("All devices")));
            }
            Some(d) => {
                v.push(Row::new(tr!("All devices"), tr!("Back to the settings of everything"), Kind::Nav(Hot::Native(BACK, false))));
                v.push(Row::section(&d.name));
            }
        }
        v.extend(settings(self.one.as_ref().map(|d| d.key.clone())));
        v.push(web);
        v
    }
    fn hit(&mut self, id: u32, hwnd: HWND, _x: i32, _y: i32) {
        self.one = if id == BACK { None } else { self.list.get().as_ref().and_then(|l| l.get(id.wrapping_sub(DEVICE) as usize).cloned()) };
        self.list.again(hwnd, devices);
    }
}
fn settings(dev: Option<String>) -> Vec<Row<'static>> {
    let k = key_of(&dev);
    let get = move |n: &str, def: u32| dword(&k, n, def);
    let switch = |name: &str, desc: &str, value: &'static str| {
        let (now, dev) = (get(value, 1) != 0, dev.clone());
        Row::switch(name, desc, move || now, move |on, h| save(h, put(&dev, &[(value, on as u32)])))
    };
    let range = |name: &str, value: &'static str, lo: f64, hi: f64, def: u32| {
        let (now, dev) = (get(value, def), dev.clone());
        Row::new(name, "", Kind::Range(lo, hi, Box::new(move || now as f64), Box::new(move |x, h| save(h, put(&dev, &[(value, x as u32)])))))
    };
    let one = dev.is_some();
    let mut v = vec![switch(if one { tr!("Use Dynamic Lighting on this device") } else { tr!("Use Dynamic Lighting on my devices") }, tr!("Set custom colors and effects"), "AmbientLightingEnabled")];
    if get("AmbientLightingEnabled", 1) == 0 {
        return v;
    }
    v.push(switch(tr!("Compatible apps in the foreground always control lighting"), "", "ControlledByForegroundApp"));
    let apps = providers(&dev);
    if apps.len() > 1 {
        v.push(Row::para(tr!("Background light control: the first of these apps that wants to controls the lights.")));
        for (i, a) in apps.iter().enumerate() {
            let (name, desc) = (provider_name(a), tf!("Number {0}", i + 1));
            if i == 0 {
                v.push(Row::draw(move |p| {
                    p.set_row(&name, &desc, 1, Ctl::None, true, &|_| Hot::Native(0, false), None);
                }));
                continue;
            }
            let (dev, mut order) = (dev.clone(), apps.clone());
            order.swap(i, i - 1);
            v.push(Row::button(&name, &desc, tr!("Move up"), move |h| save(h, set_providers(&dev, &order))).sub());
        }
    }
    // 0 is read as full
    v.push(range(tr!("Brightness"), tr!("Brightness"), 1.0, 100.0, 100));
    let effect = match get("EffectType", 0) {
        3 => 2,
        e => e.min(6),
    };
    let names: Vec<&str> = EFFECTS.iter().map(|e| e.1).collect();
    let d = dev.clone();
    v.push(Row::pick(tr!("Effects"), tr!("Choose color themes and effects for your devices"), &names, move || EFFECTS.iter().position(|e| e.0 == effect), move |i, h| save(h, put(&d, &[("EffectType", EFFECTS[i].0), ("EffectMode", 0)]))));
    if matches!(effect, 1 | 2 | 4 | 5) {
        v.push(range(tr!("Effect speed"), tr!("Speed"), 1.0, 10.0, 5).sub());
    }
    let modes = directions(effect);
    if !modes.is_empty() {
        let (now, d) = (get("EffectMode", 0) as usize, dev.clone());
        v.push(Row::pick(tr!("Direction"), "", modes, move || Some(now), move |i, h| save(h, put(&d, &[("EffectMode", i as u32)]))).sub());
    }
    if effect != 2 {
        v.push(switch(tr!("Match my Windows accent color"), "", "UseSystemAccentColor").sub());
        let own = get("UseSystemAccentColor", 1) == 0;
        for (name, value, show) in [(tr!("Main color"), "Color", own), (tr!("Secondary color"), "Color2", effect > 2)] {
            if show {
                let (c, d) = (get(value, 0xffff_ffff) & 0xff_ffff, dev.clone());
                v.push(Row::button(name, &format!("#{:06X}", swap(c)), tr!("View colors"), move |h| {
                    if let Some(c) = pick_color(h, c) {
                        save(h, put(&d, &[(value, 0xff00_0000 | c)]));
                    }
                }).sub());
            }
        }
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn lighting_texts() {
        assert_eq!(instance("HID#VID_046D&PID_C33C#8&1c074956&0&0000#{4d1e55b2-f16f-11cf-88cb-001111000030}").unwrap(), r"HID\VID_046D&PID_C33C\8&1c074956&0&0000");
        assert!(instance("HID#VID").is_none());
        let s = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(reorder(&s(&["WindowsLighting", "x", "B"]), &s(&["b", "WindowsLighting"])), s(&["B", "WindowsLighting", "x"]));
        assert_eq!(provider_name("Vendor.LightApp_8wekyb3d8bbwe!App"), "LightApp");
        assert_eq!(directions(4).len(), 8);
    }
}
