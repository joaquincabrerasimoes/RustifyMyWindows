//! Files on the clipboard that have no path on this computer: copied in a Remote Desktop or
//! Hyper-V window, attachments in a mail program, files inside an archive. Their owner gives a list
//! ("FileGroupDescriptorW") and the contents of each one ("FileContents") when asked for it.
//!
//! The list may come from another computer, so its names are not trusted: see `safe_path`.
use crate::sys::*;
use crate::util::*;
use core::ffi::c_void;
use std::io::Write;

const TYMED_HGLOBAL: u32 = 1;
const TYMED_ISTREAM: u32 = 4;
const FD_ATTRIBUTES: u32 = 0x4;
const FD_WRITESTIME: u32 = 0x20;
const FD_FILESIZE: u32 = 0x40;
/// sizeof(FILEDESCRIPTORW)
const DESCRIPTOR: usize = 592;

#[repr(C)]
pub struct FormatEtc {
    pub format: u16,
    pub device: *mut c_void,
    pub aspect: u32,
    pub index: i32,
    pub tymed: u32,
}
#[repr(C)]
pub struct StgMedium {
    pub tymed: u32,
    pub data: *mut c_void,
    pub release: *mut c_void,
}
#[link(name = "ole32")]
extern "system" {
    fn OleGetClipboard(data: *mut *mut c_void) -> HRESULT;
    fn OleUninitialize();
    fn ReleaseStgMedium(m: *mut StgMedium);
}
impl Drop for StgMedium {
    fn drop(&mut self) {
        unsafe { ReleaseStgMedium(self) };
    }
}

/// One entry of the list. `path` is relative ("folder\file.txt").
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub index: u32,
    pub path: String,
    pub is_dir: bool,
    /// None: the owner doesn't say.
    pub size: Option<u64>,
    /// FILETIME, 0 = not given.
    pub mtime: u64,
}

pub fn available() -> bool {
    unsafe { IsClipboardFormatAvailable(RegisterClipboardFormatW(wz("FileGroupDescriptorW").as_ptr())) != 0 }
}

/// A name from the list as a path that stays inside the folder it is pasted in; None if it doesn't.
pub(crate) fn safe_path(name: &str) -> Option<String> {
    let mut parts = Vec::new();
    for part in name.split(['\\', '/']) {
        // "", ".", ".." and what Windows shortens to them
        if part.trim_matches(['.', ' ']).is_empty() {
            return None;
        }
        // ':' would name a drive or a hidden stream of another file
        parts.push(part.chars().map(|c| if c < ' ' || "<>:\"|?*".contains(c) { '_' } else { c }).collect::<String>());
    }
    Some(parts.join("\\"))
}

/// The entries of a FILEGROUPDESCRIPTORW and how many were left out for their names.
fn parse(data: &[u8]) -> (Vec<Entry>, usize) {
    let Some(count) = data.first_chunk::<4>() else { return (Vec::new(), 0) };
    let (mut out, mut refused) = (Vec::new(), 0);
    for (i, d) in data[4..].chunks_exact(DESCRIPTOR).take(u32::from_le_bytes(*count) as usize).enumerate() {
        let u = |at: usize| u32::from_le_bytes(d[at..at + 4].try_into().unwrap());
        let flags = u(0);
        let name: Vec<u16> = d[72..].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        let Some(path) = safe_path(&from_wz(&name)) else {
            refused += 1;
            continue;
        };
        out.push(Entry {
            index: i as u32,
            path,
            is_dir: flags & FD_ATTRIBUTES != 0 && u(36) & FILE_ATTRIBUTE_DIRECTORY != 0,
            size: (flags & FD_FILESIZE != 0).then(|| (u(64) as u64) << 32 | u(68) as u64),
            mtime: if flags & FD_WRITESTIME != 0 { (u(60) as u64) << 32 | u(56) as u64 } else { 0 },
        });
    }
    (out, refused)
}

