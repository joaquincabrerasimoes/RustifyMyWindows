// GameSir Cyclone Pro and GameSir G8+ base-info battery protocol.
// Protocol reference: github.com/bpbp-boop/GameSirBattery, derived from GameSir's
// Android BluetoothLeService. No license is named in the supplied source.
// Service 0x8650 and characteristic 0x865F carry the base-info request and reply.
// Service 0xFF10 is the firmware-update channel and must not be touched.

use crate::devices::PollContext;
use crate::model::{DeviceKind, DeviceStatus};
use crate::util::{sleep_ms, tick_ms};
use crate::winrt::{self, Guid as RtGuid};
use std::ffi::{c_void, OsStr};
use std::os::windows::ffi::OsStrExt;
use std::ptr::{null, null_mut};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

const VID: u16 = 0x3537;
const DONGLE_PID: u16 = 0x1015;
const INFO_CHAR: u16 = 0x865f;
const QUERY_EVERY_MS: u64 = 120_000;
const RETRY_MS: u64 = 60_000;
const STALE_MS: u64 = 360_000;
const S_OK: i32 = 0;
const INVALID_HANDLE_VALUE: isize = -1;
const WAIT_OBJECT_0: u32 = 0;
const GENERIC_READ: u32 = 0x8000_0000;
const GENERIC_WRITE: u32 = 0x4000_0000;
const FILE_SHARE_READ: u32 = 1;
const FILE_SHARE_WRITE: u32 = 2;
const OPEN_EXISTING: u32 = 3;
const DIGCF_PRESENT: u32 = 2;
const DIGCF_ALLCLASSES: u32 = 4;
const DIGCF_DEVICEINTERFACE: u32 = 16;
const DEVPROP_TYPE_STRING: u32 = 0x12;
const DEVPROP_TYPE_BOOLEAN: u32 = 0x11;
const CLIENT_CHARACTERISTIC_CONFIGURATION: u32 = 2;
const CHARACTERISTIC_VALUE_CHANGED_EVENT: u32 = 0;
const WRITE_WITHOUT_RESPONSE: u32 = 0x20;

#[repr(C)]
#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct Guid {
    data1: u32,
    data2: u16,
    data3: u16,
    data4: [u8; 8],
}

const INFO_SERVICE: Guid = Guid {
    data1: 0x8650,
    data2: 0,
    data3: 0x1000,
    data4: [0x80, 0, 0, 0x80, 0x5f, 0x9b, 0x34, 0xfb],
};

