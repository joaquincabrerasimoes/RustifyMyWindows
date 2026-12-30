//! SetupAPI and cfgmgr32 access shared by Windows battery drivers.

use std::ffi::c_void;

pub type Handle = isize;
const INVALID_HANDLE_VALUE: Handle = -1;
const DIGCF_PRESENT: u32 = 0x0000_0002;
const DIGCF_ALLCLASSES: u32 = 0x0000_0004;
const DIGCF_DEVICEINTERFACE: u32 = 0x0000_0010;
const DICS_FLAG_GLOBAL: u32 = 1;
const DIREG_DEV: u32 = 1;
const KEY_READ: u32 = 0x0002_0019;
const REG_SZ: u32 = 1;
const CR_SUCCESS: u32 = 0;
const DEVPROP_TYPE_BYTE: u32 = 3;
const DEVPROP_TYPE_UINT32: u32 = 7;
const DEVPROP_TYPE_GUID: u32 = 13;
const DEVPROP_TYPE_BOOLEAN: u32 = 17;
const DEVPROP_TYPE_STRING: u32 = 18;
const DEVPROP_TYPE_STRING_LIST: u32 = 0x2012;

#[repr(C)]
#[derive(Clone, Copy, Default, Eq, PartialEq)]
pub struct Guid {
    pub data1: u32,
    pub data2: u16,
    pub data3: u16,
    pub data4: [u8; 8],
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct DevPropKey {
    pub fmtid: Guid,
    pub pid: u32,
}

pub const GUID_DEVCLASS_PORTS: Guid = Guid {
    data1: 0x4D36E978,
    data2: 0xE325,
    data3: 0x11CE,
    data4: [0xBF, 0xC1, 0x08, 0x00, 0x2B, 0xE1, 0x03, 0x18],
};
pub const GUID_DEVICE_BATTERY: Guid = Guid {
    data1: 0x72631E54,
    data2: 0x78A4,
    data3: 0x11D0,
    data4: [0xBC, 0xF7, 0x00, 0xAA, 0x00, 0xB7, 0xB3, 0x2A],
};
pub const DEVPKEY_DEVICE_CONTAINER_ID: DevPropKey = DevPropKey {
    fmtid: Guid {
        data1: 0x8C7ED206,
        data2: 0x3F8A,
        data3: 0x4827,
        data4: [0xB3, 0xAB, 0xAE, 0x9E, 0x1F, 0xAE, 0xFC, 0x6C],
    },
    pid: 2,
};
pub const DEVPKEY_DEVICE_FRIENDLY_NAME: DevPropKey = DevPropKey {
    fmtid: Guid {
        data1: 0xA45C254E,
        data2: 0xDF1C,
        data3: 0x4EFD,
        data4: [0x80, 0x20, 0x67, 0xD1, 0x46, 0xA8, 0x50, 0xE0],
    },
    pid: 14,
};
pub const DEVPKEY_DEVICE_DEVICE_DESC: DevPropKey = DevPropKey {
    fmtid: Guid {
        data1: 0xA45C254E,
        data2: 0xDF1C,
        data3: 0x4EFD,
        data4: [0x80, 0x20, 0x67, 0xD1, 0x46, 0xA8, 0x50, 0xE0],
    },
    pid: 2,
};
pub const DEVPKEY_DEVICE_HARDWARE_IDS: DevPropKey = DevPropKey {
    fmtid: Guid {
        data1: 0xA45C254E,
        data2: 0xDF1C,
        data3: 0x4EFD,
        data4: [0x80, 0x20, 0x67, 0xD1, 0x46, 0xA8, 0x50, 0xE0],
    },
    pid: 3,
};
/// The driver of Windows, and the class it has in the Device Manager (for trace.rs).
pub const DEVPKEY_DEVICE_SERVICE: DevPropKey = DevPropKey { fmtid: DEVPKEY_DEVICE_DEVICE_DESC.fmtid, pid: 6 };
pub const DEVPKEY_DEVICE_CLASS: DevPropKey = DevPropKey { fmtid: DEVPKEY_DEVICE_DEVICE_DESC.fmtid, pid: 9 };

pub const DEVPKEY_DEVICE_IS_CONNECTED: DevPropKey = DevPropKey {
    fmtid: Guid {
        data1: 0x83DA6326,
        data2: 0x97A6,
        data3: 0x4088,
        data4: [0x94, 0x53, 0xA1, 0x92, 0x3F, 0x57, 0x3B, 0x29],
    },
    pid: 15,
};
pub const DEVPKEY_BLUETOOTH_BATTERY: DevPropKey = DevPropKey {
    fmtid: Guid {
        data1: 0x104EA319,
        data2: 0x6EE2,
        data3: 0x4701,
        data4: [0xBD, 0x47, 0x8D, 0xDB, 0xF4, 0x25, 0xBB, 0xE5],
    },
    pid: 2,
};
pub const DEVPKEY_BLUETOOTH_CLASS_OF_DEVICE: DevPropKey = DevPropKey {
    fmtid: Guid {
        data1: 0x2BD67D8B,
        data2: 0x8BEB,
        data3: 0x48D5,
        data4: [0x87, 0xE0, 0x6C, 0xDA, 0x34, 0x28, 0x04, 0x0A],
    },
    pid: 10,
};

#[repr(C)]
struct DevInfoData {
    size: u32,
    class_guid: Guid,
    dev_inst: u32,
    reserved: usize,
}

#[repr(C)]
struct DeviceInterfaceData {
    size: u32,
    interface_class_guid: Guid,
    flags: u32,
    reserved: usize,
}

#[link(name = "setupapi", kind = "raw-dylib")]
unsafe extern "system" {
    fn SetupDiGetClassDevsW(
        class_guid: *const Guid,
        enumerator: *const u16,
        parent: Handle,
        flags: u32,
    ) -> Handle;
    fn SetupDiCreateDeviceInfoList(class_guid: *const Guid, parent: Handle) -> Handle;
    fn SetupDiDestroyDeviceInfoList(set: Handle) -> i32;
    fn SetupDiEnumDeviceInfo(set: Handle, index: u32, data: *mut DevInfoData) -> i32;
    fn SetupDiEnumDeviceInterfaces(
        set: Handle,
        data: *const DevInfoData,
        class_guid: *const Guid,
        index: u32,
        interface_data: *mut DeviceInterfaceData,
    ) -> i32;
    fn SetupDiGetDeviceInterfaceDetailW(
        set: Handle,
        interface_data: *mut DeviceInterfaceData,
        detail: *mut c_void,
        size: u32,
        needed: *mut u32,
        device_data: *mut DevInfoData,
    ) -> i32;
    fn SetupDiOpenDeviceInterfaceW(
        set: Handle,
        path: *const u16,
        flags: u32,
        interface_data: *mut DeviceInterfaceData,
    ) -> i32;
    fn SetupDiGetDeviceInstanceIdW(
        set: Handle,
        data: *mut DevInfoData,
        buffer: *mut u16,
        size: u32,
        needed: *mut u32,
    ) -> i32;
    fn SetupDiGetDevicePropertyW(
        set: Handle,
        data: *mut DevInfoData,
        key: *const DevPropKey,
        prop_type: *mut u32,
        buffer: *mut u8,
        size: u32,
        needed: *mut u32,
        flags: u32,
    ) -> i32;
    fn SetupDiOpenDevRegKey(
        set: Handle,
        data: *mut DevInfoData,
        scope: u32,
        profile: u32,
        key_type: u32,
        access: u32,
    ) -> Handle;
}

#[link(name = "advapi32", kind = "raw-dylib")]
unsafe extern "system" {
    fn RegQueryValueExW(
        key: Handle,
        name: *const u16,
        reserved: *mut u32,
        kind: *mut u32,
        value: *mut u8,
        length: *mut u32,
    ) -> i32;
    fn RegCloseKey(key: Handle) -> i32;
}

#[link(name = "cfgmgr32", kind = "raw-dylib")]
unsafe extern "system" {
    fn CM_Get_DevNode_Status(status: *mut u32, problem: *mut u32, dev_inst: u32, flags: u32)
        -> u32;
}

pub struct Device {
    pub instance_id: String,
    pub hardware_ids: Vec<String>,
    pub name: String,
    pub container_id: Option<String>,
    pub connected: Option<bool>,
    pub port_name: Option<String>,
    pub dev_inst: u32,
    properties: Vec<(DevPropKey, u32, Vec<u8>)>,
}

impl Device {
    /// Returns a raw Windows device property and its DEVPROPTYPE when it was collected.
    pub fn property(&self, key: &DevPropKey) -> Option<(u32, &[u8])> {
        self.properties
            .iter()
            .find(|(candidate, _, _)| candidate.pid == key.pid && candidate.fmtid == key.fmtid)
            .map(|(_, kind, bytes)| (*kind, bytes.as_slice()))
    }

