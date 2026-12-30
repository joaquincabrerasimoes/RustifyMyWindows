// Shared, minimal WinRT ABI for the Bluetooth LE battery drivers.
// Interface IDs and vtable order follow the ABI declarations in ble_adverts.cpp,
// marshall.cpp, gamesir_ble.cpp, and jbl_speaker.cpp.

use std::ffi::{c_void, OsStr};
use std::os::windows::ffi::OsStrExt;
use std::ptr;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

type HResult = i32;
type HStringRaw = *mut c_void;
type RoInitializeFn = unsafe extern "system" fn(u32) -> HResult;
type RoUninitializeFn = unsafe extern "system" fn();
type CreateStringFn = unsafe extern "system" fn(*const u16, u32, *mut HStringRaw) -> HResult;
type DeleteStringFn = unsafe extern "system" fn(HStringRaw) -> HResult;
type RawStringFn = unsafe extern "system" fn(HStringRaw, *mut u32) -> *const u16;
type GetFactoryFn = unsafe extern "system" fn(HStringRaw, *const Guid, *mut *mut c_void) -> HResult;
type ActivateFn = unsafe extern "system" fn(HStringRaw, *mut *mut c_void) -> HResult;

#[link(name = "kernel32", kind = "raw-dylib")]
unsafe extern "system" {
    fn LoadLibraryW(name: *const u16) -> isize;
    fn GetProcAddress(module: isize, name: *const u8) -> *const c_void;
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Guid {
    pub data1: u32,
    pub data2: u16,
    pub data3: u16,
    pub data4: [u8; 8],
}

impl Guid {
    /// Constructs a GUID from its ABI fields.
    pub const fn new(data1: u32, data2: u16, data3: u16, data4: [u8; 8]) -> Self {
        Self { data1, data2, data3, data4 }
    }

    /// Constructs a Bluetooth SIG 16-bit UUID in its 128-bit base.
    pub const fn bluetooth(short: u16) -> Self {
        Self::new(short as u32, 0, 0x1000, [0x80, 0, 0, 0x80, 0x5f, 0x9b, 0x34, 0xfb])
    }
}

pub const IID_UNKNOWN: Guid =
    Guid::new(0, 0, 0, [0xc0, 0, 0, 0, 0, 0, 0, 0x46]);
pub const IID_AGILE: Guid =
    Guid::new(0x94ea2b94, 0xe9cc, 0x49e0, [0xc0, 0xff, 0xee, 0x64, 0xca, 0x8f, 0x5b, 0x90]);
pub const IID_ASYNC_INFO: Guid =
    Guid::new(0x36, 0, 0, [0xc0, 0, 0, 0, 0, 0, 0, 0x46]);
pub const IID_CLOSABLE: Guid =
    Guid::new(0x30d5a829, 0x7fa4, 0x4026, [0x83, 0xbb, 0xd7, 0x5b, 0xae, 0x4e, 0xa9, 0x9e]);
pub const IID_BUFFER_BYTE_ACCESS: Guid =
    Guid::new(0x905a0fef, 0xbc53, 0x11df, [0x8c, 0x49, 0, 0x1e, 0x4f, 0xc6, 0x86, 0xda]);
pub const IID_LE_DEVICE_STATICS: Guid =
    Guid::new(0xc8cf1a19, 0xf0b6, 0x4bf0, [0x86, 0x89, 0x41, 0x30, 0x3d, 0xe2, 0xd9, 0xf4]);
pub const IID_LE_DEVICE_STATICS2: Guid =
    Guid::new(0x5f12c06b, 0x3bac, 0x43e8, [0xad, 0x16, 0x56, 0x32, 0x71, 0xbd, 0x41, 0xc2]);
pub const IID_LE_DEVICE3: Guid =
    Guid::new(0xaee9e493, 0x44ac, 0x40dc, [0xaf, 0x33, 0xb2, 0xc1, 0x3c, 0x01, 0xca, 0x46]);
pub const IID_GATT_SERVICE3: Guid =
    Guid::new(0xb293a950, 0x0c53, 0x437c, [0xa9, 0xb3, 0x5c, 0x32, 0x10, 0xc6, 0xe5, 0x69]);
pub const IID_GATT_SERVICES_RESULT: Guid =
    Guid::new(0x171dd3ee, 0x016d, 0x419d, [0x83, 0x8a, 0x57, 0x6c, 0xf4, 0x75, 0xa3, 0xd8]);
pub const IID_GATT_CHARACTERISTICS_RESULT: Guid =
    Guid::new(0x1194945c, 0xb257, 0x4f3e, [0x9d, 0xb7, 0xf6, 0x8b, 0xc9, 0xa9, 0xae, 0xf2]);
pub const IID_BUFFER_FACTORY: Guid =
    Guid::new(0x71af914d, 0xc10f, 0x484b, [0xbc, 0x50, 0x14, 0xbc, 0x62, 0x3b, 0x3a, 0x27]);
pub const IID_CHANGED_ARGS: Guid =
    Guid::new(0xd21bdb54, 0x06e3, 0x4ed8, [0xa2, 0x63, 0xac, 0xfa, 0xc8, 0xba, 0x73, 0x13]);
pub const IID_CHANGED_HANDLER: Guid =
    Guid::new(0xc1f420f6, 0x6292, 0x5760, [0xa2, 0xc9, 0x9d, 0xdf, 0x98, 0x68, 0x3c, 0xfc]);

struct Api {
    ro_initialize: RoInitializeFn,
    ro_uninitialize: RoUninitializeFn,
    create_string: CreateStringFn,
    delete_string: DeleteStringFn,
    raw_string: RawStringFn,
    get_factory: GetFactoryFn,
    activate: ActivateFn,
}

static API: OnceLock<Option<Api>> = OnceLock::new();

fn api() -> Option<&'static Api> {
    API.get_or_init(|| unsafe {
        let wide: Vec<u16> = OsStr::new("combase.dll").encode_wide().chain(Some(0)).collect();
        let module = LoadLibraryW(wide.as_ptr());
        if module == 0 {
            return None;
        }
        unsafe fn symbol<F: Copy>(module: isize, name: &[u8]) -> Option<F> {
            let address = unsafe { GetProcAddress(module, name.as_ptr()) };
            if address.is_null() {
                None
            } else {
                Some(unsafe { std::mem::transmute_copy(&address) })
            }
        }
        Some(Api {
            ro_initialize: symbol(module, b"RoInitialize\0")?,
            ro_uninitialize: symbol(module, b"RoUninitialize\0")?,
            create_string: symbol(module, b"WindowsCreateString\0")?,
            delete_string: symbol(module, b"WindowsDeleteString\0")?,
            raw_string: symbol(module, b"WindowsGetStringRawBuffer\0")?,
            get_factory: symbol(module, b"RoGetActivationFactory\0")?,
            activate: symbol(module, b"RoActivateInstance\0")?,
        })
    }).as_ref()
}