#[repr(C)]
#[derive(Clone, Copy)]
union UuidValue {
    short: u16,
    long: Guid,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct BthLeUuid {
    is_short: u8,
    value: UuidValue,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct GattService {
    uuid: BthLeUuid,
    attribute_handle: u16,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct GattCharacteristic {
    service_handle: u16,
    uuid: BthLeUuid,
    attribute_handle: u16,
    value_handle: u16,
    is_broadcastable: u8,
    is_readable: u8,
    is_writable: u8,
    is_writable_without_response: u8,
    is_signed_writable: u8,
    is_notifiable: u8,
    is_indicatable: u8,
    has_extended_properties: u8,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct GattDescriptor {
    service_handle: u16,
    characteristic_handle: u16,
    descriptor_type: u32,
    uuid: BthLeUuid,
    attribute_handle: u16,
}
const _: () = assert!(std::mem::offset_of!(GattDescriptor, descriptor_type) == 4 && std::mem::size_of::<GattDescriptor>() == 32);

/// BTH_LE_GATT_DESCRIPTOR_VALUE, for the one that turns the notifications on and off.
#[repr(C)]
struct SubscriptionValue {
    descriptor_type: u32,
    uuid: [u32; 5],
    notify: u8,
    indicate: u8,
    rest: [u8; 46],
    size: u32,
    data: [u8; 4],
}
const _: () = assert!(std::mem::offset_of!(SubscriptionValue, notify) == 24 && std::mem::offset_of!(SubscriptionValue, size) == 72 && std::mem::size_of::<SubscriptionValue>() == 80);

impl SubscriptionValue {
    fn new(notify: bool) -> Self {
        Self { descriptor_type: CLIENT_CHARACTERISTIC_CONFIGURATION, uuid: [0; 5], notify: notify.into(), indicate: 0, rest: [0; 46], size: 0, data: [0; 4] }
    }
}

#[repr(C)]
struct EventRegistration {
    count: u16,
    characteristics: [GattCharacteristic; 1],
}

#[repr(C)]
struct CharacteristicValue {
    size: u32,
    data: [u8; 1],
}

#[repr(C)]
struct ValueChangedEvent {
    changed_attribute_handle: u16,
    value_size: usize,
    value: *const CharacteristicValue,
}
const _: () = assert!(std::mem::offset_of!(ValueChangedEvent, value) == 16);

#[repr(C)]
#[derive(Clone, Copy)]
struct DevPropKey {
    fmtid: Guid,
    pid: u32,
}

const FRIENDLY_NAME: DevPropKey = DevPropKey {
    fmtid: Guid {
        data1: 0xa45c254e,
        data2: 0xdf1c,
        data3: 0x4efd,
        data4: [0x80, 0x20, 0x67, 0xd1, 0x46, 0xa8, 0x50, 0xe0],
    },
    pid: 14,
};

const DEVICE_DESC: DevPropKey = DevPropKey {
    pid: 2,
    ..FRIENDLY_NAME
};

const BT_CONNECTED: DevPropKey = DevPropKey {
    fmtid: Guid {
        data1: 0x83da6326,
        data2: 0x97a6,
        data3: 0x4088,
        data4: [0x94, 0x53, 0xa1, 0x92, 0x3f, 0x57, 0x3b, 0x29],
    },
    pid: 15,
};

#[repr(C)]
struct DevInfoData {
    size: u32,
    class_guid: Guid,
    dev_inst: u32,
    reserved: usize,
}

impl DevInfoData {
    fn new() -> Self {
        Self {
            size: std::mem::size_of::<Self>() as u32,
            class_guid: Guid::default(),
            dev_inst: 0,
            reserved: 0,
        }
    }
}

#[repr(C)]
struct InterfaceData {
    size: u32,
    interface_class_guid: Guid,
    flags: u32,
    reserved: usize,
}

impl InterfaceData {
    fn new() -> Self {
        Self {
            size: std::mem::size_of::<Self>() as u32,
            interface_class_guid: Guid::default(),
            flags: 0,
            reserved: 0,
        }
    }
}

#[link(name = "kernel32", kind = "raw-dylib")]
unsafe extern "system" {
    fn CreateFileW(
        name: *const u16,
        access: u32,
        share: u32,
        security: *const c_void,
        disposition: u32,
        flags: u32,
        template: isize,
    ) -> isize;
    fn CloseHandle(handle: isize) -> i32;
    fn CreateEventW(
        attributes: *const c_void,
        manual_reset: i32,
        initial_state: i32,
        name: *const u16,
    ) -> isize;
    fn SetEvent(handle: isize) -> i32;
    fn WaitForSingleObject(handle: isize, milliseconds: u32) -> u32;
    fn LoadLibraryW(name: *const u16) -> isize;
    fn GetProcAddress(module: isize, name: *const u8) -> *const c_void;
}

#[link(name = "setupapi", kind = "raw-dylib")]
unsafe extern "system" {
    fn SetupDiGetClassDevsW(
        class: *const Guid,
        enumerator: *const u16,
        parent: isize,
        flags: u32,
    ) -> isize;
    fn SetupDiEnumDeviceInterfaces(
        set: isize,
        device: *const DevInfoData,
        class: *const Guid,
        index: u32,
        data: *mut InterfaceData,
    ) -> i32;
    fn SetupDiGetDeviceInterfaceDetailW(
        set: isize,
        interface: *const InterfaceData,
        detail: *mut c_void,
        size: u32,
        required: *mut u32,
        device: *mut DevInfoData,
    ) -> i32;
    fn SetupDiGetDeviceInstanceIdW(
        set: isize,
        device: *const DevInfoData,
        value: *mut u16,
        capacity: u32,
        required: *mut u32,
    ) -> i32;
    fn SetupDiCreateDeviceInfoList(class: *const Guid, parent: isize) -> isize;
    fn SetupDiOpenDeviceInfoW(
        set: isize,
        instance: *const u16,
        parent: isize,
        flags: u32,
        device: *mut DevInfoData,
    ) -> i32;
    fn SetupDiGetDevicePropertyW(
        set: isize,
        device: *const DevInfoData,
        key: *const DevPropKey,
        property_type: *mut u32,
        value: *mut u8,
        capacity: u32,
        required: *mut u32,
        flags: u32,
    ) -> i32;
    fn SetupDiEnumDeviceInfo(set: isize, index: u32, device: *mut DevInfoData) -> i32;
    fn SetupDiDestroyDeviceInfoList(set: isize) -> i32;
}

#[link(name = "cfgmgr32", kind = "raw-dylib")]
unsafe extern "system" {
    fn CM_Get_Parent(parent: *mut u32, child: u32, flags: u32) -> u32;
    fn CM_Get_Device_IDW(device: u32, value: *mut u16, capacity: u32, flags: u32) -> u32;
}

type GetServices = unsafe extern "system" fn(isize, u16, *mut GattService, *mut u16, u32) -> i32;
type GetCharacteristics = unsafe extern "system" fn(
    isize,
    *const GattService,
    u16,
    *mut GattCharacteristic,
    *mut u16,
    u32,
) -> i32;
type GetDescriptors = unsafe extern "system" fn(
    isize,
    *const GattCharacteristic,
    u16,
    *mut GattDescriptor,
    *mut u16,
    u32,
) -> i32;
type RegisterEvent = unsafe extern "system" fn(
    isize,
    u32,
    *const EventRegistration,
    unsafe extern "system" fn(u32, *const ValueChangedEvent, *mut c_void),
    *mut c_void,
    *mut isize,
    u32,
) -> i32;
type UnregisterEvent = unsafe extern "system" fn(isize, u32) -> i32;
type SetDescriptor =
    unsafe extern "system" fn(isize, *const GattDescriptor, *const c_void, u32) -> i32;
type SetCharacteristic = unsafe extern "system" fn(
    isize,
    *const GattCharacteristic,
    *const CharacteristicValue,
    u32,
    u32,
) -> i32;

struct GattApi {
    get_services: GetServices,
    get_characteristics: GetCharacteristics,
    get_descriptors: GetDescriptors,
    register_event: RegisterEvent,
    unregister_event: UnregisterEvent,
    set_descriptor: SetDescriptor,
    set_characteristic: SetCharacteristic,
}

fn wide(value: &str) -> Vec<u16> {
    OsStr::new(value).encode_wide().chain(Some(0)).collect()
}

fn from_wide(value: &[u16]) -> String {
    String::from_utf16_lossy(&value[..value.iter().position(|&c| c == 0).unwrap_or(value.len())])
}

unsafe fn procedure(module: isize, name: &[u8]) -> Option<*const c_void> {
    let ptr = unsafe { GetProcAddress(module, name.as_ptr()) };
    (!ptr.is_null()).then_some(ptr)
}

fn gatt_api() -> Option<&'static GattApi> {
    static API: OnceLock<Option<GattApi>> = OnceLock::new();
    API.get_or_init(|| {
        let module = unsafe { LoadLibraryW(wide("BluetoothApis.dll").as_ptr()) };
        if module == 0 {
            return None;
        }
        unsafe {
            Some(GattApi {
                get_services: std::mem::transmute::<*const c_void, GetServices>(
                    procedure(module, b"BluetoothGATTGetServices\0")?,
                ),
                get_characteristics: std::mem::transmute::<*const c_void, GetCharacteristics>(
                    procedure(module, b"BluetoothGATTGetCharacteristics\0")?,
                ),
                get_descriptors: std::mem::transmute::<*const c_void, GetDescriptors>(
                    procedure(module, b"BluetoothGATTGetDescriptors\0")?,
                ),
                register_event: std::mem::transmute::<*const c_void, RegisterEvent>(
                    procedure(module, b"BluetoothGATTRegisterEvent\0")?,
                ),
                unregister_event: std::mem::transmute::<*const c_void, UnregisterEvent>(
                    procedure(module, b"BluetoothGATTUnregisterEvent\0")?,
                ),
                set_descriptor: std::mem::transmute::<*const c_void, SetDescriptor>(
                    procedure(module, b"BluetoothGATTSetDescriptorValue\0")?,
                ),
                set_characteristic: std::mem::transmute::<*const c_void, SetCharacteristic>(
                    procedure(module, b"BluetoothGATTSetCharacteristicValue\0")?,
                ),
            })
        }
    })
    .as_ref()
}

#[derive(Clone, Copy, Default)]
struct Reading {
    percent: Option<u8>,
    charging: bool,
}

fn parse_base_info(bytes: &[u8]) -> Option<Reading> {
    let packet = if bytes.len() == 20 && bytes.first() == Some(&0xc9) {
        bytes.get(1..)?
    } else {
        bytes
    };
    if packet.len() != 19 {
        return None;
    }
    match packet.get(18).copied()? {
        0xff => Some(Reading {
            percent: None,
            charging: true,
        }),
        value @ 0..=100 => Some(Reading {
            percent: Some(value),
            charging: false,
        }),
        _ => None,
    }
}

struct Pad {
    path: String,
    address: String,
    is_g8_plus: bool,
}

fn instance_id(set: isize, device: &DevInfoData) -> String {
    let mut value = [0u16; 512];
    if unsafe {
        SetupDiGetDeviceInstanceIdW(
            set,
            device,
            value.as_mut_ptr(),
            value.len() as u32,
            null_mut(),
        )
    } == 0
    {
        String::new()
    } else {
        from_wide(&value)
    }
}

fn string_property(set: isize, device: &DevInfoData, key: &DevPropKey) -> String {
    let mut value = [0u16; 256];
    let mut kind = 0u32;
    let ok = unsafe {
        SetupDiGetDevicePropertyW(
            set,
            device,
            key,
            &mut kind,
            value.as_mut_ptr().cast(),
            std::mem::size_of_val(&value) as u32,
            null_mut(),
            0,
        )
    };
    if ok != 0 && kind == DEVPROP_TYPE_STRING {
        from_wide(&value)
    } else {
        String::new()
    }
}

fn parent_name(child: u32) -> String {
    let mut parent = 0u32;
    let mut id = [0u16; 200];
    if unsafe { CM_Get_Parent(&mut parent, child, 0) } != 0
        || unsafe { CM_Get_Device_IDW(parent, id.as_mut_ptr(), id.len() as u32, 0) } != 0
    {
        return String::new();
    }
    let set = unsafe { SetupDiCreateDeviceInfoList(null(), 0) };
    if set == INVALID_HANDLE_VALUE {
        return String::new();
    }
    let mut device = DevInfoData::new();
    let name = if unsafe { SetupDiOpenDeviceInfoW(set, id.as_ptr(), 0, 0, &mut device) } != 0 {
        let friendly = string_property(set, &device, &FRIENDLY_NAME);
        if friendly.is_empty() {
            string_property(set, &device, &DEVICE_DESC)
        } else {
            friendly
        }
    } else {
        String::new()
    };
    unsafe {
        SetupDiDestroyDeviceInfoList(set);
    }
    name
}

fn find_pads() -> Vec<Pad> {
    let mut pads = Vec::new();
    let set = unsafe {
        SetupDiGetClassDevsW(
            &INFO_SERVICE,
            null(),
            0,
            DIGCF_DEVICEINTERFACE | DIGCF_PRESENT,
        )
    };
    if set == INVALID_HANDLE_VALUE {
        return pads;
    }

    let mut index = 0;
    loop {
        let mut interface = InterfaceData::new();
        if unsafe {
            SetupDiEnumDeviceInterfaces(set, null(), &INFO_SERVICE, index, &mut interface)
        } == 0
        {
            break;
        }
        index += 1;

        let mut needed = 0u32;
        unsafe {
            SetupDiGetDeviceInterfaceDetailW(
                set,
                &interface,
                null_mut(),
                0,
                &mut needed,
                null_mut(),
            );
        }
        if needed == 0 {
            continue;
        }

        let mut detail = vec![0u64; (needed as usize).div_ceil(8)];
        let detail_ptr = detail.as_mut_ptr().cast::<u8>();
        unsafe {
            *detail_ptr.cast::<u32>() = if cfg!(target_pointer_width = "64") {
                8
            } else {
                6
            };
        }
        let mut device = DevInfoData::new();
        if unsafe {
            SetupDiGetDeviceInterfaceDetailW(
                set,
                &interface,
                detail_ptr.cast(),
                needed,
                null_mut(),
                &mut device,
            )
        } == 0
        {
            continue;
        }

        let name = parent_name(device.dev_inst).to_ascii_lowercase();
        let is_cyclone = name.starts_with("gamesir-cyclone");
        let is_g8_plus = name.starts_with("gamesir-g8+");
        if !is_cyclone && !is_g8_plus {
            continue;
        }

        let path_len = (needed as usize).saturating_sub(4) / 2;
        let path = unsafe {
            let chars = std::slice::from_raw_parts(detail_ptr.add(4).cast::<u16>(), path_len);
            from_wide(chars)
        };
        let instance = instance_id(set, &device);
        let second_slash = instance
            .find('\\')
            .and_then(|first| instance.get(first + 1..)?.find('\\').map(|next| first + 1 + next))
            .unwrap_or(instance.len());
        let middle = instance.get(..second_slash).unwrap_or(&instance);
        let address = middle
            .rsplit_once('_')
            .and_then(|(_, suffix)| (suffix.len() == 12).then_some(suffix))
            .unwrap_or("")
            .to_string();

        pads.push(Pad {
            path,
            address,
            is_g8_plus,
        });
    }

    unsafe {
        SetupDiDestroyDeviceInfoList(set);
    }
    pads
}

fn is_info_characteristic(characteristic: &GattCharacteristic) -> bool {
    if characteristic.uuid.is_short != 0 {
        unsafe { characteristic.uuid.value.short == INFO_CHAR }
    } else {
        let mut expected = INFO_SERVICE;
        expected.data1 = INFO_CHAR as u32;
        unsafe { characteristic.uuid.value.long == expected }
    }
}

struct WaitState {
    event: isize,
    reading: Mutex<Option<Reading>>,
}

unsafe extern "system" fn on_value(
    event_type: u32,
    event: *const ValueChangedEvent,
    context: *mut c_void,
) {
    if event_type != CHARACTERISTIC_VALUE_CHANGED_EVENT || event.is_null() || context.is_null() {
        return;
    }
    let wait = unsafe { &*context.cast::<WaitState>() };
    let value = unsafe { (*event).value };
    if value.is_null() {
        return;
    }
    let len = unsafe { (*value).size as usize };
    if len != 19 && len != 20 {
        return;
    }
    let bytes = unsafe { std::slice::from_raw_parts((*value).data.as_ptr(), len) };
    if let Some(reading) = parse_base_info(bytes) {
        *wait.reading.lock().unwrap_or_else(|p| p.into_inner()) = Some(reading);
        unsafe {
            SetEvent(wait.event);
        }
    }
}

fn query_paired(path: &str) -> Option<Reading> {
    let api = gatt_api()?;
    let handle = unsafe {
        CreateFileW(
            wide(path).as_ptr(),
            GENERIC_READ | GENERIC_WRITE,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            null(),
            OPEN_EXISTING,
            0,
            0,
        )
    };
    if handle == INVALID_HANDLE_VALUE {
        return None;
    }
    let result = query_paired_open(api, handle);
    unsafe {
        CloseHandle(handle);
    }
    result
}

fn query_paired_open(api: &GattApi, handle: isize) -> Option<Reading> {
    let mut service = std::mem::MaybeUninit::<GattService>::zeroed();
    let mut count = 0u16;
    if unsafe { (api.get_services)(handle, 1, service.as_mut_ptr(), &mut count, 0) } != S_OK
        || count == 0
    {
        return None;
    }
    let service = unsafe { service.assume_init() };

    count = 0;
    unsafe {
        (api.get_characteristics)(handle, &service, 0, null_mut(), &mut count, 0);
    }
    if count == 0 {
        return None;
    }
    let mut characteristics =
        vec![std::mem::MaybeUninit::<GattCharacteristic>::zeroed(); count as usize];
    if unsafe {
        (api.get_characteristics)(
            handle,
            &service,
            count,
            characteristics.as_mut_ptr().cast(),
            &mut count,
            0,
        )
    } != S_OK
    {
        return None;
    }
    let characteristic = characteristics
        .get(..count as usize)?
        .iter()
        .map(|entry| unsafe { entry.assume_init() })
        .filter(is_info_characteristic)
        .last()?;
    if characteristic.is_notifiable == 0 {
        return None;
    }

    count = 0;
    unsafe {
        (api.get_descriptors)(handle, &characteristic, 0, null_mut(), &mut count, 0);
    }
    if count == 0 {
        return None;
    }
    let mut descriptors = vec![std::mem::MaybeUninit::<GattDescriptor>::zeroed(); count as usize];
    if unsafe {
        (api.get_descriptors)(
            handle,
            &characteristic,
            count,
            descriptors.as_mut_ptr().cast(),
            &mut count,
            0,
        )
    } != S_OK
    {
        return None;
    }
    let descriptor = descriptors
        .get(..count as usize)?
        .iter()
        .map(|entry| unsafe { entry.assume_init() })
        .filter(|entry| entry.descriptor_type == CLIENT_CHARACTERISTIC_CONFIGURATION)
        .last()?;

    let event = unsafe { CreateEventW(null(), 1, 0, null()) };
    if event == 0 {
        return None;
    }
    let wait = WaitState {
        event,
        reading: Mutex::new(None),
    };
    let registration = EventRegistration {
        count: 1,
        characteristics: [characteristic],
    };
    let mut registration_handle = 0isize;
    let registered = unsafe {
        (api.register_event)(
            handle,
            CHARACTERISTIC_VALUE_CHANGED_EVENT,
            &registration,
            on_value,
            (&wait as *const WaitState).cast_mut().cast(),
            &mut registration_handle,
            0,
        )
    } == S_OK;

    let result = if registered {
        let on = SubscriptionValue::new(true);
        if unsafe { (api.set_descriptor)(handle, &descriptor, (&on as *const SubscriptionValue).cast(), 0) }
            == S_OK
        {
            #[repr(C)]
            struct Request {
                size: u32,
                bytes: [u8; 2],
            }
            let request = Request {
                size: 2,
                bytes: [1, 1],
            };
            let flags = if characteristic.is_writable_without_response != 0 {
                WRITE_WITHOUT_RESPONSE
            } else {
                0
            };
            let reading = if unsafe {
                (api.set_characteristic)(
                    handle,
                    &characteristic,
                    (&request as *const Request).cast(),
                    0,
                    flags,
                )
            } == S_OK
                && unsafe { WaitForSingleObject(event, 3000) } == WAIT_OBJECT_0
            {
                *wait.reading.lock().unwrap_or_else(|p| p.into_inner())
            } else {
                None
            };

            let off = SubscriptionValue::new(false);
            unsafe {
                (api.set_descriptor)(handle, &descriptor, (&off as *const SubscriptionValue).cast(), 0);
            }
            reading
        } else {
            None
        }
    } else {
        None
    };

    if registered {
        unsafe {
            (api.unregister_event)(registration_handle, 0);
        }
    }
    unsafe {
        CloseHandle(event);
    }
    result
}

#[derive(Default)]
struct PairedState {
    running: bool,
    last_attempt: u64,
    last_ok: u64,
    reading: Reading,
    address: String,
    path: String,
}

fn paired_state() -> &'static Mutex<PairedState> {
    static STATE: OnceLock<Mutex<PairedState>> = OnceLock::new();
    STATE.get_or_init(|| Mutex::new(PairedState::default()))
}

fn run_paired_query() {
    let path = paired_state()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .path
        .clone();

    // The first GATT calls after the link comes up often fail.
    let reading = query_paired(&path).or_else(|| {
        sleep_ms(1500);
        query_paired(&path)
    });
    let mut state = paired_state().lock().unwrap_or_else(|p| p.into_inner());
    if let Some(mut reading) = reading {
        // Charging reports no level; retain the last known percentage.
        if reading.charging && state.last_ok != 0 {
            reading.percent = state.reading.percent;
        }
        state.reading = reading;
        state.last_ok = tick_ms();
    }
    state.running = false;
}

fn start_paired_query() -> Option<std::sync::mpsc::Receiver<()>> {
    let (sender, receiver) = std::sync::mpsc::channel();
    match std::thread::Builder::new()
        .name("gamesir-paired-gatt".to_string())
        .spawn(move || {
            let _ = std::panic::catch_unwind(run_paired_query);
            paired_state()
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .running = false;
            let _ = sender.send(());
        }) {
        Ok(_) => Some(receiver),
        Err(_) => None,
    }
}

#[derive(Default)]
struct UnpairedState {
    running: bool,
    last_attempt: u64,
    last_ok: u64,
    address: u64,
    reading: Reading,
}

fn unpaired_state() -> &'static Mutex<UnpairedState> {
    static STATE: OnceLock<Mutex<UnpairedState>> = OnceLock::new();
    STATE.get_or_init(|| Mutex::new(UnpairedState::default()))
}

fn advert_state() -> &'static Mutex<(u64, u64)> {
    static ADVERT: OnceLock<Mutex<(u64, u64)>> = OnceLock::new();
    ADVERT.get_or_init(|| Mutex::new((0, 0)))
}

