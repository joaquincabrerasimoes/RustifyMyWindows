# Battery Monitor porting ledger

Every source file and ordered poll of the original. "Ported and compared": written from the original and then compared with it line by line by somebody else; no device was at hand to try them.

That comparison can't see what the original takes from Windows' own headers: the structures, constants and places in the interfaces were declared by hand here, and some were wrong until 0.2.2-alpha (`HIDP_CAPS` had the order of the original's stand-in for Linux, so no driver that looks for a usage page found its device). They were then checked against the Windows SDK. A new one has to be checked there too, not against the original, and gets a `const` assertion of its offsets when it isn't plain.

## Driver files

| Original file | Devices or role | State |
|---|---|---|
| airpods_aap.cpp | Protocol helper for airpods aap | ported and compared with the original; not tried with a device |
| airpods_aap.h | Protocol, model, or helper for airpods aap | ported and compared with the original; not tried with a device |
| airpods_protocol.h | Protocol, model, or helper for airpods protocol | ported and compared with the original; not tried with a device |
| airpods.cpp | PollAirPods | ported and compared with the original; not tried with a device |
| ajazz_ak992.cpp | PollAjazzAk992; AJAZZ AK992 | ported and compared with the original; not tried with a device |
| ajazz_aula_receivers.cpp | PollAjazzAj200p, PollSonixFefc, PollAulaF99Max, PollVgnTurbo; AJAZZ AJ200 mouse, AULA F99 MAX | ported and compared with the original; not tried with a device |
| akg.cpp | PollAkg; AKG N9 Hybrid | ported and compared with the original; not tried with a device |
| akko_keyboard.cpp | PollAkkoKeyboard | ported and compared with the original; not tried with a device |
| akko.cpp | PollAkko | ported and compared with the original; not tried with a device |
| alienware.cpp | PollAlienware | ported and compared with the original; not tried with a device |
| arbiter.cpp | PollArbiter | ported and compared with the original; not tried with a device |
| ardor_fury_v2_protocol.h | Protocol, model, or helper for ardor fury v2 protocol | ported and compared with the original; not tried with a device |
| areson.cpp | PollAreson | ported and compared with the original; not tried with a device |
| armorx_trend.h | Protocol, model, or helper for armorx trend | ported and compared with the original; not tried with a device |
| armorx.cpp | PollArmorX; Armor X Pro | ported and compared with the original; not tried with a device |
| ask.h | Protocol, model, or helper for ask | ported and compared with the original; not tried with a device |
| astro.cpp | PollLegacyCollection, PollAstro | ported and compared with the original; not tried with a device |
| atk_bitmouse.cpp | PollZero, PollNano8k, PollAtkBitmouse; ATK Zero, ATK 8K Nano mouse | ported and compared with the original; not tried with a device |
| atk_keyboard.cpp | PollZ87Model, PollZ87, PollAtkKeyboard | ported and compared with the original; not tried with a device |
| atk_mercury.cpp | PollAtkMercury; ATK Mercury I / M1 | ported and compared with the original; not tried with a device |
| atk_serial.cpp | PollAtkSerial | ported and compared with the original; not tried with a device |
| audeze.cpp | PollAudeze | ported and compared with the original; not tried with a device |
| aula_headset.cpp | PollAulaHeadset; AULA A7Pro | ported and compared with the original; not tried with a device |
| aula_mouse_protocol.h | Protocol, model, or helper for aula mouse protocol | ported and compared with the original; not tried with a device |
| aula_mouse.cpp | PollAulaMouse | ported and compared with the original; not tried with a device |
| aula.cpp | PollSc580, PollAula; AULA SC580, AULA wireless keyboard | ported and compared with the original; not tried with a device |
| autodetect_policy.h | Protocol, model, or helper for autodetect policy | ported and compared with the original; not tried with a device |
| autodetect.cpp | PollAutoDetect | ported and compared with the original; not tried with a device |
| barracuda_pro.cpp | PollBarracudaPro; Razer Barracuda Pro | ported and compared with the original; not tried with a device |
| battery_report.h | Protocol, model, or helper for battery report | ported and compared with the original; not tried with a device |
| battery_sanity.h | Protocol, model, or helper for battery sanity | ported and compared with the original; not tried with a device |
| beitong.cpp | PollBeitong | ported and compared with the original; not tried with a device |
| ble_adverts.cpp | Protocol helper for ble adverts | ported and compared with the original; not tried with a device |
| ble_adverts.h | Protocol, model, or helper for ble adverts | ported and compared with the original; not tried with a device |
| bloody_protocol.h | Protocol, model, or helper for bloody protocol | ported and compared with the original; not tried with a device |
| bloody.cpp | PollProduct, PollBloody | ported and compared with the original; not tried with a device |
| bluetooth_identity.h | Protocol, model, or helper for bluetooth identity | ported and compared with the original; not tried with a device |
| bt_session_gate.h | Protocol, model, or helper for bt session gate | ported and compared with the original; not tried with a device |
| cherry.cpp | PollCherryXtrfy, PollCherryKeyboard, PollCherry; Cherry XTRFY wireless mouse | ported and compared with the original; not tried with a device |
| chimera.cpp | PollChimera; Chimera V2 | ported and compared with the original; not tried with a device |
| CMakeLists.txt | Original C++ build configuration | not needed: Cargo.toml replaces it |
| coolermaster.cpp | PollCoolerMaster | ported and compared with the original; not tried with a device |
| corsair.cpp | PollVoid, PollCorsairCompx, PollCorsair; Corsair wireless headset, Corsair wireless device, Corsair wireless mouse, Corsair wireless keyboard | ported and compared with the original; not tried with a device |
| crociris.cpp | PollCrociris; CROCIRIS X7 | ported and compared with the original; not tried with a device |
| dareu.cpp | PollDareuTogran, PollDareuA84, PollDareuA950Wing, PollDareu; DAREU A84, DAREU A950 Wing | ported and compared with the original; not tried with a device |
| darkrim.cpp | PollDarkrim; DARKRIM SHADOW | ported and compared with the original; not tried with a device |
| darmoshark.cpp | PollModel, PollDarmoshark, PollDarmosharkNrf, PollWaizowlOgm; WAIZOWL OGM Wireless | ported and compared with the original; not tried with a device |
| dexp.cpp | PollDexp; DEXP GS Flare | ported and compared with the original; not tried with a device |
| drivers.h | PollContext and driver declarations | ported and compared with the original; not tried with a device |
| eightbitdo.cpp | PollVendorCollection, PollDInputGamepad, PollKeyboard, PollKeyboards, Poll8BitDo | ported and compared with the original; not tried with a device |
| endgame_we.cpp | PollEndgameWe; Endgame Gear XM2we | ported and compared with the original; not tried with a device |
| endgame.cpp | PollEndgame | ported and compared with the original; not tried with a device |
| endorfy.cpp | PollEndorfy; ENDORFY LIV Plus Wireless, ENDORFY Celeris 1800, ENDORFY Viro Wireless | ported and compared with the original; not tried with a device |
| event_decoders.cpp | Protocol helper for event decoders | not needed: it only makes a change show sooner; devices are read at intervals, and when one comes or goes |
| event_decoders.h | Protocol, model, or helper for event decoders | not needed: it only makes a change show sooner; devices are read at intervals, and when one comes or goes |
| eweadn.cpp | PollVendor, PollEweadn | ported and compared with the original; not tried with a device |
| family_readers.h | Protocol, model, or helper for family readers | ported and compared with the original; not tried with a device |
| fantech.cpp | PollFantech | ported and compared with the original; not tried with a device |
| fastpair_stream.h | Protocol, model, or helper for fastpair stream | ported and compared with the original; not tried with a device |
| fastpair.cpp | Protocol helper for fastpair | ported and compared with the original; not tried with a device |
| finalmouse.cpp | PollFinalmouse | ported and compared with the original; not tried with a device |
| flydigi.cpp | PollModel, PollFlydigi | ported and compared with the original; not tried with a device |
| fnatic_eweadn_x23.cpp | PollFnatic, PollEweadnX23; FNATIC BOLT, EWEADN X23 Pro | ported and compared with the original; not tried with a device |
| fractal.cpp | PollFractal; Fractal Scape | ported and compared with the original; not tried with a device |
| g435_estimate.h | Protocol, model, or helper for g435 estimate | ported and compared with the original; not tried with a device |
| galaxy_buds_protocol.h | Protocol, model, or helper for galaxy buds protocol | ported and compared with the original; not tried with a device |
| galaxy_buds.cpp | PollGalaxyBuds | ported and compared with the original; not tried with a device |
| gamebooster.cpp | PollGamebooster | ported and compared with the original; not tried with a device |
| gamesir_ble_protocol.h | Protocol, model, or helper for gamesir ble protocol | ported and compared with the original; not tried with a device |
| gamesir_ble.cpp | PollUnpairedG8, PollGameSirBle; GameSir G8+ | ported and compared with the original; not tried with a device |
| gamesir_sapjoy_protocol.cpp | Protocol helper for gamesir sapjoy protocol | ported and compared with the original; not tried with a device |
| gamesir_sapjoy_protocol.h | Protocol, model, or helper for gamesir sapjoy protocol | ported and compared with the original; not tried with a device |
| gamesir_sapjoy.cpp | PollGameSirSapjoy | ported and compared with the original; not tried with a device |
| gamesir.cpp | PollCyclone3, PollGameSir, PollGameSirCyclone | ported and compared with the original; not tried with a device |
| generic.cpp | PollGenericHid, PollBluetooth; Wireless device, Bluetooth device, Marshall Major IV | ported and compared with the original; not tried with a device |
| glorious_model_i2_protocol.h | Report 06 FB battery frame parser for the Glorious Model I 2 family | ported and compared with the original; not tried with a device |
| glorious_model_i2.cpp | Model I 2, O 2, D 2 and O 2 Mini Wireless receiver listeners; cable 093A:821A | ported and compared with the original; not tried with a device |
| glorious.cpp | Glorious, Hitscan, G-Wolves, WLMouse YING; complete PID names and wired IDs | ported and compared with the original; not tried with a device |
| graphite.cpp | PollGraphite; IO Graphite 2 Pro Wireless | ported and compared with the original; not tried with a device |
| headset_chips.cpp | Protocol helper for headset chips | ported and compared with the original; not tried with a device |
| headset_chips.h | Protocol, model, or helper for headset chips | ported and compared with the original; not tried with a device |
| headsetcontrol.cpp | PollHeadsetControl | ported and compared, without changing the settings of a headset (this plugin only reads) |
| headsetcontrol.h | Protocol, model, or helper for headsetcontrol | ported and compared with the original; not tried with a device |
| hecate_g5m_pro.cpp | PollHecateG5mPro; HECATE G5M PRO Dual 8K | ported and compared with the original; not tried with a device |
| hecate_g5m_pro.h | Protocol, model, or helper for hecate g5m pro | ported and compared with the original; not tried with a device |
| hecate_mojhon.cpp | PollHecateG5, PollMojhonPad, PollMojhon; HECATE G5 Max | ported and compared with the original; not tried with a device |
| hid_battery_class.cpp | PollHidBatteryClass | ported and compared with the original; not tried with a device |
| hidpp_events.h | Protocol, model, or helper for hidpp events | ported and compared with the original; not tried with a device |
| huawei_freebuds_protocol.h | Protocol, model, or helper for huawei freebuds protocol | ported and compared with the original; not tried with a device |
| huawei_freebuds.cpp | Protocol helper for huawei freebuds | ported and compared with the original; not tried with a device |
| hub_5565_headsets.cpp | PollHub5565Headsets | ported and compared with the original; not tried with a device |
| hyperx_stinger2_gate.h | Protocol, model, or helper for hyperx stinger2 gate | ported and compared with the original; not tried with a device |
| hyperx.cpp | PollStinger2, PollHyperX | ported and compared with the original; not tried with a device. Not in the original: an old Stinger Core reply is never taken for "off" (reply layout measured by an owner of 0951:170B, nogenuity issue 6); full charge of Cloud II, Cloud III and Cloud Flight S; the ids 03F0:1718 and 0951:0B92 (Cloud II Wireless) and 03F0:1743 and 1765 (Cloud Alpha Wireless), listed by PeriControl and HyperHeadset, whose collections nobody has confirmed |
| ichip_keyboard.cpp | PollIChipKeyboard | ported and compared with the original; not tried with a device |
| ikf_protocol.h | Protocol, model, or helper for ikf protocol | ported and compared with the original; not tried with a device |
| ikf.cpp | PollIkf | ported and compared with the original; not tried with a device |
| incott_protocol.h | Protocol, model, or helper for incott protocol | ported and compared with the original; not tried with a device |
| jabra.cpp | PollJabra | ported and compared with the original; not tried with a device |
| jbl_speaker_protocol.h | Protocol, model, or helper for jbl speaker protocol | ported and compared with the original; not tried with a device |
| jbl_speaker.cpp | PollJblSpeaker | ported and compared with the original; not tried with a device |
| jbl.cpp | PollHidv1, PollJbl | ported and compared with the original; not tried with a device |
| keychron.cpp | PollKeychronLinkKeyboard, PollNape, PollLegacyDevice, PollLegacy, PollUltraLink, PollBm25, PollUltraKeyboard, PollKeychron; Keychron Nape Pro, Keychron M5, Keychron G6 HE 8K | ported and compared with the original; not tried with a device |
| known_receivers.cpp | PollKnownReceivers | ported and compared with the original; not tried with a device |
| kysona_hide.h | Protocol, model, or helper for kysona hide | ported and compared with the original; not tried with a device |
| kysona_not_compx.h | Protocol, model, or helper for kysona not compx | ported and compared with the original; not tried with a device |
| kysona.cpp | PollKysona | ported and compared with the original; not tried with a device |
| lamzu.cpp | PollLamzu | ported and compared with the original; not tried with a device |
| logitech_centurion.cpp | PollLogitechCenturion, PollLogitechG321; Logitech G321 LIGHTSPEED | ported and compared with the original; not tried with a device |
| logitech_events.cpp | Protocol helper for logitech events | not needed: it only makes a change show sooner; devices are read at intervals, and when one comes or goes |
| logitech_g435_0acb.cpp | PollG435Acb, PollLogitechG435Acb; Logitech G435 | ported and compared with the original; not tried with a device |
| logitech_g435_0acb.h | Protocol, model, or helper for logitech g435 0acb | ported and compared with the original; not tried with a device |
| logitech_g435_0adf.cpp | PollLogitechG435; Logitech G435 | ported and compared with the original; not tried with a device |
| logitech_g435_0adf.h | Protocol, model, or helper for logitech g435 0adf | ported and compared with the original; not tried with a device |
| logitech_g435_jieli.cpp | PollLogitechG435Jieli; Logitech G435 | ported and compared with the original; not tried with a device |
| logitech_g735.cpp | PollLogitechG735; Logitech G735 | ported and compared with the original; not tried with a device |
| logitech.cpp | PollLogitechDevice, PollLogitech | ported and compared with the original; not tried with a device. Not in the original: C539 (G903) is asked again while it wakes up, voltages no cell can have are left out, and 1001 says when it is full (from PeriControl, checked there with a G903) |
| machenike.cpp | PollMachenike; Machenike L7 Arctic / L7 Mix | ported and compared with the original; not tried with a device |
| maono.cpp | PollMaono; MAONO PD200W | ported and compared with the original; not tried with a device |
| marshall.cpp | PollMarshall | ported and compared with the original; not tried with a device |
| mchose_a5.cpp | PollMchoseA5 | ported and compared with the original; not tried with a device |
| mchose_g3.cpp | PollMchoseG3; MCHOSE G3 V2 | ported and compared with the original; not tried with a device |
| mchose_headset.cpp | PollMchoseHeadset | ported and compared with the original; not tried with a device |
| mchose_keyboard.cpp | PollTarget, PollMchoseKeyboard | ported and compared with the original; not tried with a device |
| mchose_modern.cpp | PollMchoseModern | ported and compared with the original; not tried with a device |
| mchose_v9pro.cpp | PollMchoseV9Pro; MCHOSE V9 PRO | ported and compared with the original; not tried with a device |
| mchose_v9turbo.cpp | PollMchoseV9Turbo | ported and compared with the original; not tried with a device |
| mchose.cpp | PollProduct, PollMchose; MCHOSE mouse | ported and compared with the original; not tried with a device |
| misc_mice.cpp | PollMotospeed, PollXenta, PollAjazz, PollAjazzAjSeries, PollAjazzAj139, PollWraithW1, PollIncott, PollDeluxM800, PollMiscMice; ARDOR GAMING Fury V2, AJAZZ mouse, AJAZZ wireless mouse, Incott mouse, Ninjutso Sora | ported and compared with the original; not tried with a device |
| ml903_nearlink.cpp | PollMl903Nearlink; Thunderobot ML903 | ported and compared with the original; not tried with a device |
| moondrop.cpp | PollMoondrop; MOONDROP GM01 Pro | ported and compared with the original; not tried with a device |
| moto_buds.cpp | PollMotoBuds | ported and compared with the original; not tried with a device |
| msi.cpp | PollMsi | ported and compared with the original; not tried with a device |
| niceboy.cpp | PollNiceboy; Niceboy MW400 | ported and compared with the original; not tried with a device |
| ninjutso.cpp | PollTen, PollNinjutso | ported and compared with the original; not tried with a device |
| nothing_ear_protocol.h | Protocol, model, or helper for nothing ear protocol | ported and compared with the original; not tried with a device |
| nothing_ear.cpp | PollNothingEar | ported and compared with the original; not tried with a device |
| nuphy_halo96.cpp | PollNuphyHalo96; NuPhy Halo96 V2 | ported and compared with the original; not tried with a device |
| nuphy_protocol.h | Protocol, model, or helper for nuphy protocol | ported and compared with the original; not tried with a device |
| nuphy.cpp | PollNuphyCable, PollNuphyDongle, PollNuphy; NuPhy WH80 | ported and compared with the original; not tried with a device |
| nzxt.cpp | PollNzxt; NZXT Lift Elite | ported and compared with the original; not tried with a device |
| phonelink_protocol.h | Protocol, model, or helper for phonelink protocol | ported and compared with the original; not tried with a device |
| phonelink.cpp | PollPhoneLink | ported and compared with the original; not tried with a device |
| piao.cpp | PollPiao; IPI PIAO wireless mouse | ported and compared with the original; not tried with a device |
| plantronics.cpp | PollPlantronics; Poly / Plantronics headset | ported and compared with the original; not tried with a device |
| playstation_link.cpp | PollPlayStationLink; PULSE Explore | ported and compared with the original; not tried with a device |
| playstation.cpp | PollPlayStation | ported and compared with the original; not tried with a device |
| pressplay_icarus.cpp | PollIcarus, PollAjazzModel, PollAjazzNearlink, PollPressPlayIcarus; Press Play ICARUS V2 Nearlink | ported and compared with the original; not tried with a device |
| pulsar_models.h | Protocol, model, or helper for pulsar models | ported and compared with the original; not tried with a device |
| pulsar.cpp | PollOneK, PollPulsar; Pulsar wireless mouse | ported and compared with the original; not tried with a device |
| pwnage.cpp | PollPwnage; PUC Pro Symm 3 Wireless Mouse | ported and compared with the original; not tried with a device |
| raigor.cpp | PollRaigor; 2.4 GHz mouse | ported and compared with the original; not tried with a device |
| rapoo_protocol.h | Protocol, model, or helper for rapoo protocol | ported and compared with the original; not tried with a device |
| rapoo.cpp | PollRapoo; Rapoo VT3 Pro Max, Rapoo wireless mouse | ported and compared with the original; not tried with a device |
| rawm_protocol.h | Protocol, model, or helper for rawm protocol | ported and compared with the original; not tried with a device |
| rawm.cpp | PollRawm | ported and compared with the original; not tried with a device |
| razer_barracuda_gate.h | Protocol, model, or helper for razer barracuda gate | ported and compared with the original; not tried with a device |
| razer_headset.cpp | PollBlackSharkV2HyperSpeed, PollKraken, PollBarracudaXChroma, PollRazerAvneraHeadset, PollBlackSharkV2Pro2023, PollBarracudaX, PollBlackSharkV3X, PollRazerHeadsets; Razer BlackShark V2 HyperSpeed, Razer Barracuda X Chroma, Razer Barracuda X (2022) | ported and compared with the original; not tried with a device |
| razer_kraken_v3pro.cpp | PollRazerKrakenV3Pro; Razer Kraken V3 Pro | ported and compared with the original; not tried with a device |
| razer.cpp | PollRazer | ported and compared with the original; not tried with a device |
| redragon_evision.cpp | PollRedragonEvision; Redragon wireless mouse | ported and compared with the original; not tried with a device |
| roccat_xp_air_protocol.h | Protocol, model, or helper for roccat xp air protocol | ported and compared with the original; not tried with a device |
| roccat.cpp | PollKoneProAir, PollKoneXpAirTurtleBeach, PollKoneXpAir, PollRoccat; ROCCAT Kone Pro Air, Turtle Beach Kone XP Air, ROCCAT Kone XP Air, ROCCAT Syn Max Air | ported and compared with the original; not tried with a device |
| rog.cpp | PollOmni, PollAzothDongle, PollPelta, PollCetraOpen, PollRog; ROG Azoth 96 HE, ROG Cetra Open Wireless | ported and compared with the original; not tried with a device |
| rongyuan.cpp | PollRongyuan; Attack Shark R3, MonsGeek keyboard, Akko Air 01 | ported and compared with the original; not tried with a device |
| royal_kludge.cpp | PollMg6, PollRoyalKludge; RK MG6 Pro | ported and compared with the original; not tried with a device |
| scuf_protocol.h | Protocol, model, or helper for scuf protocol | ported and compared with the original; not tried with a device |
| scuf.cpp | PollScuf; SCUF Nemesis Pro | ported and compared with the original; not tried with a device |
| scyrox.cpp | PollScyrox | ported and compared with the original; not tried with a device |
| semico.cpp | PollSemico | ported and compared with the original; not tried with a device |
| sinowealth_receiver.cpp | Redragon M602-KS / Sinowealth 258A:002F receiver; SinowealthQuery helper | ported and compared with the original; not tried with a device |
| solakaka.cpp | PollSolakaka; Solakaka SM809 Pro | ported and compared with the original; not tried with a device |
| sonix.cpp | PollFlow2Receiver, PollSonix; Lofree Flow 2 | ported and compared with the original; not tried with a device |
| sony_headphones_protocol.h | Protocol, model, or helper for sony headphones protocol | ported and compared with the original; not tried with a device |
| sony_headphones.cpp | PollSonyHeadphones | ported and compared with the original; not tried with a device |
| sony_inzone_protocol.h | Protocol, model, or helper for sony inzone protocol | ported and compared with the original; not tried with a device |
| sony_inzone.cpp | PollSonyInzone; Sony INZONE H9 / H7 | ported and compared with the original; not tried with a device |
| sony_pulse3d.cpp | PollSonyPulse3d | ported and compared with the original; not tried with a device |
| soundcore_protocol.h | Protocol, model, or helper for soundcore protocol | ported and compared with the original; not tried with a device |
| soundcore.cpp | PollSoundcore | ported and compared with the original; not tried with a device |
| sprime.cpp | PollSprime; Sprime PM1 | ported and compared with the original; not tried with a device |
| steam_controller.cpp | PollSteamController; Steam Controller | ported and compared with the original; not tried with a device |
| steelseries_elite.cpp | PollSteelSeriesElite, PollSteelSeriesOmni; SteelSeries Arctis Nova Elite, SteelSeries Arctis Nova Pro Omni | ported and compared with the original; not tried with a device |
| steelseries.cpp | PollSteelSeries | ported and compared with the original; not tried with a device, except the Arctis Nova Pro Wireless (12E0), whose headset is read. Not in the original: its spare battery, byte 7 of the same answer (from PeriControl) |
| switch_pro.cpp | PollSwitchPro; Nintendo Switch Pro Controller | ported and compared with the original; not tried with a device |
| turtlebeach.cpp | PollGeneration, PollTurtleBeach | ported and compared with the original; not tried with a device |
| unsupported.cpp | PollUnsupported | ported and compared with the original; not tried with a device |
| vaxee.cpp | PollVaxee | ported and compared with the original; not tried with a device |
| vgn_client.cpp | PollVgnClient | ported and compared with the original; not tried with a device |
| vgn_protocol.cpp | Protocol helper for vgn protocol | ported and compared with the original; not tried with a device |
| vgn_protocol.h | Protocol, model, or helper for vgn protocol | ported and compared with the original; not tried with a device |
| vgn_table.inc | Protocol, model, or helper for vgn table | ported and compared with the original; not tried with a device |
| vgn.cpp | PollVgn; VGN OMNISOUND (ZHOUTING) | ported and compared with the original; not tried with a device |
| via_dongle.cpp | PollCable, PollDongle, PollViaDongle | ported and compared with the original; not tried with a device |
| wlmouse.cpp | PollWlmouse | ported and compared with the original; not tried with a device |
| wobkey.cpp | PollWobkey; Rainy75 V2 | ported and compared with the original; not tried with a device |
| xenta_protocol.cpp | Protocol helper for xenta protocol | ported and compared with the original; not tried with a device |
| xenta_protocol.h | Protocol, model, or helper for xenta protocol | ported and compared with the original; not tried with a device |
| xiaomi.cpp | PollXiaomi; Mi Mouse 4 Pro | ported and compared with the original; not tried with a device |
| xiberia.cpp | PollXiberia; XIBERIA K03S Wireless 7.1 | ported and compared with the original; not tried with a device |
| xinput.cpp | PollXInput; Xbox controller, GameSir controller, 8BitDo Ultimate 2C (battery info only via Bluetooth) | ported and compared with the original; not tried with a device |
| zebronics.cpp | PollZebronics; Zebronics wireless mouse | ported and compared with the original; not tried with a device |
| zenith.cpp | PollZenithPid, PollZenith; Zenith Pro | ported and compared with the original; not tried with a device |
| zhuaudio.cpp | PollZhuAudio; ZhuAudio headset | ported and compared with the original; not tried with a device |
| zowie.cpp | PollCw, PollDw, PollZowie; ZOWIE EC-CW, ZOWIE U2, ZOWIE DW mouse | ported and compared with the original; not tried with a device |

## Poll order from devices.cpp

| # | Poll call | Source file | Devices covered | State |
|---:|---|---|---|---|
| 1 | PollSinowealthReceiver | sinowealth_receiver.cpp | Redragon M602-KS / Sinowealth 258A:002F receiver | ported and compared with the original; not tried with a device |
| 2 | PollGlorious | glorious.cpp | Glorious wireless mice; Hitscan Hyperlight; G-Wolves XVI family; WLMouse YING | ported and compared with the original; not tried with a device |
| 3 | PollGloriousModelI2 | glorious_model_i2.cpp | Model I 2, O 2, D 2 and O 2 Mini Wireless; passive frames on 093A receivers | ported and compared with the original; not tried with a device |
| 4 | PollAula | aula.cpp | AULA F75 / F87 Pro / F99 / HERO 68 Air keyboards, SC580 mouse (before Kysona) | ported and compared with the original; not tried with a device |
| 5 | PollAulaMouse | aula_mouse.cpp | AULA X9 Ultra on the shared AULA-8K receiver | ported and compared with the original; not tried with a device |
| 6 | PollAulaHeadset | aula_headset.cpp | AULA A7Pro over its 2.4 GHz receiver | ported and compared with the original; not tried with a device |
| 7 | PollEweadn | eweadn.cpp | EWEADN S7 / S9 mice (receiver 372E:1026/1033/103D/1055, cable 372E:1027/1029/105E/108D) | ported and compared with the original; not tried with a device |
| 8 | PollDareu | dareu.cpp | DAREU EM901X receiver / cable, A84 keyboard, A980 Pro, Sharkoon SGM50W (split feature/input collections) | ported and compared with the original; not tried with a device |
| 9 | PollPiao | piao.cpp | IPI PIAO mouse (372E:1014 receiver / wired siblings), beiying protocol | ported and compared with the original; not tried with a device |
| 10 | PollZenith | zenith.cpp | Zenith Pro mouse (260D:1114 receiver, 1143 cable) | ported and compared with the original; not tried with a device |
| 11 | PollDarmoshark | darmoshark.cpp | Darmoshark M3 over its 2.4 GHz receiver | ported and compared with the original; not tried with a device |
| 12 | PollDarmosharkNrf | darmoshark.cpp | Darmoshark M3S Pro on the Nordic 1K receiver (1915:0723) | ported and compared with the original; not tried with a device |
| 13 | PollWaizowlOgm | darmoshark.cpp | WAIZOWL OGM Wireless receiver (1915:0727) | ported and compared with the original; not tried with a device |
| 14 | PollAtkSerial | atk_serial.cpp | ATK N9 Pro / N9 Ultra headsets (virtual COM port) | ported and compared with the original; not tried with a device |
| 15 | PollAtkMercury | atk_mercury.cpp | ATK Mercury I / M1 headset (373B:107C receiver) | ported and compared with the original; not tried with a device |
| 16 | PollAtkKeyboard | atk_keyboard.cpp | ATK V75X / VGN keyboards and ATK Z87 | ported and compared with the original; not tried with a device |
| 17 | PollRedragonEvision | redragon_evision.cpp | Redragon M999 on its Evision 2.4 GHz receiver (320F:226F) | ported and compared with the original; not tried with a device |
| 18 | PollPulsar | pulsar.cpp | Pulsar X2 V3 / X2 V3 eS on 3710 (before Kysona, same vendor id) | ported and compared with the original; not tried with a device |
| 19 | PollAtkBitmouse | atk_bitmouse.cpp | ATK / VXE NK NANO dongle 373B:1216, ATK 8K Nano dongle 373B:1178 (before Kysona, same vendor id) | ported and compared with the original; not tried with a device |
| 20 | PollChimera | chimera.cpp | Chimera V2 mouse (3554:F512, before Kysona, same vendor id) | ported and compared with the original; not tried with a device |
| 21 | PollHub5565Headsets | hub_5565_headsets.cpp | MCHOSE X9 / V9 Turbo+, ATK N9 V2, VXE V1, Havit H2039BG (55 65 on FF90), before Kysona | ported and compared with the original; not tried with a device |
| 22 | PollHecateG5mPro | hecate_g5m_pro.cpp | G5M PRO Dual 8K (35BB:D3F9 receiver / D3F8 USB) | ported and compared with the original; not tried with a device |
| 23 | PollKysona | kysona.cpp | also Pulsar, ATK / VXE, Hitscan Hyperlight | ported and compared with the original; not tried with a device |
| 24 | PollKeychron | keychron.cpp | Keychron mice (incl. Ultra-Link 8K receiver), Nape Pro trackball (Link-KM receiver), keyboards with battery firmware | ported and compared with the original; not tried with a device |
| 25 | PollIChipKeyboard | ichip_keyboard.cpp | I-CHIP 056D:C077 keyboard receiver, battery query on FF00:0001 | ported and compared with the original; not tried with a device |
| 26 | PollCherry | cherry.cpp | CHERRY MX 3.0S and MX-LP 2.1 keyboards, plus the XTRFY 1K mouse receiver | ported and compared with the original; not tried with a device |
| 27 | PollNuphy | nuphy.cpp | NuPhy WH80 over USB cable (19F5:A011) or 2.4 GHz dongle (19F5:8F01) | ported and compared with the original; not tried with a device |
| 28 | PollWobkey | wobkey.cpp | Wobkey Rainy75 V2 keyboard (36B0:3071 receiver / 36B0:3075 cable) | ported and compared with the original; not tried with a device |
| 29 | PollNuphyHalo96 | nuphy_halo96.cpp | Halo96 V2 with custom telemetry over the stock 2.4 GHz receiver | ported and compared with the original; not tried with a device |
| 30 | PollCrociris | crociris.cpp | CROCIRIS X7 series mice on the 36F9:AA20 "X7 Receiver 8K" | ported and compared with the original; not tried with a device |
| 31 | PollXiberia | xiberia.cpp | K03S Wireless 7.1 on its exact 36F9:C001 receiver | ported and compared with the original; not tried with a device |
| 32 | PollArbiter | arbiter.cpp | Arbiter Studio Akitsu mice on 373E (before Lamzu, same vendor id) | ported and compared with the original; not tried with a device |
| 33 | PollLamzu | lamzu.cpp | LAMZU mice on vendor ids 373E / 37B0 | ported and compared with the original; not tried with a device |
| 34 | PollEndgame | endgame.cpp | Endgame Gear 4K mice (OP1w 4k, XM2w 4k) on the 4K dongle | ported and compared with the original; not tried with a device |
| 35 | PollEndgameWe | endgame_we.cpp | Endgame Gear XM2we on its original receiver (3367:1961) | ported and compared with the original; not tried with a device |
| 36 | PollVaxee | vaxee.cpp | VAXEE 4K receiver / NP-01S V2 cable, read-only battery commands | ported and compared with the original; not tried with a device |
| 37 | PollWlmouse | wlmouse.cpp | WLMouse Beast X family and Beast G (VID 36A7) | ported and compared with the original; not tried with a device |
| 38 | PollFinalmouse | finalmouse.cpp | Finalmouse UltralightX / Starlight X dongles (VID 361D), read-only GETs | ported and compared with the original; not tried with a device |
| 39 | PollScyrox | scyrox.cpp | Scyrox V12M on its 2.4 GHz receiver (395A:0006), read-only profile read | ported and compared with the original; not tried with a device |
| 40 | PollPwnage | pwnage.cpp | PUC Pro Symm 3 Wireless Mouse (3662:2012) on its 2.4 GHz dongle, report 08 battery query | ported and compared with the original; not tried with a device |
| 41 | PollNinjutso | ninjutso.cpp | Sora V2 (1915:AE1C 1K receiver, AE11 cable) Ten / Ten Air (093A:EB01 / E020), Sora V3 (093A:EB02 / E010) | ported and compared with the original; not tried with a device |
| 42 | PollSprime | sprime.cpp | Sprime PM1 (1915:AC1C / AD8C receivers, AC11-AC13 cable) | ported and compared with the original; not tried with a device |
| 43 | PollRawm | rawm.cpp | RAWM mice (Leviathan V4, ES21, ...) and SADES Dagger (1915:23xx, RAWM HUB protocol) | ported and compared with the original; not tried with a device |
| 44 | PollBloody | bloody.cpp | Bloody Wireless M-Esport mice (R72 / R73 / R76 / R77, VID 1956, E-Signal protocol) | ported and compared with the original; not tried with a device |
| 45 | PollAkko | akko.cpp | Akko V9 Dash Pro / Dash V9 Ultra receivers (38EE:000C/000F) | ported and compared with the original; not tried with a device |
| 46 | PollAkkoKeyboard | akko_keyboard.cpp | Akko "2.4G Wireless Keyboard" receiver (25A7:2420) | ported and compared with the original; not tried with a device |
| 47 | PollRongyuan | rongyuan.cpp | Rongyuan receivers (Attack Shark, Ajazz keyboards, ...) | ported and compared with the original; not tried with a device |
| 48 | PollVgnTurbo | ajazz_aula_receivers.cpp | VGN Dragonfly Turbo mice (391D "kc2"), before the VGN client | ported and compared with the original; not tried with a device |
| 49 | PollVgnClient | vgn_client.cpp | VGN / VXE mice and keyboards (2.4 GHz link only; runs after Kysona, AULA, ATK and Rongyuan, which claim parts of the same ids) | ported and compared with the original; not tried with a device |
| 50 | PollAulaF99Max | ajazz_aula_receivers.cpp | AULA F99 MAX on the shared 05AC:024F dongle (AULA HUB query, before PollSonix) | ported and compared with the original; not tried with a device |
| 51 | PollSonix | sonix.cpp | SONiX keyboards on their 2.4 GHz dongle (AJAZZ AK820 MAX, AK980 V2, AULA F108 Pro) | ported and compared with the original; not tried with a device |
| 52 | PollSonixFefc | ajazz_aula_receivers.cpp | AJAZZ AK820 MAX / AULA F87 Pro V2C on the SONiX 0C45:FEFC receiver | ported and compared with the original; not tried with a device |
| 53 | PollAjazzAj200p | ajazz_aula_receivers.cpp | AJAZZ AJ200 / AJ200P NL AI receivers (VID 363C) | ported and compared with the original; not tried with a device |
| 54 | PollHecateG5 | hecate_mojhon.cpp | HECATE G5 Max (35BB:A00B receiver / A211 cable) | ported and compared with the original; not tried with a device |
| 55 | PollFnatic | fnatic_eweadn_x23.cpp | FNATIC BOLT (2F0E:0203 receiver / 0204 cable) | ported and compared with the original; not tried with a device |
| 56 | PollEweadnX23 | fnatic_eweadn_x23.cpp | EWEADN X23 Pro (04F3:026F), listen-only | ported and compared with the original; not tried with a device |
| 57 | PollViaDongle | via_dongle.cpp | 36B0:3002 dongle (PMO Hub or VIA firmware) and PMO Hub keyboards on their cable (Wave 75, Aurora 80, P75, PMO 80) | ported and compared with the original; not tried with a device |
| 58 | PollSemico | semico.cpp | Semico 1A2C keyboards (Attack Shark X98, AJAZZ AK820 Max Plus) on 8FFF / A034 / A036 | ported and compared with the original; not tried with a device |
| 59 | PollAjazzAk992 | ajazz_ak992.cpp | AJAZZ AK992 on the Telink 2.4 GHz receiver | ported and compared with the original; not tried with a device |
| 60 | PollSonyInzone | sony_inzone.cpp | Sony INZONE H9 II / H5 / Buds (HID), H9 / H7 (serial port) | ported and compared with the original; not tried with a device |
| 61 | PollPlayStationLink | playstation_link.cpp | PULSE Explore earbuds on the PlayStation Link adapter (054C:0ECC) | ported and compared with the original; not tried with a device |
| 62 | PollFractal | fractal.cpp | Fractal Design Scape headset (dongle or cable) | ported and compared with the original; not tried with a device |
| 63 | PollJabra | jabra.cpp | Jabra GNP headsets, on USB or behind a Link dongle | ported and compared with the original; not tried with a device |
| 64 | PollJbl | jbl.cpp | JBL Quantum wireless headsets (HIDV1 and HIDV3) | ported and compared with the original; not tried with a device |
| 65 | PollIkf | ikf.cpp | iKF 2.4 GHz headsets on receivers 38B1:3411/3412/3418/3419/341A | ported and compared with the original; not tried with a device |
| 66 | PollRog | rog.cpp | ASUS ROG keyboards, mice and the Pelta headset | ported and compared with the original; not tried with a device |
| 67 | PollZowie | zowie.cpp | BenQ ZOWIE EC-CW / DW / U2 mice | ported and compared with the original; not tried with a device |
| 68 | PollRoyalKludge | royal_kludge.cpp | Royal Kludge MG6 Pro (VID 2E3C, QiWang protocol) | ported and compared with the original; not tried with a device |
| 69 | PollMchose | mchose.cpp | MCHOSE mice (L7 / M7 / A7 / K7 families, VID 5253) | ported and compared with the original; not tried with a device |
| 70 | PollMchoseA5 | mchose_a5.cpp | MCHOSE A5 Pro / A5 Pro Max, first generation (VID 2023) | ported and compared with the original; not tried with a device |
| 71 | PollRapoo | rapoo.cpp | Rapoo VT gaming mice incl. VT1 Pro Max (passive battery reports) | ported and compared with the original; not tried with a device |
| 72 | PollAreson | areson.cpp | Areson 25A7 receivers (Redragon M913 / M915) | ported and compared with the original; not tried with a device |
| 73 | PollMchoseG3 | mchose_g3.cpp | MCHOSE G3 V2 wireless mouse (VID 3837) | ported and compared with the original; not tried with a device |
| 74 | PollMsi | msi.cpp | MSI wireless mice: VERSA 300 ELITE, CLUTCH GM31 / GM41 | ported and compared with the original; not tried with a device |
| 75 | PollMachenike | machenike.cpp | Machenike L7 Arctic / L7 Mix, receiver 248A:FF4C and cable FF4E | ported and compared with the original; not tried with a device |
| 76 | PollNiceboy | niceboy.cpp | Niceboy MW400 on its 248A:FA02 receiver (before the other 248A pollers) | ported and compared with the original; not tried with a device |
| 77 | PollMchoseModern | mchose_modern.cpp | MCHOSE modern mice and K87 V3 / G98 V3 keyboards (3837:1015) | ported and compared with the original; not tried with a device |
| 78 | PollXiaomi | xiaomi.cpp | Xiaomi Mi Mouse 4 Pro receiver (2717:50FC), read-only FF03 battery query | ported and compared with the original; not tried with a device |
| 79 | PollMchoseHeadset | mchose_headset.cpp | MCHOSE V9 Pro 2 headset (3837:6011, M HUB "MC" protocol) | ported and compared with the original; not tried with a device |
| 80 | PollMchoseV9Pro | mchose_v9pro.cpp | MCHOSE V9 / V9 PRO / S9 PRO / G9 PRO headset dongle (291D:385D, "BLK" protocol) | ported and compared with the original; not tried with a device |
| 81 | PollMchoseV9Turbo | mchose_v9turbo.cpp | MCHOSE V9 Turbo+ / V9 Turbo / V9 Turbo Headset (3837:6009/600A/600D, bare "65 01" frame) | ported and compared with the original; not tried with a device |
| 82 | PollVgn | vgn.cpp | VGN OMNISOUND (ZHOUTING) headset (372E:10BB, V HUB "ZHOU" protocol) | ported and compared with the original; not tried with a device |
| 83 | PollMchoseKeyboard | mchose_keyboard.cpp | MCHOSE keyboards on the 3837:3033 receiver (GLW protocol) | ported and compared with the original; not tried with a device |
| 84 | PollMiscMice | misc_mice.cpp | Motospeed X6, Delux M900 Pro / M800 Pro, Ajazz AJ179 and AJ159/AJ-series | ported and compared with the original; not tried with a device |
| 85 | PollFantech | fantech.cpp | Fantech Helios Go XD5 (wired 25A7:FA7B, dongle 25A7:FA7C) | ported and compared with the original; not tried with a device |
| 86 | PollRaigor | raigor.cpp | Fantech Raigor III / generic mice on the 1EA7:0066 dongle (FFB5) | ported and compared with the original; not tried with a device |
| 87 | PollDexp | dexp.cpp | DEXP GS Flare on its 32C2:0027 receiver (FF0F) | ported and compared with the original; not tried with a device |
| 88 | PollGamebooster | gamebooster.cpp | GAMEBOOSTER GB-WM18W on its 36A4:4001 receiver / B6A4:4000 cable (FF01 feature 06) | ported and compared with the original; not tried with a device |
| 89 | PollSolakaka | solakaka.cpp | Solakaka SM809 Pro (ELAN 04F3:026F receiver / 026E cable, passive report 04) | ported and compared with the original; not tried with a device |
| 90 | PollRazerHeadsets | razer_headset.cpp | BlackShark V2 HyperSpeed / V2 Pro (2020/2023) / V3 variants, Barracuda X (2022) | ported and compared with the original; not tried with a device |
| 91 | PollRazerKrakenV3Pro | razer_kraken_v3pro.cpp | Kraken V3 Pro (1532:052C) over the dongle's serial port | ported and compared with the original; not tried with a device |
| 92 | PollBarracudaPro | barracuda_pro.cpp | Razer Barracuda Pro (1532:053A), before the generic Razer driver | ported and compared with the original; not tried with a device |
| 93 | PollHyperX | hyperx.cpp | Hyper X | ported and compared with the original; not tried with a device |
| 94 | PollLogitechG435 | logitech_g435_0adf.cpp | G435 headset on the 046D:0ADF dongle (not HID++) | ported and compared with the original; not tried with a device |
| 95 | PollLogitechG435Acb | logitech_g435_0acb.cpp | G435 headset on the older 046D:0ACB dongle: rare, audio-gated reads | ported and compared with the original; not tried with a device |
| 96 | PollGraphite | graphite.cpp | IO Graphite 2 Pro Wireless on the Jieli 4C4A:4155 receiver (FF22 mailbox) | ported and compared with the original; not tried with a device |
| 97 | PollLogitechG435Jieli | logitech_g435_jieli.cpp | G435 on the Jieli 4C4A:4155 receiver: Bluetooth-calibrated estimate (PR #632) | ported and compared with the original; not tried with a device |
| 98 | PollLogitechG735 | logitech_g735.cpp | G735 headset on the 046D:0AD8 dongle (Centurion HID++ in report F2) | ported and compared with the original; not tried with a device |
| 99 | PollLogitechCenturion | logitech_centurion.cpp | G PRO X 2 / G522 / ASTRO A20 X (046D:0AF7 / 0B18 / 0B35), Centurion on FFA0 | ported and compared with the original; not tried with a device |
| 100 | PollLogitechG321 | logitech_centurion.cpp | G321 LIGHTSPEED (046D:0B39), FF00:0212 relay | ported and compared with the original; not tried with a device |
| 101 | PollAstro | astro.cpp | A50 X / Gen 5 vendor protocol (before generic Logitech) | ported and compared with the original; not tried with a device |
| 102 | PollLogitech | logitech.cpp | Logitech | ported and compared with the original; not tried with a device |
| 103 | PollRazer | razer.cpp | Razer | ported and compared with the original; not tried with a device |
| 104 | PollSteelSeriesElite | steelseries_elite.cpp | SteelSeries Arctis Nova Elite base station (1038:2244) | ported and compared with the original; not tried with a device |
| 105 | PollSteelSeriesOmni | steelseries_elite.cpp | Arctis Nova Pro Omni (1038:2290 / 2270) | ported and compared with the original; not tried with a device |
| 106 | PollSteelSeries | steelseries.cpp | Steel Series | ported and compared with the original; not tried with a device |
| 107 | PollAudeze | audeze.cpp | Audeze Maxwell (VID 3329): PC / Xbox / Maxwell 2 dongles or cable | ported and compared with the original; not tried with a device |
| 108 | PollEndorfy | endorfy.cpp | ENDORFY Viro Wireless dongle (3738:0072), Airoha RACE battery query | ported and compared with the original; not tried with a device |
| 109 | PollTurtleBeach | turtlebeach.cpp | Turtle Beach Stealth 700 Gen 3 (10F5:2251 / 2262 transmitters, 2253 cable) | ported and compared with the original; not tried with a device |
| 110 | PollRoccat | roccat.cpp | ROCCAT Syn Max Air headset on its receiver (1E7D:3A3F) | ported and compared with the original; not tried with a device |
| 111 | PollAkg | akg.cpp | AKG N9 Hybrid on its USB dongle (0ECB:20D9), Airoha RACE battery query | ported and compared with the original; not tried with a device |
| 112 | PollNzxt | nzxt.cpp | NZXT Lift Elite Wireless (1E71:2101 / 2129) | ported and compared with the original; not tried with a device |
| 113 | PollPlantronics | plantronics.cpp | Poly / Plantronics headsets behind the BT600 adapter (047F) | ported and compared with the original; not tried with a device |
| 114 | PollScuf | scuf.cpp | SCUF Nemesis Pro on its dongle (1B1C:3A41/3A42) or cable, before Corsair | ported and compared with the original; not tried with a device |
| 115 | PollCorsair | corsair.cpp | Corsair | ported and compared with the original; not tried with a device |
| 116 | PollCoolerMaster | coolermaster.cpp | Cooler Master | ported and compared with the original; not tried with a device |
| 117 | PollPlayStation | playstation.cpp | Play Station | ported and compared with the original; not tried with a device |
| 118 | PollSwitchPro | switch_pro.cpp | Passive Switch Pro battery reports (057E:2009) | ported and compared with the original; not tried with a device |
| 119 | PollSteamController | steam_controller.cpp | Steam Controller | ported and compared with the original; not tried with a device |
| 120 | PollGameSir | gamesir.cpp | Nova Lite / Nova 2 / Nova 2 Lite | ported and compared with the original; not tried with a device |
| 121 | PollFlydigi | flydigi.cpp | Vader 5 Pro / Apex 5 vendor battery channel | ported and compared with the original; not tried with a device |
| 122 | PollGameSirCyclone | gamesir.cpp | Cyclone 2 (XInput mode) | ported and compared with the original; not tried with a device |
| 123 | PollGameSirSapjoy | gamesir_sapjoy.cpp | Tarantula Pro / NovaPro (Super Nova, T4NPro) on the SAPJoy 0xFFA0 frame | ported and compared with the original; not tried with a device |
| 124 | PollGameSirBle | gamesir_ble.cpp | Cyclone Pro / G8+, battery over Bluetooth LE (service 0x8650) | ported and compared with the original; not tried with a device |
| 125 | Poll8BitDo | eightbitdo.cpp | Ultimate 2 Wireless in D-input mode (2DC8:6012) | ported and compared with the original; not tried with a device |
| 126 | PollBeitong | beitong.cpp | BEITONG KP20 / KP40D / KP70 / KP40 on their 2.4 GHz receivers (20BC, XInput mode) | ported and compared with the original; not tried with a device |
| 127 | PollMojhon | hecate_mojhon.cpp | MOJHON gamepads (E2B7:122C), before the XInput fallback | ported and compared with the original; not tried with a device |
| 128 | PollSonyPulse3d | sony_pulse3d.cpp | PULSE 3D (054C:0D5E), Gold / Platinum wireless (12BA:0035 / 0050), listen-only | ported and compared with the original; not tried with a device |
| 129 | PollAirPods | airpods.cpp | Apple AirPods / Beats (AAP L2CAP 1% via bridge driver, or BLE fallback) | ported and compared with the original; not tried with a device |
| 130 | PollPhoneLink | phonelink.cpp | phone linked with Microsoft Phone Link (reads its Start menu card) | ported and compared with the original; not tried with a device |
| 131 | PollGalaxyBuds | galaxy_buds.cpp | Samsung Galaxy Buds (Bluetooth RFCOMM, not HID) | ported and compared with the original; not tried with a device |
| 132 | PollNothingEar | nothing_ear.cpp | Nothing / CMF Ear earbuds (Bluetooth RFCOMM NT Link, not HID) | ported and compared with the original; not tried with a device |
| 133 | PollSonyHeadphones | sony_headphones.cpp | Sony WH / WF headphones and earbuds (Bluetooth RFCOMM, not HID) | ported and compared with the original; not tried with a device |
| 134 | PollMotoBuds | moto_buds.cpp | Motorola Moto Buds over RFCOMM, before the Bluetooth fallback | ported and compared with the original; not tried with a device |
| 135 | PollMarshall | marshall.cpp | Marshall EMBERTON II speaker (unpaired LE Battery Service, address from Fast Pair stream) | ported and compared with the original; not tried with a device |
| 136 | PollSoundcore | soundcore.cpp | Anker Soundcore Bluetooth headphones / earbuds (RFCOMM) | ported and compared with the original; not tried with a device |
| 137 | PollMoondrop | moondrop.cpp | MOONDROP GM01 Pro headset (WalkPlay 2.4 GHz dongle) | ported and compared with the original; not tried with a device |
| 138 | PollDarkrim | darkrim.cpp | DARKRIM SHADOW receiver (3654:6901) | ported and compared with the original; not tried with a device |
| 139 | PollZhuAudio | zhuaudio.cpp | ZhuAudio ZG4 / DaiLing G3 headset receiver 3654:5055 | ported and compared with the original; not tried with a device |
| 140 | PollAlienware | alienware.cpp | Alienware AW920H (413C:A515) and Pro Wireless (413C:A529) headsets on their 2.4 GHz dongles | ported and compared with the original; not tried with a device |
| 141 | PollMaono | maono.cpp | Maono; MAONO PD200W receiver (352F:040E), experimental battery query | ported and compared with the original; not tried with a device |
| 142 | PollPressPlayIcarus | pressplay_icarus.cpp | ICARUS V2 Nearlink on its 7768:6434 receiver | ported and compared with the original; not tried with a device |
| 143 | PollMl903Nearlink | ml903_nearlink.cpp | Ml903Nearlink | ported and compared with the original; not tried with a device |
| 144 | PollKnownReceivers | known_receivers.cpp | table of requested ids that speak another driver's protocol | ported and compared with the original; not tried with a device |
| 145 | PollHidBatteryClass | hid_battery_class.cpp | QCY H3 Pro (3654:4A55) through the Windows HID battery class | ported and compared with the original; not tried with a device |
| 146 | PollHeadsetControl | headsetcontrol.cpp | only if headsetcontrol.exe is installed | ported and compared, without changing the settings of a headset (this plugin only reads) |
| 147 | PollJblSpeaker | jbl_speaker.cpp | JBL Flip 7 / Charge 6 over Bluetooth LE (refreshed on its own thread) | ported and compared with the original; not tried with a device |
| 148 | PollBluetooth | generic.cpp | Bluetooth; before the generic HID check: Windows' own level wins for the same device | ported and compared with the original; not tried with a device |
| 149 | PollGenericHid | generic.cpp | Generic Hid | ported and compared with the original; not tried with a device |
| 150 | PollAutoDetect | autodetect.cpp | unclaimed devices with the exact layout of a shared protocol family | ported and compared with the original; not tried with a device |
| 151 | PollArmorX | armorx.cpp | BigBigWon Armor X Pro: level over Bluetooth LE while on its 045E:0B12 dongle | ported and compared with the original; not tried with a device |
| 152 | PollXInput | xinput.cpp | XInput | ported and compared with the original; not tried with a device |
| 153 | PollUnsupported | unsupported.cpp | last: wireless mice / keyboards no driver could read, flagged `unsupported` | ported and compared with the original; not tried with a device |

Inventory: 204 driver-directory files, 153 ordered poll calls. TagBluetoothControllers is a post-poll operation.

## The program

| Part | State |
|---|---|
| Settings and persistence | done (`store.rs`) |
| Icons with live gauges and up to 32 stable panel ids | done (`monitor.rs`) |
| All-device and one-device panels | done (`monitor.rs`) |
| Config window with Devices, Icons and General | done (`window.rs`) |
| Low, critical and full warnings | done (`monitor.rs`) |
| Credits and licence review | done: the owner decided to publish with the credits as they are in CREDITS.md |
| README and final type, binding and layout review | it compiles; not tried with devices |