/// Initializes WinRT on the current thread and balances it when the guard drops.
pub struct RoThread {
    active: bool,
}

impl RoThread {
    /// Initializes the current thread for multithreaded WinRT calls.
    pub fn new() -> Option<Self> {
        let hr = unsafe { (api()?.ro_initialize)(1) };
        (hr >= 0).then(|| Self { active: true })
    }
}

impl Drop for RoThread {
    fn drop(&mut self) {
        if self.active {
            if let Some(api) = api() {
                unsafe { (api.ro_uninitialize)() };
            }
        }
    }
}

/// Owns a Windows Runtime HSTRING.
pub struct HString(HStringRaw);

impl HString {
    /// Creates an HSTRING from Rust text.
    pub fn new(value: &str) -> Option<Self> {
        let units: Vec<u16> = value.encode_utf16().collect();
        let mut raw = ptr::null_mut();
        let hr = unsafe {
            (api()?.create_string)(units.as_ptr(), units.len().try_into().ok()?, &mut raw)
        };
        (hr >= 0).then(|| Self(raw))
    }

    /// Returns the HSTRING's raw ABI value.
    pub fn raw(&self) -> HStringRaw {
        self.0
    }

    /// Copies the HSTRING contents into a Rust string.
    pub fn to_string_lossy(&self) -> String {
        let Some(api) = api() else { return String::new() };
        let mut len = 0;
        let raw = unsafe { (api.raw_string)(self.0, &mut len) };
        if raw.is_null() || len == 0 {
            String::new()
        } else {
            let units = unsafe { std::slice::from_raw_parts(raw, len as usize) };
            String::from_utf16_lossy(units)
        }
    }