fn remaining(deadline: Instant) -> Duration {
    deadline.saturating_duration_since(Instant::now())
}

fn query_unpaired(address: u64) -> Option<Reading> {
    let _thread = winrt::RoThread::new()?;
    let deadline = Instant::now() + Duration::from_secs(15);

    // G8+ advertises a public BLE address. Fall back to the default address lookup.
    let device = winrt::open_ble_device(address, Some(false), true, remaining(deadline))?;
    let result = query_unpaired_device(&device, deadline);
    device.close();
    result
}

fn query_unpaired_device(device: &winrt::Com, deadline: Instant) -> Option<Reading> {
    // Populate Windows' GATT service table before the UUID lookup.
    let service = winrt::find_service(
        device,
        RtGuid::bluetooth(0x8650),
        true,
        true,
        false,
        remaining(deadline),
    )?;
    let result = query_unpaired_service(&service, deadline);
    service.close();
    result
}

fn query_unpaired_service(service: &winrt::Com, deadline: Instant) -> Option<Reading> {
    let characteristic = winrt::find_characteristic(
        service,
        RtGuid::bluetooth(INFO_CHAR),
        true,
        false,
        remaining(deadline),
    )?;
    let properties = winrt::characteristic_properties(&characteristic)?;
    if properties & 16 == 0 || properties & 12 == 0 {
        return None;
    }

    let reply = Arc::new((Mutex::new(None::<Reading>), Condvar::new()));
    let reply_for_callback = Arc::clone(&reply);
    let subscription = winrt::subscribe(
        &characteristic,
        move |bytes| {
            if let Some(reading) = parse_base_info(bytes) {
                let (lock, ready) = &*reply_for_callback;
                *lock.lock().unwrap_or_else(|p| p.into_inner()) = Some(reading);
                ready.notify_one();
            }
        },
        remaining(deadline),
        Duration::from_millis(1500),
    )?;

    let without_response = properties & 4 != 0;
    let result = if winrt::write_characteristic(
        &characteristic,
        &[1, 1],
        without_response,
        remaining(deadline),
    ) {
        let (lock, ready) = &*reply;
        let guard = lock.lock().unwrap_or_else(|p| p.into_inner());
        let (guard, _) = ready
            .wait_timeout_while(guard, Duration::from_millis(3000), |reading| {
                reading.is_none()
            })
            .unwrap_or_else(|p| p.into_inner());
        *guard
    } else {
        None
    };
    drop(subscription);
    result
}

