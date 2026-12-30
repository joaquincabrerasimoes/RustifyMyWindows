use crate::hid::{self, HidColl};
use crate::model::{dedupe_by_key, BatteryOutcome, DeviceStatus};
use crate::reader;
use crate::trace;
use crate::util::hex4;
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashSet};

/// What Windows lists as HID, which is where most devices are found.
fn collections() -> Vec<HidColl> {
    const STEP: &str = "hid_list";
    if !reader::step(STEP) {
        return vec![];
    }
    let Ok(all) = std::panic::catch_unwind(hid::enumerate_inventory) else {
        reader::info(STEP, "failed");
        return vec![];
    };
    let ids: BTreeSet<String> = all.colls.iter().map(|c| format!("{}:{}", hex4(c.vid), hex4(c.pid))).collect();
    let ids: Vec<String> = ids.into_iter().collect();
    reader::info(STEP, &format!("{} collections{}, of {}", all.colls.len(), if all.complete { "" } else { " (not all)" }, ids.join(" ")));
    all.colls
}

pub struct PollContext {
    pub colls: Vec<HidColl>,
    claimed: HashSet<(u16, u16)>,
    pub bt_containers: HashSet<String>,
    pub seen_before: Option<HashSet<String>>,
    looked_up: RefCell<HashSet<(u16, u16)>>,
    pub transport_outcomes: BTreeMap<String, BatteryOutcome>,
    pub slot_outcomes: BTreeMap<(String, i32), BatteryOutcome>,
    pub out: Vec<DeviceStatus>,
}

impl PollContext {
    pub fn new() -> Self { Self { colls: collections(), claimed: HashSet::new(), bt_containers: HashSet::new(), seen_before: None, looked_up: RefCell::new(HashSet::new()), transport_outcomes: BTreeMap::new(), slot_outcomes: BTreeMap::new(), out: Vec::new() } }
    pub fn is_claimed(&self, vid: u16, pid: u16) -> bool { self.claimed.contains(&(vid, pid)) }
    pub fn claim(&mut self, vid: u16, pid: u16) {
        trace::claimed(vid, pid);
        self.claimed.insert((vid, pid));
    }
    pub fn seen_before(&self, key: &str) -> bool { self.seen_before.as_ref().is_some_and(|s| s.contains(key)) }
    pub fn looked_up(&self, vid: u16, pid: u16) -> bool { self.looked_up.borrow().contains(&(vid, pid)) }
    pub fn stable_key(&self, base: &str) -> String {
        if !self.out.iter().any(|s| s.connected && s.key == base) { return base.into() }
        for n in 2.. {
            let key = format!("{base}#{n}");
            if !self.out.iter().any(|s| s.connected && s.key == key) { return key }
        }
        unreachable!()
    }
    pub fn find(&self, vid: u16, pid: u16, predicate: impl Fn(&HidColl) -> bool) -> Vec<&HidColl> {
        let result: Vec<_> = self.colls.iter().filter(|c| c.vid == vid && c.pid == pid && predicate(c)).collect();
        if !result.is_empty() {
            trace::matched(vid, pid);
            self.looked_up.borrow_mut().insert((vid, pid));
        }
        result
    }
    pub fn add(&mut self, mut status: DeviceStatus, vid: u16, pid: u16) {
        if status.vid == 0 { status.vid = vid }
        if status.pid == 0 { status.pid = pid }
        self.out.push(status);
        self.claim(vid, pid);
    }
    pub fn products(&self, vid: u16) -> Vec<(u16, u16)> {
        self.colls.iter().filter(|c| c.vid == vid && !self.is_claimed(c.vid, c.pid))
            .map(|c| (c.vid, c.pid)).collect::<BTreeSet<_>>().into_iter().collect()
    }
}