    /// Takes ownership of an HSTRING returned by a WinRT method.
    pub unsafe fn from_raw(raw: HStringRaw) -> Option<Self> {
        (!raw.is_null()).then(|| Self(raw))
    }
}

impl Drop for HString {
    fn drop(&mut self) {
        if let Some(api) = api() {
            unsafe { (api.delete_string)(self.0) };
        }
    }
}

/// Owns one COM or WinRT interface reference.
pub struct Com(*mut c_void);

// WinRT objects used here are agile or are retained and called on their owning thread.
unsafe impl Sync for Com {}

impl Com {
    /// Takes ownership of a non-null interface pointer returned by COM.
    /// (Never `then_some` with something that has a `Drop`: it is made before the check, and dropped if that fails.)
    pub unsafe fn from_raw(raw: *mut c_void) -> Option<Self> {
        (!raw.is_null()).then(|| Self(raw))
    }

    /// Returns the interface pointer for ABI calls.
    pub fn raw(&self) -> *mut c_void {
        self.0
    }

    /// Queries this object for another interface.
    pub fn query(&self, iid: Guid) -> Option<Self> {
        let mut raw = ptr::null_mut();
        let f: unsafe extern "system" fn(
            *mut c_void,
            *const Guid,
            *mut *mut c_void,
        ) -> HResult = unsafe { self.slot(0) };
        let hr = unsafe { f(self.0, &iid, &mut raw) };
        if hr < 0 {
            None
        } else {
            unsafe { Self::from_raw(raw) }
        }
    }

    /// Loads a typed function pointer from this interface's vtable.
    pub unsafe fn slot<F: Copy>(&self, index: usize) -> F {
        let table = unsafe { *(self.0 as *const *const *const c_void) };
        let address = unsafe { *table.add(index) };
        unsafe { std::mem::transmute_copy(&address) }
    }

    /// Calls IClosable.Close when the object supports it.
    pub fn close(&self) {
        if let Some(closable) = self.query(IID_CLOSABLE) {
            let f: unsafe extern "system" fn(*mut c_void) -> HResult =
                unsafe { closable.slot(6) };
            unsafe { f(closable.raw()) };
        }
    }
}

impl Clone for Com {
    fn clone(&self) -> Self {
        let f: unsafe extern "system" fn(*mut c_void) -> u32 = unsafe { self.slot(1) };
        unsafe { f(self.0) };
        Self(self.0)
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        let f: unsafe extern "system" fn(*mut c_void) -> u32 = unsafe { self.slot(2) };
        unsafe { f(self.0) };
    }
}

/// Gets a WinRT activation factory by runtime class name and interface ID.
pub fn get_activation_factory(class: &str, iid: Guid) -> Option<Com> {
    let name = HString::new(class)?;
    let mut raw = ptr::null_mut();
    let hr = unsafe { (api()?.get_factory)(name.raw(), &iid, &mut raw) };
    if hr < 0 {
        None
    } else {
        unsafe { Com::from_raw(raw) }
    }
}

/// Activates a WinRT runtime class by name.
pub fn activate_instance(class: &str) -> Option<Com> {
    let name = HString::new(class)?;
    let mut raw = ptr::null_mut();
    let hr = unsafe { (api()?.activate)(name.raw(), &mut raw) };
    if hr < 0 {
        None
    } else {
        unsafe { Com::from_raw(raw) }
    }
}

