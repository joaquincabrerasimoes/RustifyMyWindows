//! Process enumeration via a single NtQuerySystemInformation(SystemProcessInformation) call,
//! plus per-process static information (path, description, user, icon...) cached by
//! (pid, create time) so it is only resolved once per process lifetime.
use crate::ffi::*;
use crate::util::*;
use std::collections::HashMap;
use std::ffi::c_void;
use std::ptr::null_mut;
use std::sync::Arc;

/// Raw per-process counters taken straight from SYSTEM_PROCESS_INFORMATION.
#[derive(Clone, Default)]
pub struct RawProc {
    pub pid: u32,
    pub ppid: u32,
    pub name: String,
    pub threads: u32,
    pub private_ws: u64,
    pub hard_faults: u32,
    pub cycle_time: u64,
    pub create_time: u64,
    pub user_time: u64,
    pub kernel_time: u64,
    pub base_prio: i32,
    pub handles: u32,
    pub session: u32,
    pub peak_virtual: u64,
    pub virtual_size: u64,
    pub page_faults: u32,
    pub peak_ws: u64,
    pub ws: u64,
    pub paged_pool: u64,
    pub np_pool: u64,
    pub commit: u64,
    pub peak_commit: u64,
    pub read_ops: u64,
    pub write_ops: u64,
    pub other_ops: u64,
    pub read_bytes: u64,
    pub write_bytes: u64,
    pub other_bytes: u64,
    pub suspended: bool,
    pub thread_ids: Vec<u32>,
    pub ctx_switches: u64,
}

pub struct ProcQuery {
    buf: Vec<u64>,
}

impl ProcQuery {
    pub fn new() -> Self {
        ProcQuery { buf: vec![0u64; 512 * 1024 / 8] }
    }

    /// One syscall returns every process and thread on the system.
    pub fn query(&mut self, want_tids: bool) -> Vec<RawProc> {
        let mut out = Vec::with_capacity(400);
        unsafe {
            loop {
                let mut ret = 0u32;
                let st = NtQuerySystemInformation(5, self.buf.as_mut_ptr() as *mut c_void, (self.buf.len() * 8) as u32, &mut ret);
                if st == STATUS_INFO_LENGTH_MISMATCH || st == STATUS_BUFFER_TOO_SMALL {
                    let n = (ret as usize).max(self.buf.len() * 8) * 3 / 2;
                    self.buf = vec![0u64; n / 8 + 1];
                    continue;
                }
                if st < 0 {
                    return out;
                }
                break;
            }
            let base = self.buf.as_ptr() as *const u8;
            let mut off = 0usize;
            loop {
                let p = base.add(off);
                let rd32 = |o: usize| (p.add(o) as *const u32).read_unaligned();
                let rd64 = |o: usize| (p.add(o) as *const u64).read_unaligned();
                let next = rd32(0x00) as usize;
                let nthreads = rd32(0x04);
                let name_len = (p.add(0x38) as *const u16).read_unaligned() as usize / 2;
                let name_ptr = (p.add(0x40) as *const *const u16).read_unaligned();
                let pid = rd64(0x50) as u32;
                let name = if name_ptr.is_null() {
                    if pid == 0 {
                        tr!("System Idle Process").to_string()
                    } else {
                        String::new()
                    }
                } else {
                    String::from_utf16_lossy(std::slice::from_raw_parts(name_ptr, name_len))
                };
                let mut rp = RawProc {
                    pid,
                    ppid: rd64(0x58) as u32,
                    name,
                    threads: nthreads,
                    private_ws: rd64(0x08),
                    hard_faults: rd32(0x10),
                    cycle_time: rd64(0x18),
                    create_time: rd64(0x20),
                    user_time: rd64(0x28),
                    kernel_time: rd64(0x30),
                    base_prio: (p.add(0x48) as *const i32).read_unaligned(),
                    handles: rd32(0x60),
                    session: rd32(0x64),
                    peak_virtual: rd64(0x70),
                    virtual_size: rd64(0x78),
                    page_faults: rd32(0x80),
                    peak_ws: rd64(0x88),
                    ws: rd64(0x90),
                    paged_pool: rd64(0xA0),
                    np_pool: rd64(0xB0),
                    commit: rd64(0xB8),
                    peak_commit: rd64(0xC0),
                    read_ops: rd64(0xD0),
                    write_ops: rd64(0xD8),
                    other_ops: rd64(0xE0),
                    read_bytes: rd64(0xE8),
                    write_bytes: rd64(0xF0),
                    other_bytes: rd64(0xF8),
                    ..Default::default()
                };
                // Threads follow the 0x100-byte process record.
                let mut all_suspended = nthreads > 0;
                if want_tids {
                    rp.thread_ids.reserve(nthreads as usize);
                }
                for t in 0..nthreads as usize {
                    let tp = p.add(0x100 + t * 0x50);
                    let state = (tp.add(0x44) as *const u32).read_unaligned();
                    let reason = (tp.add(0x48) as *const u32).read_unaligned();
                    rp.ctx_switches += (tp.add(0x40) as *const u32).read_unaligned() as u64;
                    if !(state == 5 && reason == 5) {
                        all_suspended = false;
                    }
                    if want_tids {
                        rp.thread_ids.push((tp.add(0x30) as *const u64).read_unaligned() as u32);
                    }
                }
                rp.suspended = all_suspended && pid > 4;
                out.push(rp);
                if next == 0 {
                    break;
                }
                off += next;
            }
        }
        out
    }
}

