//! Read-only directory enumeration experiment. No shell DLLs or per-entry file opens.

use std::ffi::c_void;
use std::os::windows::ffi::OsStrExt;
use std::ptr;
use std::time::Instant;

type Handle = isize;
const INVALID_HANDLE: Handle = -1;
const FILE_LIST_DIRECTORY: u32 = 1;
const SHARE_ALL: u32 = 7;
const OPEN_EXISTING: u32 = 3;
const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
const FILE_ID_EXTD_DIRECTORY_INFO: i32 = 19;
const ERROR_NO_MORE_FILES: u32 = 18;
const ERROR_HANDLE_EOF: u32 = 38;
const ERROR_INVALID_FUNCTION: u32 = 1;
const ERROR_NOT_SUPPORTED: u32 = 50;
const ERROR_INVALID_PARAMETER: u32 = 87;
const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
const FILE_ATTRIBUTE_OFFLINE: u32 = 0x1000;
const FILE_ATTRIBUTE_RECALL_ON_OPEN: u32 = 0x40000;
const FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS: u32 = 0x400000;

#[link(name = "kernel32", kind = "raw-dylib")]
extern "system" {
    fn CreateFileW(
        name: *const u16, access: u32, share: u32, security: *const c_void, disposition: u32, flags: u32, template: Handle,
    ) -> Handle;
    fn CloseHandle(handle: Handle) -> i32;
    fn GetModuleHandleW(name: *const u16) -> Handle;
    fn GetProcAddress(module: Handle, name: *const u8) -> *const c_void;
    fn FindFirstFileExW(name: *const u16, level: i32, data: *mut Win32FindData, search: i32, filter: *const c_void, flags: u32) -> Handle;
    fn FindNextFileW(handle: Handle, data: *mut Win32FindData) -> i32;
    fn FindClose(handle: Handle) -> i32;
    fn GetLastError() -> u32;
    fn GetFullPathNameW(name: *const u16, size: u32, out: *mut u16, part: *mut *mut u16) -> u32;
}

type QueryDirectory = unsafe extern "system" fn(Handle, i32, *mut c_void, u32) -> i32;

fn query_export() -> Option<QueryDirectory> {
    let module = unsafe { GetModuleHandleW(wide("kernel32.dll").as_ptr()) };
    if module == 0 {
        return None;
    }
    let address = unsafe { GetProcAddress(module, b"GetFileInformationByHandleEx\0".as_ptr()) };
    if address.is_null() {
        return None;
    }
    Some(unsafe { std::mem::transmute::<*const c_void, QueryDirectory>(address) })
}

#[repr(C)]
struct Win32FindData {
    attributes: u32,
    created: [u32; 2],
    accessed: [u32; 2],
    written: [u32; 2],
    size_high: u32,
    size_low: u32,
    reserved: [u32; 2],
    name: [u16; 260],
    alternate: [u16; 14],
}

#[derive(Clone, Copy)]
struct Entry {
    name_start: usize,
    name_len: usize,
    key_start: usize,
    attrs: u32,
    tag: u32,
}

struct Listing {
    // Names and sort keys share an arena; no String is made for an entry.
    arena: Vec<u16>,
    entries: Vec<Entry>,
}

impl Listing {
    fn new() -> Self {
        Self { arena: Vec::new(), entries: Vec::new() }
    }

    fn push(&mut self, name: &[u16], attrs: u32, tag: u32) {
        if name == [b'.' as u16] || name == [b'.' as u16, b'.' as u16] {
            return;
        }
        let name_start = self.arena.len();
        self.arena.extend_from_slice(name);
        let key_start = self.arena.len();
        // Stable ordinal key made once. ASCII case folding avoids locale-dependent order.
        self.arena.extend(name.iter().map(|&c| if (65..=90).contains(&c) { c + 32 } else { c }));
        self.entries.push(Entry { name_start, name_len: name.len(), key_start, attrs, tag });
    }