/// Waits for an IAsyncOperation whose result is an interface pointer.
pub fn await_object(operation: Com, timeout: Duration) -> Option<Com> {
    let info = operation.query(IID_ASYNC_INFO)?;
    let deadline = Instant::now() + timeout;
    loop {
        let mut status = 0i32;
        let get_status: unsafe extern "system" fn(*mut c_void, *mut i32) -> HResult =
            unsafe { info.slot(7) };
        if (unsafe { get_status(info.raw(), &mut status) }) < 0 {
            return None;
        }
        if status == 1 {
            let mut raw = ptr::null_mut();
            let results: unsafe extern "system" fn(
                *mut c_void,
                *mut *mut c_void,
            ) -> HResult = unsafe { operation.slot(8) };
            return if (unsafe { results(operation.raw(), &mut raw) }) >= 0 {
                unsafe { Com::from_raw(raw) }
            } else {
                None
            };
        }
        if status != 0 {
            return None;
        }
        if Instant::now() >= deadline {
            let cancel: unsafe extern "system" fn(*mut c_void) -> HResult =
                unsafe { info.slot(9) };
            unsafe { cancel(info.raw()) };
            return None;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Waits for an IAsyncOperation whose result is an integer status.
pub fn await_status(operation: Com, timeout: Duration) -> Option<i32> {
    let info = operation.query(IID_ASYNC_INFO)?;
    let deadline = Instant::now() + timeout;
    loop {
        let mut status = 0i32;
        let get_status: unsafe extern "system" fn(*mut c_void, *mut i32) -> HResult =
            unsafe { info.slot(7) };
        if (unsafe { get_status(info.raw(), &mut status) }) < 0 {
            return None;
        }
        if status == 1 {
            let mut result = -1;
            let results: unsafe extern "system" fn(*mut c_void, *mut i32) -> HResult =
                unsafe { operation.slot(8) };
            return ((unsafe { results(operation.raw(), &mut result) }) >= 0)
                .then_some(result);
        }
        if status != 0 {
            return None;
        }
        if Instant::now() >= deadline {
            let cancel: unsafe extern "system" fn(*mut c_void) -> HResult =
                unsafe { info.slot(9) };
            unsafe { cancel(info.raw()) };
            return None;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Copies the bytes from a WinRT IBuffer while its storage is alive.
pub fn read_buffer(buffer: &Com) -> Option<Vec<u8>> {
    let mut len = 0u32;
    let length: unsafe extern "system" fn(*mut c_void, *mut u32) -> HResult =
        unsafe { buffer.slot(7) };
    if (unsafe { length(buffer.raw(), &mut len) }) < 0 {
        return None;
    }
    let access = buffer.query(IID_BUFFER_BYTE_ACCESS)?;
    let mut data = ptr::null_mut();
    let get_data: unsafe extern "system" fn(*mut c_void, *mut *mut u8) -> HResult =
        unsafe { access.slot(3) };
    if (unsafe { get_data(access.raw(), &mut data) }) < 0 || data.is_null() {
        return None;
    }
    Some(unsafe { std::slice::from_raw_parts(data, len as usize) }.to_vec())
}

#[repr(C)]
struct DelegateVtable {
    query: unsafe extern "system" fn(*mut c_void, *const Guid, *mut *mut c_void) -> HResult,
    add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
    release: unsafe extern "system" fn(*mut c_void) -> u32,
    invoke: unsafe extern "system" fn(*mut c_void, *mut c_void, *mut c_void) -> HResult,
}

#[repr(C)]
struct Delegate {
    vtable: *const DelegateVtable,
    refs: AtomicU32,
    iid: Guid,
    callback: Box<dyn Fn(*mut c_void, *mut c_void) + Send + Sync>,
}

unsafe extern "system" fn delegate_query(
    this: *mut c_void,
    iid: *const Guid,
    out: *mut *mut c_void,
) -> HResult {
    if iid.is_null() || out.is_null() {
        return 0x80004003u32 as i32;
    }
    let object = unsafe { &*(this as *const Delegate) };
    unsafe { *out = ptr::null_mut() };
    if unsafe { *iid } == IID_UNKNOWN
        || unsafe { *iid } == IID_AGILE
        || unsafe { *iid } == object.iid
    {
        unsafe { *out = this };
        unsafe { delegate_add_ref(this) };
        0
    } else {
        0x80004002u32 as i32
    }
}

unsafe extern "system" fn delegate_add_ref(this: *mut c_void) -> u32 {
    let object = unsafe { &*(this as *const Delegate) };
    object.refs.fetch_add(1, Ordering::Relaxed) + 1
}

unsafe extern "system" fn delegate_release(this: *mut c_void) -> u32 {
    let object = unsafe { &*(this as *const Delegate) };
    let remaining = object.refs.fetch_sub(1, Ordering::AcqRel) - 1;
    if remaining == 0 {
        unsafe { drop(Box::from_raw(this as *mut Delegate)) };
    }
    remaining
}

unsafe extern "system" fn delegate_invoke(
    this: *mut c_void,
    sender: *mut c_void,
    args: *mut c_void,
) -> HResult {
    let object = unsafe { &*(this as *const Delegate) };
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        (object.callback)(sender, args);
    }));
    0
}

static DELEGATE_VTABLE: DelegateVtable = DelegateVtable {
    query: delegate_query,
    add_ref: delegate_add_ref,
    release: delegate_release,
    invoke: delegate_invoke,
};

/// Creates a TypedEventHandler delegate for the supplied interface ID.
pub fn typed_event_handler(
    iid: Guid,
    callback: impl Fn(*mut c_void, *mut c_void) + Send + Sync + 'static,
) -> Com {
    let object = Box::new(Delegate {
        vtable: &DELEGATE_VTABLE,
        refs: AtomicU32::new(1),
        iid,
        callback: Box::new(callback),
    });
    Com(Box::into_raw(object) as *mut c_void)
}

fn call_object(operation_owner: &Com, index: usize) -> Option<Com> {
    let mut raw = ptr::null_mut();
    let f: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> HResult =
        unsafe { operation_owner.slot(index) };
    if (unsafe { f(operation_owner.raw(), &mut raw) }) < 0 {
        None
    } else {
        unsafe { Com::from_raw(raw) }
    }
}

fn first_gatt_item(result: Com, expected: Guid, exactly_one: bool) -> Option<Com> {
    let result = result.query(expected)?;
    let mut status = -1;
    let get_status: unsafe extern "system" fn(*mut c_void, *mut i32) -> HResult =
        unsafe { result.slot(6) };
    if (unsafe { get_status(result.raw(), &mut status) }) < 0 || status != 0 {
        return None;
    }
    let view = call_object(&result, 8)?;
    let mut size = 0;
    let get_size: unsafe extern "system" fn(*mut c_void, *mut u32) -> HResult =
        unsafe { view.slot(7) };
    if (unsafe { get_size(view.raw(), &mut size) }) < 0
        || size == 0
        || (exactly_one && size != 1)
    {
        return None;
    }
    let mut item = ptr::null_mut();
    let get_at: unsafe extern "system" fn(
        *mut c_void,
        u32,
        *mut *mut c_void,
    ) -> HResult = unsafe { view.slot(6) };
    if (unsafe { get_at(view.raw(), 0, &mut item) }) < 0 {
        None
    } else {
        unsafe { Com::from_raw(item) }
    }
}

/// Opens a BLE device by address, optionally using the public or random address type.
pub fn open_ble_device(
    address: u64,
    random_address: Option<bool>,
    fallback_default: bool,
    timeout: Duration,
) -> Option<Com> {
    let class = "Windows.Devices.Bluetooth.BluetoothLEDevice";
    if let Some(random) = random_address {
        if let Some(factory) = get_activation_factory(class, IID_LE_DEVICE_STATICS2) {
            let mut raw = ptr::null_mut();
            let f: unsafe extern "system" fn(
                *mut c_void,
                u64,
                i32,
                *mut *mut c_void,
            ) -> HResult = unsafe { factory.slot(12) };
            if (unsafe { f(factory.raw(), address, i32::from(random), &mut raw) }) >= 0 {
                if let Some(operation) = unsafe { Com::from_raw(raw) } {
                    if let Some(device) = await_object(operation, timeout) {
                        return Some(device);
                    }
                }
            }
        }
        if !fallback_default {
            return None;
        }
    }
    let factory = get_activation_factory(class, IID_LE_DEVICE_STATICS)?;
    let mut raw = ptr::null_mut();
    let f: unsafe extern "system" fn(
        *mut c_void,
        u64,
        *mut *mut c_void,
    ) -> HResult = unsafe { factory.slot(7) };
    if (unsafe { f(factory.raw(), address, &mut raw) }) < 0 {
        return None;
    }
    await_object(unsafe { Com::from_raw(raw) }?, timeout)
}

/// Gets the first matching GATT service using the requested Windows cache mode.
pub fn find_service(
    device: &Com,
    uuid: Guid,
    uncached: bool,
    populate_first: bool,
    exactly_one: bool,
    timeout: Duration,
) -> Option<Com> {
    let device = device.query(IID_LE_DEVICE3)?;
    if populate_first {
        if let Some(operation) = call_object(&device, 8) {
            let _ = await_object(operation, timeout);
        }
    }
    let mut raw = ptr::null_mut();
    let f: unsafe extern "system" fn(
        *mut c_void,
        Guid,
        i32,
        *mut *mut c_void,
    ) -> HResult = unsafe { device.slot(11) };
    if (unsafe { f(device.raw(), uuid, i32::from(uncached), &mut raw) }) < 0 {
        return None;
    }
    first_gatt_item(
        await_object(unsafe { Com::from_raw(raw) }?, timeout)?,
        IID_GATT_SERVICES_RESULT,
        exactly_one,
    )
}

/// Gets the first matching GATT characteristic using the requested Windows cache mode.
pub fn find_characteristic(
    service: &Com,
    uuid: Guid,
    uncached: bool,
    exactly_one: bool,
    timeout: Duration,
) -> Option<Com> {
    let service = service.query(IID_GATT_SERVICE3)?;
    let mut raw = ptr::null_mut();
    let f: unsafe extern "system" fn(
        *mut c_void,
        Guid,
        i32,
        *mut *mut c_void,
    ) -> HResult = unsafe { service.slot(14) };
    if (unsafe { f(service.raw(), uuid, i32::from(uncached), &mut raw) }) < 0 {
        return None;
    }
    first_gatt_item(
        await_object(unsafe { Com::from_raw(raw) }?, timeout)?,
        IID_GATT_CHARACTERISTICS_RESULT,
        exactly_one,
    )
}

/// Reads a GATT characteristic with uncached data.
pub fn read_characteristic(characteristic: &Com, timeout: Duration) -> Option<Vec<u8>> {
    let mut raw = ptr::null_mut();
    let f: unsafe extern "system" fn(
        *mut c_void,
        i32,
        *mut *mut c_void,
    ) -> HResult = unsafe { characteristic.slot(15) };
    if (unsafe { f(characteristic.raw(), 1, &mut raw) }) < 0 {
        return None;
    }
    let result = await_object(unsafe { Com::from_raw(raw) }?, timeout)?;
    let mut status = -1;
    let get_status: unsafe extern "system" fn(*mut c_void, *mut i32) -> HResult =
        unsafe { result.slot(6) };
    if (unsafe { get_status(result.raw(), &mut status) }) < 0 || status != 0 {
        return None;
    }
    let buffer = call_object(&result, 7)?;
    read_buffer(&buffer)
}

fn buffer_from_bytes(data: &[u8]) -> Option<Com> {
    let factory = get_activation_factory("Windows.Storage.Streams.Buffer", IID_BUFFER_FACTORY)?;
    let mut raw = ptr::null_mut();
    let create: unsafe extern "system" fn(
        *mut c_void,
        u32,
        *mut *mut c_void,
    ) -> HResult = unsafe { factory.slot(6) };
    let length: u32 = data.len().try_into().ok()?;
    if (unsafe { create(factory.raw(), length, &mut raw) }) < 0 {
        return None;
    }
    let buffer = unsafe { Com::from_raw(raw) }?;
    let set_length: unsafe extern "system" fn(*mut c_void, u32) -> HResult =
        unsafe { buffer.slot(8) };
    if (unsafe { set_length(buffer.raw(), length) }) < 0 {
        return None;
    }
    let access = buffer.query(IID_BUFFER_BYTE_ACCESS)?;
    let mut destination = ptr::null_mut();
    let get_data: unsafe extern "system" fn(*mut c_void, *mut *mut u8) -> HResult =
        unsafe { access.slot(3) };
    if (unsafe { get_data(access.raw(), &mut destination) }) < 0 || destination.is_null() {
        return None;
    }
    unsafe { ptr::copy_nonoverlapping(data.as_ptr(), destination, data.len()) };
    Some(buffer)
}

/// Returns the characteristic property bits reported by Windows.
pub fn characteristic_properties(characteristic: &Com) -> Option<i32> {
    let mut properties = 0;
    let f: unsafe extern "system" fn(*mut c_void, *mut i32) -> HResult =
        unsafe { characteristic.slot(7) };
    ((unsafe { f(characteristic.raw(), &mut properties) }) >= 0).then_some(properties)
}

/// Writes exactly the supplied bytes with the requested GATT write option.
pub fn write_characteristic(
    characteristic: &Com,
    data: &[u8],
    without_response: bool,
    timeout: Duration,
) -> bool {
    let Some(buffer) = buffer_from_bytes(data) else { return false };
    let mut raw = ptr::null_mut();
    let f: unsafe extern "system" fn(
        *mut c_void,
        *mut c_void,
        i32,
        *mut *mut c_void,
    ) -> HResult = unsafe { characteristic.slot(17) };
    if (unsafe {
        f(
            characteristic.raw(),
            buffer.raw(),
            i32::from(without_response),
            &mut raw,
        )
    }) < 0
    {
        return false;
    }
    unsafe { Com::from_raw(raw) }
        .and_then(|operation| await_status(operation, timeout))
        == Some(0)
}

/// Writes the characteristic's client configuration: 1 enables notifications, 0 disables them.
pub fn write_cccd(characteristic: &Com, value: i32, timeout: Duration) -> bool {
    let mut raw = ptr::null_mut();
    let f: unsafe extern "system" fn(
        *mut c_void,
        i32,
        *mut *mut c_void,
    ) -> HResult = unsafe { characteristic.slot(19) };
    if (unsafe { f(characteristic.raw(), value, &mut raw) }) < 0 {
        return false;
    }
    unsafe { Com::from_raw(raw) }
        .and_then(|operation| await_status(operation, timeout))
        == Some(0)
}

/// Owns a characteristic value-changed registration and its notification setting.
pub struct Subscription {
    characteristic: Com,
    /// Windows has a reference of its own; this one is only let go with the rest.
    _handler: Com,
    token: i64,
    enabled: bool,
    off_timeout: Duration,
}


impl Drop for Subscription {
    fn drop(&mut self) {
        if self.enabled {
            let _ = write_cccd(&self.characteristic, 0, self.off_timeout);
        }
        let f: unsafe extern "system" fn(*mut c_void, i64) -> HResult =
            unsafe { self.characteristic.slot(21) };
        unsafe { f(self.characteristic.raw(), self.token) };
    }
}

/// Registers a value-changed callback and enables notifications.
pub fn subscribe(
    characteristic: &Com,
    callback: impl Fn(&[u8]) + Send + Sync + 'static,
    timeout: Duration,
    off_timeout: Duration,
) -> Option<Subscription> {
    let handler = typed_event_handler(IID_CHANGED_HANDLER, move |_, args| {
        if args.is_null() {
            return;
        }
        // Event arguments are borrowed; QueryInterface supplies the owned reference.
        let borrowed = unsafe { Com::from_raw(args) };
        let Some(borrowed) = borrowed else { return };
        let changed = borrowed.query(IID_CHANGED_ARGS);
        std::mem::forget(borrowed);
        let Some(changed) = changed else { return };
        let Some(buffer) = call_object(&changed, 6) else { return };
        if let Some(bytes) = read_buffer(&buffer) {
            callback(&bytes);
        }
    });
    let mut token = 0i64;
    let add: unsafe extern "system" fn(
        *mut c_void,
        *mut c_void,
        *mut i64,
    ) -> HResult = unsafe { characteristic.slot(20) };
    if (unsafe { add(characteristic.raw(), handler.raw(), &mut token) }) < 0 {
        return None;
    }
    let enabled = write_cccd(characteristic, 1, timeout);
    let registration = Subscription {
        characteristic: characteristic.clone(),
        _handler: handler,
        token,
        enabled,
        off_timeout,
    };
    if enabled { Some(registration) } else { None }
}

unsafe impl Send for Com {}