/// Information that does not change during a process' lifetime.
#[derive(Default)]
pub struct ProcStatic {
    pub path: String,
    pub description: String,
    pub company: String,
    pub version: String,
    pub user: String,
    pub domain: String,
    pub arch: &'static str,
    pub elevated: Option<bool>,
    pub cmdline: String,
    pub icon: isize,
    pub is_windows: bool,
    pub access_denied: bool,
    pub integrity: &'static str,
}

pub struct StaticCache {
    procs: HashMap<(u32, u64), Arc<ProcStatic>>,
    icons: HashMap<String, isize>,
    versions: HashMap<String, (String, String, String)>,
    sids: HashMap<Vec<u8>, (String, String)>,
    windir: String,
    default_icon: isize,
    system_icon: isize,
    pub icon_size: i32,
}

impl StaticCache {
    pub fn new(icon_size: i32) -> Self {
        let mut buf = [0u16; 260];
        let n = unsafe { GetWindowsDirectoryW(buf.as_mut_ptr(), 260) };
        let windir = String::from_utf16_lossy(&buf[..n as usize]).to_lowercase();
        let mut sc = StaticCache {
            procs: HashMap::new(),
            icons: HashMap::new(),
            versions: HashMap::new(),
            sids: HashMap::new(),
            windir,
            default_icon: 0,
            system_icon: 0,
            icon_size,
        };
        sc.default_icon = sc.icon_for(&format!("{}\\system32\\svchost.exe", sc.windir));
        sc.system_icon = sc.icon_for(&format!("{}\\system32\\ntoskrnl.exe", sc.windir));
        if sc.system_icon == 0 {
            sc.system_icon = sc.default_icon;
        }
        sc
    }

    pub fn windir(&self) -> &str {
        &self.windir
    }

    pub fn get(&mut self, rp: &RawProc) -> Arc<ProcStatic> {
        let key = (rp.pid, rp.create_time);
        if let Some(s) = self.procs.get(&key) {
            return s.clone();
        }
        let s = Arc::new(self.load(rp));
        self.procs.insert(key, s.clone());
        s
    }

    /// Drop entries for processes that no longer exist.
    pub fn retain(&mut self, alive: &HashMap<u32, u64>) {
        self.procs.retain(|(pid, ct), _| alive.get(pid) == Some(ct));
    }