fn run_unpaired_query(address: u64) {
    let reading = query_unpaired(address).or_else(|| {
        sleep_ms(1500);
        query_unpaired(address)
    });
    let mut state = unpaired_state().lock().unwrap_or_else(|p| p.into_inner());
    if let Some(mut reading) = reading {
        if reading.charging && state.last_ok != 0 {
            reading.percent = state.reading.percent;
        }
        state.reading = reading;
        state.address = address;
        state.last_ok = tick_ms();
    }
    state.running = false;
}

fn start_unpaired_query(address: u64) -> bool {
    std::thread::Builder::new()
        .name("gamesir-g8-gatt".to_string())
        .spawn(move || {
            let _ = std::panic::catch_unwind(|| run_unpaired_query(address));
            unpaired_state()
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .running = false;
        })
        .is_ok()
}

fn has_g8_plus_host(ctx: &PollContext) -> bool {
    if ctx.colls.iter().any(|coll| {
        (coll.vid == 0x057e && coll.pid == 0x2009)
            || (coll.vid == 0x054c && coll.pid == 0x05c4)
    }) {
        return true;
    }

    let set = unsafe {
        SetupDiGetClassDevsW(
            null(),
            wide("BTHENUM").as_ptr(),
            0,
            DIGCF_ALLCLASSES | DIGCF_PRESENT,
        )
    };
    if set == INVALID_HANDLE_VALUE {
        return false;
    }

    let mut found = false;
    let mut index = 0;
    loop {
        let mut device = DevInfoData::new();
        if unsafe { SetupDiEnumDeviceInfo(set, index, &mut device) } == 0 {
            break;
        }
        index += 1;
        if !instance_id(set, &device)
            .to_ascii_uppercase()
            .starts_with("BTHENUM\\DEV_A05A")
        {
            continue;
        }

        let mut property_type = 0u32;
        let mut connected = 0u8;
        if unsafe {
            SetupDiGetDevicePropertyW(
                set,
                &device,
                &BT_CONNECTED,
                &mut property_type,
                &mut connected,
                1,
                null_mut(),
                0,
            )
        } != 0
            && property_type == DEVPROP_TYPE_BOOLEAN
            && connected != 0
        {
            found = true;
            break;
        }
    }
    unsafe {
        SetupDiDestroyDeviceInfoList(set);
    }
    found
}