/// One driver. One that panics must not take the others with it (one that crashes: reader.rs). (Not inlined, and
/// through a pointer the compiler can't see through: all the drivers in one function take it many minutes.)
#[inline(never)]
fn driver(name: &'static str, f: fn(&mut PollContext), ctx: &mut PollContext, failed: &mut dyn FnMut(&'static str), found: &mut dyn FnMut(&'static str, &DeviceStatus)) {
    if !reader::step(name) {
        trace::other(name, || "left out: it ended the reading before".into());
        return;
    }
    trace::driver(name);
    let f = std::hint::black_box(f);
    let before = ctx.out.len();
    if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(ctx))).is_err() {
        failed(name);
        trace::other(name, || "failed while it read: what it found until then counts".into());
    }
    for i in before..ctx.out.len() {
        trace::found(i);
        // (of two with the same key the first one counts)
        if !ctx.out[..i].iter().any(|s| s.key == ctx.out[i].key) {
            found(name, &ctx.out[i]);
        }
    }
}

/// Every driver, in the order of the original program: the ones of a vendor go first and claim the devices they
/// know, the generic ones then only look at what is left. `known`: the keys of the devices seen before. `failed`: a
/// driver panicked. `found`: a device, with the driver that knows it.
pub fn poll_all(known: HashSet<String>, failed: &mut dyn FnMut(&'static str), found: &mut dyn FnMut(&'static str, &DeviceStatus)) -> Vec<DeviceStatus> {
    let mut ctx = PollContext::new();
    ctx.seen_before = Some(known);
    {
        macro_rules! run {
            ($file:ident::$f:ident) => {
                driver(stringify!($f), crate::drivers::$file::$f, &mut ctx, failed, found);
            };
        }
        run!(sinowealth_receiver::poll_sinowealth_receiver);
        run!(glorious::poll_glorious);
        run!(glorious_model_i2::poll_glorious_model_i2); // Model I 2 Wireless: passive frames on 093A:821D, no query
        run!(aula::poll_aula); // before Kysona (shares the 3554 vendor id) and SONiX (shares 05AC:024F)
        run!(aula_mouse::poll_aula_mouse);
        run!(aula_headset::poll_aula_headset);
        run!(eweadn::poll_eweadn); // BeiYing mice: EWEADN S9 on 372E:1026/1033/103D/1055 receivers or 1027/1029/105E/108D cables, RK M3 on 1019 / 102A, RK MG5 on 103F (AULA keeps 106C)
        run!(dareu::poll_dareu);
        run!(piao::poll_piao); // IPI PIAO mouse on 372E:1014 receiver (and wired 1015/1028/1056)
        run!(zenith::poll_zenith);
        run!(darmoshark::poll_darmoshark);
        run!(darmoshark::poll_darmoshark_nrf);
        run!(darmoshark::poll_waizowl_ogm);
        run!(atk_serial::poll_atk_serial); // before Kysona, which shares the ATK vendor id
        run!(atk_mercury::poll_atk_mercury); // before Kysona, which must not send mouse queries to the Mercury receiver
        run!(atk_keyboard::poll_atk_keyboard);
        run!(redragon_evision::poll_redragon_evision);
        run!(pulsar::poll_pulsar); // before Kysona, which also scans the 3710 vendor id
        run!(atk_bitmouse::poll_atk_bitmouse); // before Kysona, which would probe the NK dongle with the wrong protocol
        run!(chimera::poll_chimera); // Chimera V2 mouse (3554:F512), before Kysona which shares the 3554 vendor id
        run!(hub_5565_headsets::poll_hub5565_headsets); // ATK N9 V2 headsets (373B), before Kysona, which would send them mouse frames
        run!(hecate_g5m_pro::poll_hecate_g5m_pro);
        run!(kysona::poll_kysona);
        run!(keychron::poll_keychron);
        run!(ichip_keyboard::poll_ichip_keyboard);
        run!(cherry::poll_cherry);
        run!(nuphy::poll_nuphy);
        run!(wobkey::poll_wobkey);
        run!(nuphy_halo96::poll_nuphy_halo96);
        run!(crociris::poll_crociris);
        run!(xiberia::poll_xiberia);
        run!(arbiter::poll_arbiter); // before Lamzu, which shares the 373E vendor id
        run!(lamzu::poll_lamzu);
        run!(endgame::poll_endgame);
        run!(endgame_we::poll_endgame_we);
        run!(vaxee::poll_vaxee);
        run!(wlmouse::poll_wlmouse);
        run!(finalmouse::poll_finalmouse);
        run!(scyrox::poll_scyrox);
        run!(pwnage::poll_pwnage); // PUC Pro Symm 3 Wireless Mouse (3662:2012), read-only report 08 battery query
        run!(ninjutso::poll_ninjutso);
        run!(sprime::poll_sprime);
        run!(rawm::poll_rawm);
        run!(bloody::poll_bloody);
        run!(akko::poll_akko);
        run!(akko_keyboard::poll_akko_keyboard);
        run!(rongyuan::poll_rongyuan);
        run!(ajazz_aula_receivers::poll_vgn_turbo); // VGN Dragonfly Turbo (391D kc2), before the VGN client
        run!(vgn_client::poll_vgn_client); // VGN: after the drivers that already claim VGN ids (320F ATK keyboards, 3554 Kysona/AULA, 3151 Rongyuan)
        run!(ajazz_aula_receivers::poll_aula_f99_max); // before SONiX: the F99 MAX shares 05AC:024F but answers a different query
        run!(sonix::poll_sonix);
        run!(ajazz_aula_receivers::poll_sonix_fefc);
        run!(ajazz_aula_receivers::poll_ajazz_aj200p);
        run!(hecate_mojhon::poll_hecate_g5);
        run!(fnatic_eweadn_x23::poll_fnatic);
        run!(fnatic_eweadn_x23::poll_eweadn_x23);
        run!(via_dongle::poll_via_dongle);
        run!(semico::poll_semico);
        run!(ajazz_ak992::poll_ajazz_ak992);
        run!(sony_inzone::poll_sony_inzone);
        run!(playstation_link::poll_playstation_link);
        run!(fractal::poll_fractal);
        run!(jabra::poll_jabra);
        run!(jbl::poll_jbl);
        run!(ikf::poll_ikf);
        run!(rog::poll_rog);
        run!(zowie::poll_zowie);
        run!(royal_kludge::poll_royal_kludge);
        run!(mchose::poll_mchose);
        run!(mchose_a5::poll_mchose_a5);
        run!(rapoo::poll_rapoo);
        run!(areson::poll_areson);
        run!(mchose_g3::poll_mchose_g3);
        run!(msi::poll_msi);
        run!(machenike::poll_machenike); // before Ajazz in PollMiscMice, which shares the L7's 248A vendor id
        run!(niceboy::poll_niceboy); // exact 248A:FA02 match, also before the Ajazz / Delux pollers
        run!(mchose_modern::poll_mchose_modern);
        run!(xiaomi::poll_xiaomi); // exact Xiaomi 2717:50FC match
        run!(mchose_headset::poll_mchose_headset);
        run!(mchose_v9pro::poll_mchose_v9_pro);
        run!(mchose_v9turbo::poll_mchose_v9_turbo); // V9 Turbo family: bare frame, not the MC one above
        run!(vgn::poll_vgn);
        run!(mchose_keyboard::poll_mchose_keyboard); // 3837:3033 receiver, before the generic fallbacks
        run!(misc_mice::poll_misc_mice);
        run!(fantech::poll_fantech);
        run!(raigor::poll_raigor);
        run!(dexp::poll_dexp); // exact 32C2:0027 match
        run!(gamebooster::poll_gamebooster); // exact 36A4 / B6A4:4000 / 4001 match
        run!(solakaka::poll_solakaka); // exact ELAN 04F3:026E / 026F match
        run!(razer_headset::poll_razer_headsets); // before the generic Razer driver, which shares the vendor id
        run!(razer_kraken_v3pro::poll_razer_kraken_v3_pro); // likewise
        run!(barracuda_pro::poll_barracuda_pro); // before the generic Razer driver as well
        run!(hyperx::poll_hyperx);
        run!(logitech_g435_0adf::poll_logitech_g435); // before the HID++ driver, which shares the vendor id
        run!(logitech_g435_0acb::poll_logitech_g435_acb); // likewise
        run!(graphite::poll_graphite); // same 4C4A:4155 receiver as the G435; claims only when the headset answers
        run!(logitech_g435_jieli::poll_logitech_g435_jieli);
        run!(logitech_g735::poll_logitech_g735); // likewise
        run!(logitech_centurion::poll_logitech_centurion); // likewise
        run!(logitech_centurion::poll_logitech_g321); // likewise
        run!(astro::poll_astro);
        run!(logitech::poll_logitech);
        run!(razer::poll_razer);
        run!(steelseries_elite::poll_steelseries_elite);
        run!(steelseries_elite::poll_steelseries_omni);
        run!(steelseries::poll_steelseries);
        run!(audeze::poll_audeze);
        run!(endorfy::poll_endorfy);
        run!(turtlebeach::poll_turtle_beach);
        run!(roccat::poll_roccat);
        run!(akg::poll_akg);
        run!(nzxt::poll_nzxt);
        run!(plantronics::poll_plantronics);
        run!(scuf::poll_scuf);
        run!(corsair::poll_corsair);
        run!(coolermaster::poll_cooler_master);
        run!(playstation::poll_playstation);
        run!(switch_pro::poll_switch_pro);
        run!(steam_controller::poll_steam_controller);
        run!(gamesir::poll_gamesir);
        run!(flydigi::poll_flydigi);
        run!(gamesir::poll_gamesir_cyclone);
        run!(gamesir_sapjoy::poll_gamesir_sapjoy); // Tarantula Pro / NovaPro: SAPJoy device info on FF A0 (Nova and Cyclone 2 above keep their ids)
        run!(gamesir_ble::poll_gamesir_ble); // Cyclone Pro: battery over BLE; claims its dongle before the XInput fallback
        run!(eightbitdo::poll_8bitdo);
        run!(beitong::poll_beitong); // before the XInput fallback, which only sees the receiver as wired
        run!(hecate_mojhon::poll_mojhon); // likewise
        run!(sony_pulse3d::poll_sony_pulse3d);
        run!(airpods::poll_airpods); // before the Bluetooth fallback, which has no level for AirPods
        run!(phonelink::poll_phone_link);
        run!(galaxy_buds::poll_galaxy_buds); // before the Bluetooth fallback, which skips devices already listed by name
        run!(nothing_ear::poll_nothing_ear); // before the Bluetooth fallback, which skips devices already listed by name
        run!(sony_headphones::poll_sony_headphones); // before the Bluetooth fallback, which skips devices already listed by name
        run!(moto_buds::poll_moto_buds); // likewise
        run!(marshall::poll_marshall); // EMBERTON II: Windows has no level for it; before the Bluetooth fallback as well
        run!(soundcore::poll_soundcore); // before the Bluetooth fallback: works even with Hands-Free AG disabled
        run!(moondrop::poll_moondrop);
        run!(darkrim::poll_darkrim);
        run!(zhuaudio::poll_zhu_audio);
        run!(alienware::poll_alienware);
        run!(maono::poll_maono); // MAONO PD200W receiver (352F:040E), experimental battery query
        run!(pressplay_icarus::poll_pressplay_icarus);
        run!(ml903_nearlink::poll_ml903_nearlink);
        run!(zebronics::poll_zebronics); // the original only had it on Linux; the same read-only feature report
        run!(known_receivers::poll_known_receivers); // after the vendor drivers: exact ids that use a shared protocol
        run!(hid_battery_class::poll_hid_battery_class);
        run!(headsetcontrol::poll_headset_control);
        run!(jbl_speaker::poll_jbl_speaker); // before the Bluetooth fallback, which skips devices already listed by name
        run!(generic::poll_bluetooth); // before the generic HID check: Windows' own level wins for the same device
        run!(generic::poll_generic_hid);
        run!(autodetect::poll_auto_detect); // after every vendor driver and the standard battery check: shared protocol families
        run!(armorx::poll_armorx); // claims 045E:0B12 so the Xbox fallback skips the dongle's fake "Full" (PR #145)
        run!(xinput::poll_xinput);
        run!(unsupported::poll_unsupported); // menu only: "No battery info"
    }
    trace::report(&ctx);
    dedupe_by_key(ctx.out)
}
