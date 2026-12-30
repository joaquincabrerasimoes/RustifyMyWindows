//! Windows' share panel, through the documented way for desktop windows
//! (IDataTransferManagerInterop). The panel asks for what to share when it opens, by calling an
//! event handler; that and the list of files it takes are the small COM objects in here. Slots
//! and GUIDs: ShObjIdl_core.h, windows.applicationmodel.datatransfer.h/.idl, windows.storage.idl
//! (SDK 10.0.26100).
use crate::quick::winrt::{self, factory, get_obj, iid, HStr};
use crate::sys::*;
use crate::util::*;
use core::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

const MANAGER: &str = "Windows.ApplicationModel.DataTransfer.DataTransferManager";
const IID_INTEROP: GUID = iid("3a3dcd6c-3eab-43dc-bcde-45671ce800c8");
const IID_MANAGER: GUID = iid("a5caee9b-8708-49d1-8d36-67d25a8da00c");
const IID_FILE_STATICS: GUID = iid("5984c710-daf2-43c8-8bb4-a4d3eacfd03f");
const IID_STORAGE_ITEM: GUID = iid("4207a996-ca2f-42f7-bde8-8b10457a7f30");
const IID_STREAM_STATICS: GUID = iid("857309dc-3fbf-4e7d-986f-ef3b1a07a964");
/// TypedEventHandler<DataTransferManager, DataRequestedEventArgs>
const IID_HANDLER: GUID = iid("ec6f9cc8-46d0-5e0e-b4d2-7d7773ae37a0");
/// IIterable<IStorageItem>, IIterator<IStorageItem>
const IID_ITERABLE: GUID = iid("bb8b8418-65d1-544b-b083-6d172f568c73");
const IID_ITERATOR: GUID = iid("05b487c2-3830-5d3c-98da-25fa11542dbd");
const IID_IUNKNOWN: GUID = iid("00000000-0000-0000-c000-000000000046");
const IID_IINSPECTABLE: GUID = iid("af86e2e0-b12d-4c6a-9c5a-d7aa65101e90");
const IID_IAGILEOBJECT: GUID = iid("94ea2b94-e9cc-49e0-c0ff-ee64ca8f5b90");

const E_NOINTERFACE: HRESULT = 0x8000_4002_u32 as i32;
const E_BOUNDS: HRESULT = 0x8000_000B_u32 as i32;
const E_FAIL: HRESULT = 0x8000_4005_u32 as i32;

/// A file as the share panel wants it (a StorageFile, which any thread may use).
pub struct File {
    file: Com,
    title: String,
    picture: bool,
}
unsafe impl Send for File {}
impl File {
    /// Blocks: call it from a worker thread in a multithreaded apartment.
    pub fn open(path: &str, picture: bool) -> Result<File, String> {
        let statics = factory("Windows.Storage.StorageFile", &IID_FILE_STATICS).ok_or(tr!("This Windows can't share files."))?;
        let file = winrt::await_obj(winrt::get_obj_with(&statics, 6, HStr::new(path).0), 15_000).ok_or(tr!("Windows couldn't open the file to share it."))?;
        Ok(File { file, title: file_name(path).to_string(), picture })
    }
}

/// The share panel's connection to a window. Keep it as long as the window lives: the panel asks
/// for the file after `show` returned.
pub struct Panel {
    manager: Com,
    token: i64,
}
impl Drop for Panel {
    fn drop(&mut self) {
        // remove_DataRequested
        let f: unsafe extern "system" fn(*mut c_void, i64) -> HRESULT = unsafe { self.manager.f(7) };
        unsafe { f(self.manager.0, self.token) };
    }
}
/// Open the panel over a window of this thread.
pub fn show(hwnd: HWND, file: File) -> Result<Panel, String> {
    let fail = |hr: HRESULT| tf!("Windows' share panel didn't open: {0}", error_text(hr as u32));
    unsafe {
        let interop = factory(MANAGER, &IID_INTEROP).ok_or(tr!("This Windows has no share panel."))?;
        let get: unsafe extern "system" fn(*mut c_void, HWND, *const GUID, *mut *mut c_void) -> HRESULT = interop.f(3);
        let mut p = std::ptr::null_mut();
        let hr = get(interop.0, hwnd, &IID_MANAGER, &mut p);
        if hr < 0 || p.is_null() {
            return Err(fail(hr));
        }
        let manager = Com(p);
        let handler = Com(object(&HANDLER, IID_HANDLER, Some(file)));
        let mut token = 0i64;
        // add_DataRequested
        let add: unsafe extern "system" fn(*mut c_void, *mut c_void, *mut i64) -> HRESULT = manager.f(6);
        let hr = add(manager.0, handler.0, &mut token);
        if hr < 0 {
            return Err(fail(hr));
        }
        let panel = Panel { manager, token };
        // ShowShareUIForWindow
        let show: unsafe extern "system" fn(*mut c_void, HWND) -> HRESULT = interop.f(4);
        let hr = show(interop.0, hwnd);
        if hr < 0 {
            return Err(fail(hr));
        }
        Ok(panel)
    }
}