fn poll_unpaired_g8(ctx: &mut PollContext) {
    let now = tick_ms();
    let host_present = has_g8_plus_host(ctx);
    if host_present {
        crate::drivers::ble_adverts::ble_want_active_scan();
        crate::drivers::ble_adverts::ensure_ble_watcher();
    }

    let (address, heard_at) = *advert_state().lock().unwrap_or_else(|p| p.into_inner());
    if address == 0 || heard_at == 0 {
        return;
    }

    // Stop polling when the controller stops advertising.
    if host_present && now.wrapping_sub(heard_at) < STALE_MS {
        let mut state = unpaired_state().lock().unwrap_or_else(|p| p.into_inner());
        let wait = if state.last_ok != 0 && state.last_ok >= state.last_attempt {
            QUERY_EVERY_MS
        } else {
            RETRY_MS
        };
        if !state.running
            && (state.last_attempt == 0 || now.wrapping_sub(state.last_attempt) >= wait)
        {
            state.last_attempt = now;
            if start_unpaired_query(address) {
                state.running = true;
            }
        }
    }

    let state = unpaired_state().lock().unwrap_or_else(|p| p.into_inner());
    if state.last_ok == 0 || now.wrapping_sub(state.last_ok) >= STALE_MS {
        return;
    }
    let mut status = DeviceStatus::new(
        &format!("gamesir-ble:{:012X}", state.address & 0xffff_ffff_ffff),
        "GameSir G8+",
        "Bluetooth LE",
        DeviceKind::Gamepad,
    );
    status.percent = state.reading.percent;
    status.charging = state.reading.charging;
    status.grace_sec = 600;
    status.vid = VID;
    ctx.add(status, VID, 0);
}