/// The clipboard's files. COM: stays on the thread that opened it. Its calls wait for the owner.
pub struct Source {
    data: Option<Com>,
    pub entries: Vec<Entry>,
    pub refused: usize,
    /// OleInitialize was called for it.
    ole: bool,
}
impl Drop for Source {
    fn drop(&mut self) {
        self.data = None;
        if self.ole {
            unsafe { OleUninitialize() };
        }
    }
}

impl Source {
    pub fn open() -> Result<Source, String> {
        unsafe {
            let mut s = Source { data: None, entries: Vec::new(), refused: 0, ole: OleInitialize(std::ptr::null_mut()) >= 0 };
            let mut p = std::ptr::null_mut();
            // another program may be holding the clipboard for a moment
            for _ in 0..10 {
                if OleGetClipboard(&mut p) >= 0 && !p.is_null() {
                    s.data = Some(Com(p));
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            s.read_list()?;
            Ok(s)
        }
    }
    #[cfg(test)]
    pub fn of(data: Com) -> Result<Source, String> {
        let mut s = Source { data: Some(data), entries: Vec::new(), refused: 0, ole: false };
        s.read_list()?;
        Ok(s)
    }

    fn get(&self, format: &str, index: i32, tymed: u32) -> Result<StgMedium, String> {
        let Some(data) = &self.data else { return Err(tr!("The clipboard can't be read.").into()) };
        unsafe {
            let f = FormatEtc { format: RegisterClipboardFormatW(wz(format).as_ptr()) as u16, device: std::ptr::null_mut(), aspect: 1, index, tymed };
            let mut m = StgMedium { tymed: 0, data: std::ptr::null_mut(), release: std::ptr::null_mut() };
            let get_data: unsafe extern "system" fn(*mut c_void, *const FormatEtc, *mut StgMedium) -> HRESULT = vfn(data.0, 3);
            let hr = get_data(data.0, &f, &mut m);
            if hr < 0 {
                m.tymed = 0;
                return Err(error_text(hr as u32));
            }
            if m.data.is_null() || m.tymed & tymed == 0 {
                return Err(tr!("The program the file was copied in gives it in a way that isn't supported.").into());
            }
            Ok(m)
        }
    }
    fn read_list(&mut self) -> Result<(), String> {
        let m = self.get("FileGroupDescriptorW", -1, TYMED_HGLOBAL)?;
        unsafe {
            let p = GlobalLock(m.data as _) as *const u8;
            if p.is_null() {
                return Err(last_error());
            }
            (self.entries, self.refused) = parse(std::slice::from_raw_parts(p, GlobalSize(m.data as _)));
            GlobalUnlock(m.data as _);
        }
        Ok(())
    }

    /// Write a file's contents to `out`; `step` gets the bytes of each piece and stops it with false.
    pub fn read(&self, index: u32, path: &str, out: &mut dyn Write, step: &mut dyn FnMut(u64) -> bool) -> Result<(), String> {
        let Some(e) = self.entries.iter().find(|e| e.index == index && e.path == path) else {
            return Err(tr!("Something else was copied in the meantime.").into());
        };
        let m = self.get("FileContents", index as i32, TYMED_ISTREAM | TYMED_HGLOBAL)?;
        let mut total = 0u64;
        unsafe {
            if m.tymed == TYMED_ISTREAM {
                let read: unsafe extern "system" fn(*mut c_void, *mut u8, u32, *mut u32) -> HRESULT = vfn(m.data, 3);
                let mut buf = vec![0u8; 1 << 20];
                loop {
                    let mut got = 0u32;
                    let hr = read(m.data, buf.as_mut_ptr(), buf.len() as u32, &mut got);
                    if hr < 0 {
                        return Err(error_text(hr as u32));
                    }
                    if got == 0 {
                        break;
                    }
                    out.write_all(&buf[..(got as usize).min(buf.len())]).map_err(|e| e.to_string())?;
                    total += got as u64;
                    if !step(got as u64) {
                        return Err(tr!("Cancelled").into());
                    }
                }
            } else {
                let p = GlobalLock(m.data as _) as *const u8;
                if p.is_null() {
                    return Err(last_error());
                }
                // the block may be larger than the file
                let n = (GlobalSize(m.data as _) as u64).min(e.size.unwrap_or(u64::MAX));
                let r = out.write_all(std::slice::from_raw_parts(p, n as usize));
                GlobalUnlock(m.data as _);
                r.map_err(|e| e.to_string())?;
                total = n;
                step(n);
            }
        }
        match e.size {
            Some(s) if total < s => Err(tf!("Only {0} of {1} arrived.", fmt_size(total), fmt_size(s))),
            _ => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_stay_in_the_folder() {
        assert_eq!(safe_path("a.txt").as_deref(), Some("a.txt"));
        assert_eq!(safe_path("folder/sub\\a.txt").as_deref(), Some("folder\\sub\\a.txt"));
        assert_eq!(safe_path("C:\\a.txt").as_deref(), Some("C_\\a.txt"));
        assert_eq!(safe_path("a.txt:hidden").as_deref(), Some("a.txt_hidden"));
        for bad in ["", "..", "..\\a", "x\\..\\..\\a", "x/.. /a", "\\\\server\\a", "\\a", "x\\\\a", "."] {
            assert_eq!(safe_path(bad), None, "{bad}");
        }
    }

    #[test]
    fn list_is_read() {
        let mut d = vec![0u8; 4 + 2 * DESCRIPTOR];
        d[0] = 9; // more than there are
        let put = |d: &mut [u8], at: usize, v: u32| d[at..at + 4].copy_from_slice(&v.to_le_bytes());
        for (i, name) in ["dir", "dir\\big.bin"].iter().enumerate() {
            let o = 4 + i * DESCRIPTOR;
            for (k, c) in name.encode_utf16().enumerate() {
                d[o + 72 + k * 2..o + 74 + k * 2].copy_from_slice(&c.to_le_bytes());
            }
        }
        put(&mut d, 4, FD_ATTRIBUTES);
        put(&mut d, 4 + 36, FILE_ATTRIBUTE_DIRECTORY);
        let o = 4 + DESCRIPTOR;
        put(&mut d, o, FD_FILESIZE | FD_WRITESTIME);
        put(&mut d, o + 64, 1);
        put(&mut d, o + 68, 5);
        put(&mut d, o + 56, 7);
        let (e, refused) = parse(&d);
        assert_eq!((e.len(), refused), (2, 0));
        assert!(e[0].is_dir && e[0].size.is_none());
        assert_eq!(e[1], Entry { index: 1, path: "dir\\big.bin".into(), is_dir: false, size: Some((1 << 32) + 5), mtime: 7 });
        assert_eq!(parse(&[]).0.len(), 0);
        assert_eq!(parse(&[5, 0, 0, 0, 1]).0.len(), 0);
    }

    /// Files as another program gives them: the ones in a .zip, through Windows' own zip folder.
    /// BS_ZIP=<zip> BS_ZIP_ITEM=<name at its top level> BS_ZIP_OUT=<folder>
    #[test]
    #[ignore]
    fn read_from_zip() {
        let v = |k: &str| std::env::var(k).unwrap();
        com_init();
        let data = crate::fileops::data_object(&[join_path(&v("BS_ZIP"), &v("BS_ZIP_ITEM"))]).expect("no data object");
        let s = Source::of(data).unwrap();
        for e in &s.entries {
            println!("{e:?}");
            let to = join_path(&v("BS_ZIP_OUT"), &e.path);
            if e.is_dir {
                std::fs::create_dir_all(&to).unwrap();
            } else {
                std::fs::create_dir_all(parent_path(&to).unwrap()).unwrap();
                s.read(e.index, &e.path, &mut std::fs::File::create(&to).unwrap(), &mut |_| true).unwrap();
            }
        }
        assert!(!s.entries.is_empty());
    }
}