    fn load(&mut self, rp: &RawProc) -> ProcStatic {
        let mut s = ProcStatic { arch: "", integrity: "", ..Default::default() };
        if rp.pid == 0 || rp.pid == 4 || rp.name == "Registry" || rp.name == "Memory Compression" || rp.name == "Secure System" {
            s.description = match rp.pid {
                0 => tr!("Percentage of time the processor is idle").into(),
                4 => tr!("NT Kernel & System").into(),
                _ => rp.name.clone(),
            };
            s.company = tr!("Microsoft Corporation").into();
            s.user = "SYSTEM".into();
            s.domain = "NT AUTHORITY".into();
            s.is_windows = true;
            s.icon = self.system_icon;
            s.arch = if rp.pid == 0 { "" } else { "x64" };
            return s;
        }
        unsafe {
            let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, rp.pid);
            if h == 0 {
                s.access_denied = true;
                s.icon = self.default_icon;
                if rp.session == 0 {
                    s.user = "SYSTEM".into();
                }
                // csrss, smss, wininit... are protected but live in system32.
                s.is_windows = rp.session == 0 || rp.name.eq_ignore_ascii_case("csrss.exe");
                s.description = rp.name.clone();
                return s;
            }
            // image path
            let mut buf = vec![0u16; 1024];
            let mut n = buf.len() as u32;
            if QueryFullProcessImageNameW(h, 0, buf.as_mut_ptr(), &mut n) != 0 {
                s.path = String::from_utf16_lossy(&buf[..n as usize]);
            }
            // architecture
            let (mut pm, mut nm) = (0u16, 0u16);
            if IsWow64Process2(h, &mut pm, &mut nm) != 0 {
                s.arch = match (pm, nm) {
                    (0, 0xAA64) => "ARM64",
                    (0, _) => "x64",
                    (0x14c, _) => "x86",
                    (0x1c4, _) | (0x1c2, _) => "ARM",
                    _ => "x86",
                };
            }
            // command line (ProcessCommandLineInformation = 60)
            let mut cbuf = vec![0u64; 512];
            let mut ret = 0u32;
            let mut st = NtQueryInformationProcess(h, 60, cbuf.as_mut_ptr() as *mut c_void, (cbuf.len() * 8) as u32, &mut ret);
            if st == STATUS_INFO_LENGTH_MISMATCH && ret > 0 && ret < 1 << 20 {
                cbuf = vec![0u64; ret as usize / 8 + 2];
                st = NtQueryInformationProcess(h, 60, cbuf.as_mut_ptr() as *mut c_void, (cbuf.len() * 8) as u32, &mut ret);
            }
            if st >= 0 {
                let us = &*(cbuf.as_ptr() as *const UNICODE_STRING);
                if !us.Buffer.is_null() {
                    s.cmdline = String::from_utf16_lossy(std::slice::from_raw_parts(us.Buffer, us.Length as usize / 2));
                }
            }
            // token: user, elevation, integrity
            let mut tok: HANDLE = 0;
            if OpenProcessToken(h, TOKEN_QUERY, &mut tok) != 0 {
                let mut tb = [0u64; 64];
                let mut rl = 0u32;
                if GetTokenInformation(tok, 1, tb.as_mut_ptr() as *mut c_void, 512, &mut rl) != 0 {
                    let sid = *(tb.as_ptr() as *const *const u8);
                    let (u, d) = self.lookup_sid(sid);
                    s.user = u;
                    s.domain = d;
                }
                let mut elev = 0u32;
                if GetTokenInformation(tok, 20, &mut elev as *mut u32 as *mut c_void, 4, &mut rl) != 0 {
                    s.elevated = Some(elev != 0);
                }
                // TokenIntegrityLevel = 25 -> TOKEN_MANDATORY_LABEL { SID_AND_ATTRIBUTES }
                if GetTokenInformation(tok, 25, tb.as_mut_ptr() as *mut c_void, 512, &mut rl) != 0 {
                    let sid = *(tb.as_ptr() as *const *const u8);
                    if !sid.is_null() {
                        let sub_count = *sid.add(1) as usize;
                        if sub_count > 0 {
                            let rid = (sid.add(8 + (sub_count - 1) * 4) as *const u32).read_unaligned();
                            s.integrity = match rid {
                                0..=0x0fff => tr!("Untrusted"),
                                0x1000..=0x1fff => tr!("Low"),
                                0x2000..=0x2fff => tr!("Medium"),
                                0x3000..=0x3fff => tr!("High"),
                                _ => tr!("System"),
                            };
                        }
                    }
                }
                CloseHandle(tok);
            } else if rp.session == 0 {
                s.user = "SYSTEM".into();
            }
            CloseHandle(h);
        }
        if !s.path.is_empty() {
            let (d, c, v) = self.version_info(&s.path);
            s.description = d;
            s.company = c;
            s.version = v;
            s.icon = self.icon_for(&s.path.clone());
            let lp = s.path.to_lowercase();
            s.is_windows = lp.starts_with(&self.windir) && s.company.starts_with("Microsoft") && !lp.ends_with("\\explorer.exe");
        } else {
            s.icon = self.default_icon;
            s.is_windows = rp.session == 0;
        }
        if s.icon == 0 {
            s.icon = self.default_icon;
        }
        if s.description.is_empty() {
            s.description = rp.name.clone();
        }
        s
    }

    fn lookup_sid(&mut self, sid: *const u8) -> (String, String) {
        if sid.is_null() {
            return (String::new(), String::new());
        }
        unsafe {
            let sub_count = *sid.add(1) as usize;
            let len = 8 + sub_count * 4;
            let key = std::slice::from_raw_parts(sid, len).to_vec();
            if let Some(v) = self.sids.get(&key) {
                return v.clone();
            }
            let mut name = [0u16; 256];
            let mut dom = [0u16; 256];
            let (mut nl, mut dl, mut use_) = (256u32, 256u32, 0u32);
            let r = if LookupAccountSidW(std::ptr::null(), sid as *const c_void, name.as_mut_ptr(), &mut nl, dom.as_mut_ptr(), &mut dl, &mut use_) != 0 {
                (from_wide(&name), from_wide(&dom))
            } else {
                (String::new(), String::new())
            };
            self.sids.insert(key, r.clone());
            r
        }
    }

    pub fn version_info(&mut self, path: &str) -> (String, String, String) {
        if let Some(v) = self.versions.get(path) {
            return v.clone();
        }
        let r = read_version_info(path);
        self.versions.insert(path.to_string(), r.clone());
        r
    }

    pub fn icon_for(&mut self, path: &str) -> isize {
        if let Some(&i) = self.icons.get(path) {
            return i;
        }
        // one of ours may have another icon chosen for it
        let chosen = crate::ui::app::chosen_icon(path);
        let w = wz(chosen.as_deref().unwrap_or(path));
        let mut icon: HICON = 0;
        let mut id = 0u32;
        unsafe {
            let n = PrivateExtractIconsW(w.as_ptr(), 0, self.icon_size, self.icon_size, &mut icon, &mut id, 1, 0);
            if n == 0 || n == u32::MAX || icon == 0 {
                let mut sfi: SHFILEINFOW = std::mem::zeroed();
                if SHGetFileInfoW(w.as_ptr(), 0, &mut sfi, std::mem::size_of::<SHFILEINFOW>() as u32, SHGFI_ICON | SHGFI_SMALLICON) != 0 {
                    icon = sfi.hIcon;
                } else {
                    icon = self.default_icon;
                }
            }
        }
        self.icons.insert(path.to_string(), icon);
        icon
    }
}