pub fn on_g8_advert(address: u64) {
    if address != 0 {
        *advert_state().lock().unwrap_or_else(|p| p.into_inner()) = (address, tick_ms());
    }
}

pub fn poll_gamesir_ble(ctx: &mut PollContext) {
    let pads = find_pads();
    let mut has_paired_g8 = false;

    if let Some(pad) = pads.first() {
        has_paired_g8 = pad.is_g8_plus;
        let dongle = !pad.is_g8_plus
            && ctx
                .colls
                .iter()
                .any(|coll| coll.vid == VID && coll.pid == DONGLE_PID);

        let mut first = None;
        {
            let now = tick_ms();
            let mut state = paired_state().lock().unwrap_or_else(|p| p.into_inner());
            if state.address != pad.address {
                state.address = pad.address.clone();
                state.last_ok = 0;
                state.last_attempt = 0;
            }
            state.path = pad.path.clone();
            let wait = if state.last_ok != 0 && state.last_ok >= state.last_attempt {
                QUERY_EVERY_MS
            } else {
                RETRY_MS
            };
            if !state.running
                && (state.last_attempt == 0 || now.wrapping_sub(state.last_attempt) >= wait)
            {
                let is_first = state.last_attempt == 0;
                state.last_attempt = now;
                if let Some(receiver) = start_paired_query() {
                    state.running = true;
                    if is_first {
                        first = Some(receiver);
                    }
                }
            }
        }

        if let Some(receiver) = first {
            // Wait up to four seconds for the first read; later polls do not wait.
            let _ = receiver.recv_timeout(Duration::from_millis(4000));
        }

        // The dongle's XInput battery is meaningless ("Full").
        if dongle {
            ctx.claim(VID, DONGLE_PID);
        }

        let state = paired_state().lock().unwrap_or_else(|p| p.into_inner());
        if state.last_ok != 0 && tick_ms().wrapping_sub(state.last_ok) < STALE_MS {
            let name = if pad.is_g8_plus {
                "GameSir G8+"
            } else {
                "GameSir Cyclone Pro"
            };
            let via = if dongle {
                "2.4 GHz receiver (battery over Bluetooth LE)"
            } else {
                "Bluetooth LE"
            };
            let mut status = DeviceStatus::new(
                &format!("gamesir-ble:{}", pad.address),
                name,
                via,
                DeviceKind::Gamepad,
            );
            status.percent = state.reading.percent;
            status.charging = state.reading.charging;
            status.grace_sec = 600;
            status.vid = VID;
            ctx.add(status, VID, if dongle { DONGLE_PID } else { 0 });
        }
    }

    if !has_paired_g8 {
        poll_unpaired_g8(ctx);
    }
}