// ------------------------------------------------------------------ COM objects
/// The event handler, or the list with the one file, or the position in that list.
#[repr(C)]
struct Object {
    vtable: *const usize,
    refs: AtomicU32,
    iid: GUID,
    file: Option<File>,
    /// IIterator: past the only item.
    done: AtomicBool,
}
#[repr(transparent)]
struct Table<const N: usize>([*const c_void; N]);
unsafe impl<const N: usize> Sync for Table<N> {}

static HANDLER: Table<4> = Table([query as _, add_ref as _, release as _, requested as _]);
static ITERABLE: Table<7> = Table([query as _, add_ref as _, release as _, iids as _, class_name_of as _, trust as _, first as _]);
static ITERATOR: Table<10> = Table([query as _, add_ref as _, release as _, iids as _, class_name_of as _, trust as _, current as _, has_current as _, move_next as _, get_many as _]);

/// A new object with one reference.
fn object<const N: usize>(t: &'static Table<N>, iid: GUID, file: Option<File>) -> *mut c_void {
    Box::into_raw(Box::new(Object { vtable: t.0.as_ptr() as *const usize, refs: AtomicU32::new(1), iid, file, done: AtomicBool::new(false) })) as *mut c_void
}
unsafe extern "system" fn query(this: *mut c_void, id: *const GUID, out: *mut *mut c_void) -> HRESULT {
    let o = &*(this as *const Object);
    let inspectable = *id == IID_IINSPECTABLE && o.iid != IID_HANDLER;
    if *id == IID_IUNKNOWN || *id == IID_IAGILEOBJECT || *id == o.iid || inspectable {
        add_ref(this);
        *out = this;
        return S_OK;
    }
    *out = std::ptr::null_mut();
    E_NOINTERFACE
}
unsafe extern "system" fn add_ref(this: *mut c_void) -> u32 {
    (*(this as *const Object)).refs.fetch_add(1, Ordering::Relaxed) + 1
}
unsafe extern "system" fn release(this: *mut c_void) -> u32 {
    let n = (*(this as *const Object)).refs.fetch_sub(1, Ordering::AcqRel) - 1;
    if n == 0 {
        drop(Box::from_raw(this as *mut Object));
    }
    n
}
unsafe extern "system" fn iids(_this: *mut c_void, n: *mut u32, list: *mut *mut GUID) -> HRESULT {
    *n = 0;
    *list = std::ptr::null_mut();
    S_OK
}
unsafe extern "system" fn class_name_of(_this: *mut c_void, name: *mut *mut c_void) -> HRESULT {
    *name = std::ptr::null_mut();
    S_OK
}
unsafe extern "system" fn trust(_this: *mut c_void, level: *mut i32) -> HRESULT {
    *level = 0; // BaseTrust
    S_OK
}

/// Another reference to the same interface.
fn again(c: &Com) -> Com {
    let f: unsafe extern "system" fn(*mut c_void) -> u32 = unsafe { c.f(1) };
    unsafe { f(c.0) };
    Com(c.0)
}
/// The panel opened: give it the file.
unsafe extern "system" fn requested(this: *mut c_void, _sender: *mut c_void, args: *mut c_void) -> HRESULT {
    let Some(file) = &(*(this as *const Object)).file else { return E_FAIL };
    let args = std::mem::ManuallyDrop::new(Com(args));
    if fill(&args, file).is_none() {
        warn!("share: the panel's request couldn't be answered");
        return E_FAIL;
    }
    S_OK
}
fn fill(args: &Com, f: &File) -> Option<()> {
    let data = get_obj(&get_obj(args, 6)?, 6)?;
    let title = HStr::new(&f.title);
    let props = get_obj(&data, 7)?;
    unsafe {
        // put_Title: without one the panel refuses
        let put: unsafe extern "system" fn(*mut c_void, *mut c_void) -> HRESULT = props.f(7);
        if put(props.0, title.0) < 0 {
            return None;
        }
        let one = File { file: again(&f.file), title: String::new(), picture: f.picture };
        let list = Com(object(&ITERABLE, IID_ITERABLE, Some(one)));
        // SetStorageItems, read only
        let set: unsafe extern "system" fn(*mut c_void, *mut c_void, u8) -> HRESULT = data.f(23);
        if set(data.0, list.0, 1) < 0 {
            return None;
        }
        if f.picture {
            // for apps that take a picture and no files
            if let Some(r) = factory("Windows.Storage.Streams.RandomAccessStreamReference", &IID_STREAM_STATICS).and_then(|s| winrt::get_obj_with(&s, 6, f.file.0)) {
                let bitmap: unsafe extern "system" fn(*mut c_void, *mut c_void) -> HRESULT = data.f(21);
                bitmap(data.0, r.0);
            }
        }
    }
    Some(())
}