/// (FileDescription, CompanyName, FileVersion)
pub fn read_version_info(path: &str) -> (String, String, String) {
    let w = wz(path);
    unsafe {
        let mut h = 0u32;
        let size = GetFileVersionInfoSizeW(w.as_ptr(), &mut h);
        if size == 0 {
            return Default::default();
        }
        let mut data = vec![0u8; size as usize];
        if GetFileVersionInfoW(w.as_ptr(), 0, size, data.as_mut_ptr() as *mut c_void) == 0 {
            return Default::default();
        }
        // translation
        let mut p: *mut c_void = null_mut();
        let mut len = 0u32;
        let mut langs = vec![(0x0409u16, 0x04B0u16), (0x0409, 0x04E4), (0x0000, 0x04B0), (0x0000, 0x04E4)];
        let tq = wz("\\VarFileInfo\\Translation");
        if VerQueryValueW(data.as_ptr() as *const c_void, tq.as_ptr(), &mut p, &mut len) != 0 && len >= 4 {
            let t = p as *const u16;
            langs.insert(0, (*t, *t.add(1)));
        }
        let query = |name: &str| -> String {
            for (l, c) in &langs {
                let q = wz(&format!("\\StringFileInfo\\{:04x}{:04x}\\{}", l, c, name));
                let mut p: *mut c_void = null_mut();
                let mut len = 0u32;
                if VerQueryValueW(data.as_ptr() as *const c_void, q.as_ptr(), &mut p, &mut len) != 0 && len > 0 {
                    let s = from_wide(std::slice::from_raw_parts(p as *const u16, len as usize));
                    let s = s.trim().to_string();
                    if !s.is_empty() {
                        return s;
                    }
                }
            }
            String::new()
        };
        let desc = query("FileDescription");
        let company = query("CompanyName");
        let mut ver = String::new();
        let root = wz("\\");
        if VerQueryValueW(data.as_ptr() as *const c_void, root.as_ptr(), &mut p, &mut len) != 0 && len as usize >= std::mem::size_of::<VS_FIXEDFILEINFO>() {
            let f = &*(p as *const VS_FIXEDFILEINFO);
            ver = format!("{}.{}.{}.{}", f.dwFileVersionMS >> 16, f.dwFileVersionMS & 0xffff, f.dwFileVersionLS >> 16, f.dwFileVersionLS & 0xffff);
        }
        (desc, company, ver)
    }
}

