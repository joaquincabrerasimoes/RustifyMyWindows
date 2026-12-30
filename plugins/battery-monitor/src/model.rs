use std::collections::HashSet;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum DeviceKind {
    #[default]
    Other,
    Mouse,
    Headset,
    Keyboard,
    Gamepad,
    Phone,
    Microphone,
    Speaker,
    Touchpad,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum BatteryBand { #[default] Unreported, Normal, Low, Critical }

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum BatteryOutcome {
    #[default] Unspecified, Reported, NoResponse,
    Unavailable, QueryFailed, InvalidResponse,
}

#[derive(Clone, Debug, Default)]
pub struct BatteryComponent {
    pub name: String, pub percent: Option<u8>, pub charging: bool, pub full: bool,
}

#[derive(Clone, Debug)]
pub struct DeviceStatus {
    pub key: String,
    pub name: String,
    pub via: String,
    pub kind: DeviceKind,
    pub percent: Option<u8>,
    pub charging: bool,
    pub full: bool,
    pub asleep: bool,
    pub connected: bool,
    pub vid: u16,
    pub pid: u16,
    pub grace_sec: u32,
    pub detail: String,
    pub level_text: String,
    /// The device only says one of a few levels: `level_text` is that one, and `percent` stands for it.
    pub coarse: bool,
    pub note: String,
    pub millivolts: u16,
    pub percent_from_voltage: bool,
    pub charge_curve: u8,
    pub unsupported: bool,
    pub batteries: Vec<BatteryComponent>,
    pub has_capacity: bool,
    pub design_capacity_mwh: u32,
    pub full_charge_capacity_mwh: u32,
    pub bt_container: String,
    pub show_last_battery_offline: bool,
    pub retry_after_ms: u32,
    pub battery_band: BatteryBand,
    pub charge_known: bool,
    pub raw_report_policy: bool,
    pub outcome: BatteryOutcome,
    pub cache_identity: String,
    pub transport_id: String,
    pub transport_slot: i32,
    pub logical_identity: String,
    pub report_tick: u64,
    pub report_utc: String,
    pub report_seconds: i64,
}

impl DeviceStatus {
    pub fn new(key: &str, name: &str, via: &str, kind: DeviceKind) -> Self {
        Self {
            key: key.into(), name: name.into(), via: via.into(), kind,
            percent: None, charging: false, full: false, asleep: false,
            connected: true, vid: 0, pid: 0, grace_sec: 0,
            detail: String::new(), level_text: String::new(), coarse: false, note: String::new(),
            millivolts: 0, percent_from_voltage: false, charge_curve: 0,
            unsupported: false, batteries: Vec::new(), has_capacity: false, design_capacity_mwh: 0,
            full_charge_capacity_mwh: 0, bt_container: String::new(),
            show_last_battery_offline: false, retry_after_ms: 0,
            battery_band: BatteryBand::Unreported, charge_known: false,
            raw_report_policy: false, outcome: BatteryOutcome::Unspecified,
            cache_identity: String::new(), transport_id: String::new(), transport_slot: -1,
            logical_identity: String::new(), report_tick: 0,
            report_utc: String::new(), report_seconds: 0,
        }
    }
    pub fn fully_charged(&self) -> bool {
        self.full || (!self.charge_known && self.charging && self.percent == Some(100))
    }
    pub fn power_pending(&self) -> bool {
        self.battery_band != BatteryBand::Unreported && !self.charge_known
    }
    pub fn on_external_power(&self) -> bool { self.charging || self.full }
    pub fn battery_warning(&self) -> Option<&'static str> {
        if !self.connected || self.asleep || self.percent.is_none() || !self.charge_known || self.on_external_power() { return None }
        match self.battery_band {
            BatteryBand::Critical => Some(tr!("Battery critically low")),
            BatteryBand::Low => Some(tr!("Low battery")),
            _ => None,
        }
    }
}

pub fn dedupe_by_key(devices: Vec<DeviceStatus>) -> Vec<DeviceStatus> {
    let mut seen = HashSet::new();
    devices.into_iter().filter(|s| seen.insert(s.key.clone())).collect()
}
