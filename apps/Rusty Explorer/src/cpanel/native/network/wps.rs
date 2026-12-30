//! Joining a network with the button of the router (WPS), through Windows.Devices.WiFi:
//! wlanapi.dll has nothing documented for it.
use super::*;

/// Wait for the button of the router and connect. Needs a multithreaded apartment.
pub fn connect(ssid: &str) -> Done {
    const ADAPTER: &str = "Windows.Devices.WiFi.WiFiAdapter";
    let none = tr!("Windows can't use the WPS button on this PC.");
    let st = winrt::factory(ADAPTER, &iid("da25fddd-d24c-43e3-aabd-c4659f730f99")).ok_or(none)?;
    if winrt::await_i32(winrt::get_obj(&st, 9), 30000) != Some(1 /*allowed*/) {
        return Err(tr!("Windows doesn't allow this app to see the networks. Turn on location services and let desktop apps use your location.").into());
    }
    let a = winrt::await_obj(winrt::get_obj(&st, 6), 15000).map(|v| winrt::vector_items(&v)).unwrap_or_default().into_iter().next().ok_or(tr!("There is no Wi-Fi adapter."))?;
    let find = || {
        let r = winrt::get_obj(&a, 8)?;
        let v = winrt::get_obj(&r, 7)?;
        winrt::vector_items(&v).into_iter().find(|n| winrt::get_string(n, 7) == ssid)
    };
    let net = match find() {
        Some(n) => n,
        None => {
            if let Some(op) = winrt::get_obj(&a, 7) {
                winrt::wait(&op, 20000);
            }
            find().ok_or(tr!("The network isn't in range."))?
        }
    };
    let a2 = unsafe { a.query(&iid("5bc4501d-81e4-453d-9430-1fcafbadd6b6")) }.ok_or(none)?;
    let c = winrt::await_obj(winrt::get_obj_with(&a2, 6, net.0), 60000).ok_or(tr!("The router doesn't answer about WPS."))?;
    let kinds = winrt::get_obj(&c, 7).map(|v| ints(&v)).unwrap_or_default();
    if winrt::get_i32(&c, 6) != Some(1) || !kinds.contains(&2) {
        return Err(tr!("This router doesn't offer the WPS button. Use the network's password.").into());
    }
    type Connect = unsafe extern "system" fn(*mut c_void, *mut c_void, i32, *mut c_void, winrt::HSTRING, i32, *mut *mut c_void) -> HRESULT;
    let mut op: *mut c_void = std::ptr::null_mut();
    let empty = HStr::new("");
    let hr = unsafe { a2.f::<Connect>(7)(a2.0, net.0, 0 /*reconnect by itself*/, std::ptr::null_mut(), empty.0, 2 /*push button*/, &mut op) };
    if hr != 0 || op.is_null() {
        return Err(error_text(hr as u32));
    }
    // a router waits two minutes for its button
    let r = winrt::await_obj(Some(Com(op)), 150_000).ok_or(tr!("The button of the router wasn't pressed in time."))?;
    match winrt::get_i32(&r, 6) {
        Some(1) => Ok(()),
        Some(5) => Err(tr!("The button of the router wasn't pressed in time.").into()),
        Some(4) => Err(tr!("The network isn't in range.").into()),
        _ => Err(tr!("Can't connect with the button of the router. Use the network's password.").into()),
    }
}
/// The numbers of an IVectorView of an enumeration.
fn ints(v: &Com) -> Vec<i32> {
    type GetAt = unsafe extern "system" fn(*mut c_void, u32, *mut i32) -> HRESULT;
    let n = winrt::get_i32(v, 7).unwrap_or(0).clamp(0, 16) as u32;
    (0..n).filter_map(|i| {
        let mut x = 0;
        (unsafe { v.f::<GetAt>(6)(v.0, i, &mut x) } == 0).then_some(x)
    }).collect()
}