    /// Reads a collected byte property.
    pub fn byte_property(&self, key: &DevPropKey) -> Option<u8> {
        let (kind, bytes) = self.property(key)?;
        (kind == DEVPROP_TYPE_BYTE).then(|| bytes.first().copied()).flatten()
    }

    /// Reads a collected 32 bit unsigned property.
    pub fn u32_property(&self, key: &DevPropKey) -> Option<u32> {
        let (kind, bytes) = self.property(key)?;
        if kind != DEVPROP_TYPE_UINT32 {
            return None;
        }
        Some(u32::from_le_bytes(bytes.get(..4)?.try_into().ok()?))
    }

    /// Reads a collected string or the first string in a string-list property.
    pub fn string_property(&self, key: &DevPropKey) -> Option<String> {
        let (kind, bytes) = self.property(key)?;
        if kind != DEVPROP_TYPE_STRING && kind != DEVPROP_TYPE_STRING_LIST {
            return None;
        }
        Some(first_string(bytes))
    }

    /// Reports the cfgmgr32 status and problem code of this device node.
    pub fn node_status(&self) -> Option<(u32, u32)> {
        let (mut status, mut problem) = (0, 0);
        (unsafe { CM_Get_DevNode_Status(&mut status, &mut problem, self.dev_inst, 0) }
            == CR_SUCCESS)
            .then_some((status, problem))
    }

}

struct DeviceSet(Handle);
impl Drop for DeviceSet {
    fn drop(&mut self) {
        unsafe {
            SetupDiDestroyDeviceInfoList(self.0);
        }
    }
}

fn wide_string(words: &[u16]) -> String {
    String::from_utf16_lossy(&words[..words.iter().position(|&word| word == 0).unwrap_or(words.len())])
}

fn first_string(bytes: &[u8]) -> String {
    let words: Vec<u16> = bytes
        .chunks_exact(2)
        .map(|chunk| u16::from_le_bytes([chunk[0], chunk[1]]))
        .collect();
    wide_string(&words)
}

fn string_list(bytes: &[u8]) -> Vec<String> {
    let words: Vec<u16> = bytes
        .chunks_exact(2)
        .map(|chunk| u16::from_le_bytes([chunk[0], chunk[1]]))
        .collect();
    words
        .split(|&word| word == 0)
        .take_while(|part| !part.is_empty())
        .map(String::from_utf16_lossy)
        .collect()
}

fn get_property(
    set: Handle,
    data: &mut DevInfoData,
    key: &DevPropKey,
) -> Option<(u32, Vec<u8>)> {
    let (mut kind, mut needed) = (0, 0);
    unsafe {
        SetupDiGetDevicePropertyW(
            set,
            data,
            key,
            &mut kind,
            std::ptr::null_mut(),
            0,
            &mut needed,
            0,
        );
    }
    if needed == 0 || needed > 65_536 {
        return None;
    }
    let mut bytes = vec![0u8; needed as usize];
    if unsafe {
        SetupDiGetDevicePropertyW(
            set,
            data,
            key,
            &mut kind,
            bytes.as_mut_ptr(),
            needed,
            &mut needed,
            0,
        )
    } == 0
    {
        return None;
    }
    bytes.truncate(needed as usize);
    Some((kind, bytes))
}

fn read_port_name(set: Handle, data: &mut DevInfoData) -> Option<String> {
    let key = unsafe { SetupDiOpenDevRegKey(set, data, DICS_FLAG_GLOBAL, 0, DIREG_DEV, KEY_READ) };
    if key == INVALID_HANDLE_VALUE {
        return None;
    }
    let name: Vec<u16> = "PortName".encode_utf16().chain(Some(0)).collect();
    let mut buffer = [0u16; 32];
    let mut length = (buffer.len() * 2 - 2) as u32;
    let mut kind = 0;
    let result = unsafe {
        RegQueryValueExW(
            key,
            name.as_ptr(),
            std::ptr::null_mut(),
            &mut kind,
            buffer.as_mut_ptr().cast(),
            &mut length,
        )
    };
    unsafe {
        RegCloseKey(key);
    }
    (result == 0 && kind == REG_SZ).then(|| wide_string(&buffer))
}

fn guid_string(guid: &Guid) -> String {
    format!(
        "{{{:08X}-{:04X}-{:04X}-{:02X}{:02X}-{:02X}{:02X}{:02X}{:02X}{:02X}{:02X}}}",
        guid.data1,
        guid.data2,
        guid.data3,
        guid.data4[0],
        guid.data4[1],
        guid.data4[2],
        guid.data4[3],
        guid.data4[4],
        guid.data4[5],
        guid.data4[6],
        guid.data4[7]
    )
}

fn collect_device(set: Handle, data: &mut DevInfoData) -> Option<Device> {
    let mut instance = vec![0u16; 512];
    if unsafe {
        SetupDiGetDeviceInstanceIdW(
            set,
            data,
            instance.as_mut_ptr(),
            instance.len() as u32,
            std::ptr::null_mut(),
        )
    } == 0
    {
        return None;
    }
    let keys = [
        DEVPKEY_DEVICE_HARDWARE_IDS,
        DEVPKEY_DEVICE_FRIENDLY_NAME,
        DEVPKEY_DEVICE_DEVICE_DESC,
        DEVPKEY_DEVICE_CONTAINER_ID,
        DEVPKEY_DEVICE_IS_CONNECTED,
        DEVPKEY_BLUETOOTH_BATTERY,
        DEVPKEY_BLUETOOTH_CLASS_OF_DEVICE,
        DEVPKEY_DEVICE_SERVICE,
        DEVPKEY_DEVICE_CLASS,
    ];
    let properties: Vec<_> = keys
        .iter()
        .filter_map(|key| get_property(set, data, key).map(|(kind, bytes)| (*key, kind, bytes)))
        .collect();
    let mut device = Device {
        instance_id: wide_string(&instance),
        hardware_ids: Vec::new(),
        name: String::new(),
        container_id: None,
        connected: None,
        port_name: read_port_name(set, data),
        dev_inst: data.dev_inst,
        properties,
    };
    if let Some((_, bytes)) = device.property(&DEVPKEY_DEVICE_HARDWARE_IDS) {
        device.hardware_ids = string_list(bytes);
    }
    device.name = device
        .string_property(&DEVPKEY_DEVICE_FRIENDLY_NAME)
        .filter(|name| !name.is_empty())
        .or_else(|| device.string_property(&DEVPKEY_DEVICE_DEVICE_DESC))
        .unwrap_or_default();
    if let Some((kind, bytes)) = device.property(&DEVPKEY_DEVICE_CONTAINER_ID) {
        if kind == DEVPROP_TYPE_GUID && bytes.len() >= 16 {
            let guid = Guid {
                data1: u32::from_le_bytes(bytes[0..4].try_into().ok()?),
                data2: u16::from_le_bytes(bytes[4..6].try_into().ok()?),
                data3: u16::from_le_bytes(bytes[6..8].try_into().ok()?),
                data4: bytes[8..16].try_into().ok()?,
            };
            device.container_id = Some(guid_string(&guid));
        }
    }
    if let Some((kind, bytes)) = device.property(&DEVPKEY_DEVICE_IS_CONNECTED) {
        if kind == DEVPROP_TYPE_BOOLEAN {
            device.connected = bytes.first().map(|&value| value != 0);
        }
    }
    Some(device)
}

/// Enumerates device nodes of a setup class, optionally limited to present nodes.
pub fn devices_of_class(class: &Guid, present: bool) -> Vec<Device> {
    let flags = if present { DIGCF_PRESENT } else { 0 };
    let handle = unsafe { SetupDiGetClassDevsW(class, std::ptr::null(), 0, flags) };
    if handle == INVALID_HANDLE_VALUE {
        return Vec::new();
    }
    let set = DeviceSet(handle);
    let mut devices = Vec::new();
    for index in 0.. {
        let mut data: DevInfoData = unsafe { std::mem::zeroed() };
        data.size = std::mem::size_of::<DevInfoData>() as u32;
        if unsafe { SetupDiEnumDeviceInfo(set.0, index, &mut data) } == 0 {
            break;
        }
        if let Some(device) = collect_device(set.0, &mut data) {
            devices.push(device);
        }
    }
    devices
}

/// Enumerates present device nodes from every setup class.
pub fn all_present_devices() -> Vec<Device> {
    let handle = unsafe {
        SetupDiGetClassDevsW(
            std::ptr::null(),
            std::ptr::null(),
            0,
            DIGCF_ALLCLASSES | DIGCF_PRESENT,
        )
    };
    if handle == INVALID_HANDLE_VALUE {
        return Vec::new();
    }
    let set = DeviceSet(handle);
    let mut devices = Vec::new();
    for index in 0.. {
        let mut data: DevInfoData = unsafe { std::mem::zeroed() };
        data.size = std::mem::size_of::<DevInfoData>() as u32;
        if unsafe { SetupDiEnumDeviceInfo(set.0, index, &mut data) } == 0 {
            break;
        }
        if let Some(device) = collect_device(set.0, &mut data) {
            devices.push(device);
        }
    }
    devices
}

/// Enumerates present interface paths for one interface GUID.
pub fn interface_paths(class: &Guid) -> Vec<String> {
    let handle = unsafe {
        SetupDiGetClassDevsW(
            class,
            std::ptr::null(),
            0,
            DIGCF_PRESENT | DIGCF_DEVICEINTERFACE,
        )
    };
    if handle == INVALID_HANDLE_VALUE {
        return Vec::new();
    }
    let set = DeviceSet(handle);
    let mut paths = Vec::new();
    for index in 0.. {
        let mut interface: DeviceInterfaceData = unsafe { std::mem::zeroed() };
        interface.size = std::mem::size_of::<DeviceInterfaceData>() as u32;
        if unsafe {
            SetupDiEnumDeviceInterfaces(set.0, std::ptr::null(), class, index, &mut interface)
        } == 0
        {
            break;
        }
        let mut needed = 0;
        unsafe {
            SetupDiGetDeviceInterfaceDetailW(
                set.0,
                &mut interface,
                std::ptr::null_mut(),
                0,
                &mut needed,
                std::ptr::null_mut(),
            );
        }
        if needed < 8 || needed > 65_536 {
            continue;
        }
        let mut buffer = vec![0usize; (needed as usize + std::mem::size_of::<usize>() - 1)
            / std::mem::size_of::<usize>()];
        let detail = buffer.as_mut_ptr().cast::<u8>();
        unsafe {
            *(detail.cast::<u32>()) = if cfg!(target_pointer_width = "64") { 8 } else { 6 };
        }
        if unsafe {
            SetupDiGetDeviceInterfaceDetailW(
                set.0,
                &mut interface,
                detail.cast(),
                needed,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            )
        } == 0
        {
            continue;
        }
        let words = (needed as usize - 4) / 2;
        let path = unsafe { std::slice::from_raw_parts(detail.add(4).cast::<u16>(), words) };
        paths.push(wide_string(path));
    }
    paths
}

/// Gets the physical container ID for an already known device interface path.
pub fn interface_container_id(path: &str) -> Option<String> {
    let handle = unsafe { SetupDiCreateDeviceInfoList(std::ptr::null(), 0) };
    if handle == INVALID_HANDLE_VALUE {
        return None;
    }
    let set = DeviceSet(handle);
    let wide: Vec<u16> = path.encode_utf16().chain(Some(0)).collect();
    let mut interface: DeviceInterfaceData = unsafe { std::mem::zeroed() };
    interface.size = std::mem::size_of::<DeviceInterfaceData>() as u32;
    if unsafe { SetupDiOpenDeviceInterfaceW(set.0, wide.as_ptr(), 0, &mut interface) } == 0 {
        return None;
    }
    let mut data: DevInfoData = unsafe { std::mem::zeroed() };
    data.size = std::mem::size_of::<DevInfoData>() as u32;
    unsafe {
        SetupDiGetDeviceInterfaceDetailW(
            set.0,
            &mut interface,
            std::ptr::null_mut(),
            0,
            std::ptr::null_mut(),
            &mut data,
        );
    }
    if data.dev_inst == 0 {
        return None;
    }
    let (kind, bytes) = get_property(set.0, &mut data, &DEVPKEY_DEVICE_CONTAINER_ID)?;
    if kind != DEVPROP_TYPE_GUID || bytes.len() < 16 {
        return None;
    }
    let guid = Guid {
        data1: u32::from_le_bytes(bytes.get(0..4)?.try_into().ok()?),
        data2: u16::from_le_bytes(bytes.get(4..6)?.try_into().ok()?),
        data3: u16::from_le_bytes(bytes.get(6..8)?.try_into().ok()?),
        data4: bytes.get(8..16)?.try_into().ok()?,
    };
    Some(guid_string(&guid))
}