/// Top-level visible windows per process: pid -> (hwnd, title, hung)
pub fn enum_app_windows() -> HashMap<u32, (HWND, String, bool)> {
    unsafe extern "system" fn cb(h: HWND, l: LPARAM) -> BOOL {
        let map = &mut *(l as *mut HashMap<u32, (HWND, String, bool)>);
        if IsWindowVisible(h) == 0 || GetWindow(h, GW_OWNER) != 0 {
            return 1;
        }
        let ex = GetWindowLongPtrW(h, GWL_EXSTYLE) as u32;
        if ex & WS_EX_TOOLWINDOW != 0 {
            return 1;
        }
        let len = GetWindowTextLengthW(h);
        if len <= 0 {
            return 1;
        }
        let mut cloaked = 0u32;
        DwmGetWindowAttribute(h, DWMWA_CLOAKED, &mut cloaked as *mut u32 as *mut c_void, 4);
        if cloaked != 0 {
            return 1;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(h, &mut pid);
        if map.contains_key(&pid) {
            return 1;
        }
        let mut buf = vec![0u16; len as usize + 1];
        GetWindowTextW(h, buf.as_mut_ptr(), buf.len() as i32);
        let hung = IsHungAppWindow(h) != 0;
        map.insert(pid, (h, from_wide(&buf), hung));
        1
    }
    let mut map: HashMap<u32, (HWND, String, bool)> = HashMap::new();
    unsafe { EnumWindows(cb, &mut map as *mut _ as LPARAM) };
    map
}

/// Per-process GDI / USER object counts and efficiency-mode state; uses a cached handle per pid.
pub struct HandleCache {
    handles: HashMap<u32, (u64, HANDLE)>,
}

impl HandleCache {
    pub fn new() -> Self {
        HandleCache { handles: HashMap::new() }
    }
    pub fn get(&mut self, pid: u32, ct: u64) -> HANDLE {
        if let Some(&(c, h)) = self.handles.get(&pid) {
            if c == ct {
                return h;
            }
            if h != 0 {
                unsafe { CloseHandle(h) };
            }
        }
        let h = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
        self.handles.insert(pid, (ct, h));
        h
    }
    pub fn retain(&mut self, alive: &HashMap<u32, u64>) {
        self.handles.retain(|pid, (ct, h)| {
            let keep = alive.get(pid) == Some(ct);
            if !keep && *h != 0 {
                unsafe { CloseHandle(*h) };
            }
            keep
        });
    }
}

pub fn gui_objects(h: HANDLE) -> (u32, u32) {
    if h == 0 {
        return (0, 0);
    }
    unsafe { (GetGuiResources(h, 0), GetGuiResources(h, 1)) }
}

pub fn efficiency_mode(h: HANDLE) -> bool {
    if h == 0 {
        return false;
    }
    let mut st = PROCESS_POWER_THROTTLING_STATE { Version: 1, ControlMask: 0, StateMask: 0 };
    unsafe {
        if GetProcessInformation(h, 4, &mut st as *mut _ as *mut c_void, 12) != 0 {
            return st.ControlMask & 1 != 0 && st.StateMask & 1 != 0;
        }
    }
    false
}

// ---------------------------------------------------------------------------------------------
// Process actions
// ---------------------------------------------------------------------------------------------

pub fn terminate(pid: u32) -> Result<(), u32> {
    unsafe {
        let h = OpenProcess(PROCESS_TERMINATE, 0, pid);
        if h == 0 {
            return Err(GetLastError());
        }
        let ok = TerminateProcess(h, 1);
        let e = GetLastError();
        CloseHandle(h);
        if ok != 0 {
            Ok(())
        } else {
            Err(e)
        }
    }
}

pub fn suspend(pid: u32, resume: bool) -> Result<(), u32> {
    unsafe {
        let h = OpenProcess(PROCESS_SUSPEND_RESUME, 0, pid);
        if h == 0 {
            return Err(GetLastError());
        }
        let st = if resume { NtResumeProcess(h) } else { NtSuspendProcess(h) };
        CloseHandle(h);
        if st >= 0 {
            Ok(())
        } else {
            Err(st as u32)
        }
    }
}

pub fn set_priority(pid: u32, class: u32) -> Result<(), u32> {
    unsafe {
        let h = OpenProcess(PROCESS_SET_INFORMATION, 0, pid);
        if h == 0 {
            return Err(GetLastError());
        }
        let ok = SetPriorityClass(h, class);
        let e = GetLastError();
        CloseHandle(h);
        if ok != 0 {
            Ok(())
        } else {
            Err(e)
        }
    }
}

pub fn get_affinity(pid: u32) -> Option<(usize, usize)> {
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h == 0 {
            return None;
        }
        let (mut p, mut s) = (0usize, 0usize);
        let ok = GetProcessAffinityMask(h, &mut p, &mut s);
        CloseHandle(h);
        if ok != 0 {
            Some((p, s))
        } else {
            None
        }
    }
}