    fn sort(&mut self) {
        let arena = &self.arena;
        self.entries.sort_unstable_by(|a, b| {
            arena[a.key_start..a.key_start + a.name_len]
                .cmp(&arena[b.key_start..b.key_start + b.name_len])
                .then_with(|| arena[a.name_start..a.name_start + a.name_len].cmp(&arena[b.name_start..b.name_start + b.name_len]))
        });
    }
}

struct OwnedHandle(Handle);
impl Drop for OwnedHandle {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.0); }
    }
}

fn wide(s: &str) -> Vec<u16> {
    std::ffi::OsStr::new(s).encode_wide().chain(Some(0)).collect()
}

fn path(folder: &str) -> Result<String, String> {
    if folder.is_empty() || folder.contains('\0') {
        return Err("invalid folder path".into());
    }
    let w = wide(folder);
    let mut out = vec![0u16; 32768];
    let len = unsafe { GetFullPathNameW(w.as_ptr(), out.len() as u32, out.as_mut_ptr(), ptr::null_mut()) } as usize;
    if len == 0 || len >= out.len() {
        return Err("cannot resolve folder path".into());
    }
    let absolute = String::from_utf16(&out[..len]).map_err(|_| "folder path is not valid UTF-16")?;
    let extended = if absolute.starts_with(r"\\?\") {
        absolute
    } else if let Some(rest) = absolute.strip_prefix(r"\\") {
        format!(r"\\?\UNC\{rest}")
    } else {
        format!(r"\\?\{absolute}")
    };
    Ok(extended)
}

fn native(folder: &str, query: QueryDirectory) -> Result<Listing, u32> {
    let h = unsafe {
        CreateFileW(wide(folder).as_ptr(), FILE_LIST_DIRECTORY, SHARE_ALL, ptr::null(), OPEN_EXISTING, FILE_FLAG_BACKUP_SEMANTICS, 0)
    };
    if h == INVALID_HANDLE {
        return Err(unsafe { GetLastError() });
    }
    let _h = OwnedHandle(h);
    let mut listing = Listing::new();
    let mut buffer = vec![0u64; 32768]; // 256 KiB, aligned for the returned records.
    loop {
        let ok = unsafe {
            query(h, FILE_ID_EXTD_DIRECTORY_INFO, buffer.as_mut_ptr().cast(), (buffer.len() * 8) as u32)
        };
        if ok == 0 {
            let error = unsafe { GetLastError() };
            if error == ERROR_NO_MORE_FILES || error == ERROR_HANDLE_EOF { break; }
            return Err(error);
        }
        let bytes = unsafe { std::slice::from_raw_parts(buffer.as_ptr().cast::<u8>(), buffer.len() * 8) };
        let mut offset = 0usize;
        loop {
            // FILE_ID_EXTD_DIR_INFO has a fixed 88-byte header on Windows.
            if offset + 88 > bytes.len() || offset % 2 != 0 {
                return Err(ERROR_INVALID_PARAMETER);
            }
            let next = u32::from_ne_bytes(bytes[offset..offset + 4].try_into().unwrap()) as usize;
            let attrs = u32::from_ne_bytes(bytes[offset + 56..offset + 60].try_into().unwrap());
            let name_bytes = u32::from_ne_bytes(bytes[offset + 60..offset + 64].try_into().unwrap()) as usize;
            let tag = u32::from_ne_bytes(bytes[offset + 68..offset + 72].try_into().unwrap());
            let end = if next == 0 { bytes.len() } else { offset.checked_add(next).ok_or(ERROR_INVALID_PARAMETER)? };
            if next != 0 && (next < 88 || end > bytes.len() || next % 2 != 0) {
                return Err(ERROR_INVALID_PARAMETER);
            }
            if name_bytes % 2 != 0 || name_bytes > end - offset - 88 {
                return Err(ERROR_INVALID_PARAMETER);
            }
            let name_ptr = unsafe { bytes.as_ptr().add(offset + 88).cast::<u16>() };
            let name = unsafe { std::slice::from_raw_parts(name_ptr, name_bytes / 2) };
            listing.push(name, attrs, tag);
            if next == 0 { break; }
            offset = end;
        }
    }
    listing.sort();
    Ok(listing)
}