unsafe extern "system" fn first(this: *mut c_void, out: *mut *mut c_void) -> HRESULT {
    let Some(f) = &(*(this as *const Object)).file else { return E_FAIL };
    *out = object(&ITERATOR, IID_ITERATOR, Some(File { file: again(&f.file), title: String::new(), picture: f.picture }));
    S_OK
}
unsafe extern "system" fn current(this: *mut c_void, out: *mut *mut c_void) -> HRESULT {
    let o = &*(this as *const Object);
    *out = std::ptr::null_mut();
    if o.done.load(Ordering::SeqCst) {
        return E_BOUNDS;
    }
    match o.file.as_ref().and_then(|f| f.file.query(&IID_STORAGE_ITEM)) {
        Some(c) => {
            *out = c.0;
            std::mem::forget(c);
            S_OK
        }
        None => E_NOINTERFACE,
    }
}
unsafe extern "system" fn has_current(this: *mut c_void, out: *mut u8) -> HRESULT {
    *out = !(*(this as *const Object)).done.load(Ordering::SeqCst) as u8;
    S_OK
}
unsafe extern "system" fn move_next(this: *mut c_void, out: *mut u8) -> HRESULT {
    (*(this as *const Object)).done.store(true, Ordering::SeqCst);
    *out = 0;
    S_OK
}
unsafe extern "system" fn get_many(this: *mut c_void, cap: u32, out: *mut *mut c_void, n: *mut u32) -> HRESULT {
    *n = 0;
    if cap == 0 || (*(this as *const Object)).done.load(Ordering::SeqCst) {
        return S_OK;
    }
    let hr = current(this, out);
    if hr == S_OK {
        *n = 1;
        (*(this as *const Object)).done.store(true, Ordering::SeqCst);
    }
    hr
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A data package made here takes the file through our list object and gives it back.
    #[test]
    fn package_takes_the_file() {
        std::thread::spawn(|| unsafe {
            CoInitializeEx(std::ptr::null_mut(), 0);
            let path = format!("{}\\rusty-share-{}.png", temp_dir(), GetCurrentProcessId());
            crate::capture::save_png(&path, 2, 2, &[255; 16]).unwrap();
            let file = File::open(&path, true).expect("StorageFile");
            assert_eq!(file.title, file_name(&path));
            // it is opened on one thread and used on another
            assert!(file.file.query(&IID_IAGILEOBJECT).is_some());
            let list = Com(object(&ITERABLE, IID_ITERABLE, Some(file)));
            assert!(list.query(&IID_IINSPECTABLE).is_some() && list.query(&IID_HANDLER).is_none());
            // IActivationFactory::ActivateInstance
            let f = factory("Windows.ApplicationModel.DataTransfer.DataPackage", &iid("00000035-0000-0000-c000-000000000046")).unwrap();
            let package = get_obj(&f, 6).unwrap().query(&iid("61ebf5c7-efea-4346-9554-981d7e198ffe")).unwrap();
            let set: unsafe extern "system" fn(*mut c_void, *mut c_void, u8) -> HRESULT = package.f(23);
            assert_eq!(set(package.0, list.0, 1), 0);
            // DataPackageView::AvailableFormats
            let view = get_obj(&package, 6).unwrap();
            let formats = get_obj(&view, 9).unwrap();
            assert!(winrt::get_i32(&formats, 7).unwrap() > 0);
            drop((view, formats, package, list));
            let _ = std::fs::remove_file(&path);
        })
        .join()
        .unwrap();
    }
}