pub fn set_affinity(pid: u32, mask: usize) -> Result<(), u32> {
    unsafe {
        let h = OpenProcess(PROCESS_SET_INFORMATION | PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h == 0 {
            return Err(GetLastError());
        }
        let ok = SetProcessAffinityMask(h, mask);
        let e = GetLastError();
        CloseHandle(h);
        if ok != 0 {
            Ok(())
        } else {
            Err(e)
        }
    }
}

pub fn set_efficiency(pid: u32, on: bool) -> Result<(), u32> {
    unsafe {
        let h = OpenProcess(PROCESS_SET_INFORMATION, 0, pid);
        if h == 0 {
            return Err(GetLastError());
        }
        let st = PROCESS_POWER_THROTTLING_STATE { Version: 1, ControlMask: 1, StateMask: if on { 1 } else { 0 } };
        let ok = SetProcessInformation(h, 4, &st as *const _ as *const c_void, 12);
        SetPriorityClass(h, if on { 0x40 } else { 0x20 });
        let e = GetLastError();
        CloseHandle(h);
        if ok != 0 {
            Ok(())
        } else {
            Err(e)
        }
    }
}

/// Writes a full memory dump to %TEMP%\<name>.DMP and returns the path.
pub fn create_dump(pid: u32, name: &str) -> Result<String, u32> {
    let dir = env_var("TEMP").unwrap_or_else(|| ".".into());
    let path = format!("{}\\{}.DMP", dir, name.trim_end_matches(".exe"));
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_INFORMATION | PROCESS_VM_READ | PROCESS_DUP_HANDLE, 0, pid);
        if h == 0 {
            return Err(GetLastError());
        }
        let w = wz(&path);
        let f = CreateFileW(w.as_ptr(), GENERIC_WRITE, 0, null_mut(), CREATE_ALWAYS, FILE_ATTRIBUTE_NORMAL, 0);
        if f == INVALID_HANDLE_VALUE {
            let e = GetLastError();
            CloseHandle(h);
            return Err(e);
        }
        // MiniDumpWithFullMemory | MiniDumpWithHandleData | MiniDumpWithThreadInfo | MiniDumpWithUnloadedModules
        let ok = MiniDumpWriteDump(h, pid, f, 0x2 | 0x4 | 0x1000 | 0x20, std::ptr::null(), std::ptr::null(), std::ptr::null());
        let e = GetLastError();
        CloseHandle(f);
        CloseHandle(h);
        if ok != 0 {
            Ok(path)
        } else {
            Err(e)
        }
    }
}

pub fn error_text(code: u32) -> String {
    match code {
        5 => tr!("Access is denied. Try restarting Rusty Task Manager as administrator.").into(),
        87 => tr!("The process no longer exists.").into(),
        _ => tf!("Operation failed (error 0x{0}).", format!("{:X}", code)),
    }
}