fn find(folder: &str) -> Result<Listing, u32> {
    let pattern = format!(r"{}\*", folder.trim_end_matches('\\'));
    let mut data = Win32FindData {
        attributes: 0, created: [0; 2], accessed: [0; 2], written: [0; 2], size_high: 0, size_low: 0,
        reserved: [0; 2], name: [0; 260], alternate: [0; 14],
    };
    let h = unsafe { FindFirstFileExW(wide(&pattern).as_ptr(), 1, &mut data, 0, ptr::null(), 2) };
    if h == INVALID_HANDLE {
        let error = unsafe { GetLastError() };
        if error == 2 || error == ERROR_NO_MORE_FILES {
            return Ok(Listing::new());
        }
        return Err(error);
    }
    let mut listing = Listing::new();
    loop {
        let len = data.name.iter().position(|&c| c == 0).unwrap_or(data.name.len());
        listing.push(&data.name[..len], data.attributes, data.reserved[0]);
        if unsafe { FindNextFileW(h, &mut data) } == 0 {
            let error = unsafe { GetLastError() };
            unsafe { FindClose(h); }
            if error != ERROR_NO_MORE_FILES {
                return Err(error);
            }
            break;
        }
    }
    listing.sort();
    Ok(listing)
}

pub fn run(args: &[String]) -> Result<(), String> {
    let query = query_export();
    if args.is_empty() {
        println!(
            "fastlist: GetFileInformationByHandleEx export {}; pass a folder for a read-only comparison",
            if query.is_some() { "found" } else { "absent" }
        );
        return Ok(());
    }
    if args.len() != 1 {
        return Err("usage: rusty-shell fastlist <folder>".into());
    }
    let folder = path(&args[0])?;
    let start = Instant::now();
    let (bulk, method) = match query.map(|f| native(&folder, f)) {
        Some(Ok(list)) => (list, "bulk"),
        Some(Err(ERROR_INVALID_FUNCTION | ERROR_NOT_SUPPORTED | ERROR_INVALID_PARAMETER)) | None => {
            (find(&folder).map_err(|e| format!("listing failed: {e}"))?, "Win32 fallback")
        }
        Some(Err(e)) => return Err(format!("bulk listing failed: {e}")),
    };
    let bulk_time = start.elapsed();
    let start = Instant::now();
    let baseline = find(&folder).map_err(|e| format!("FindFirstFileExW failed: {e}"))?;
    let baseline_time = start.elapsed();
    let marks = |list: &Listing| {
        list.entries.iter().fold((0usize, 0usize, 0usize), |(reparse, tagged, offline), e| {
            (
                reparse + usize::from(e.attrs & FILE_ATTRIBUTE_REPARSE_POINT != 0),
                tagged + usize::from(e.attrs & FILE_ATTRIBUTE_REPARSE_POINT != 0 && e.tag != 0),
                offline + usize::from(
                    e.attrs & (FILE_ATTRIBUTE_OFFLINE | FILE_ATTRIBUTE_RECALL_ON_OPEN | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS) != 0,
                ),
            )
        })
    };
    let (reparse, tagged, offline) = marks(&bulk);
    println!(
        "{method}: {} entries, {reparse} reparse ({tagged} tagged), {offline} offline/recall, {:.3} ms",
        bulk.entries.len(), bulk_time.as_secs_f64() * 1000.0
    );
    println!("FindFirstFileExW: {} entries, {:.3} ms", baseline.entries.len(), baseline_time.as_secs_f64() * 1000.0);
    Ok(())
}
