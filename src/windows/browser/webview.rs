use super::super::{wide, wide_path};
use std::{
    ffi::c_void,
    fs,
    path::{Path, PathBuf},
    ptr::{null, null_mut},
    sync::{atomic::{AtomicU32, Ordering}, OnceLock},
};
use windows_sys::{
    core::GUID,
    Win32::{
        Foundation::{FreeLibrary, HWND, RECT, E_FAIL, E_NOINTERFACE, E_POINTER, S_OK},
        System::{
            Com::CoTaskMemFree,
            LibraryLoader::{GetProcAddress, LoadLibraryExW,
                LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR, LOAD_LIBRARY_SEARCH_SYSTEM32},
        },
    },
};

type Object = *mut c_void;
type Hresult = i32;
type Method = unsafe extern "system" fn(Object) -> Hresult;
type SetBool = unsafe extern "system" fn(Object, i32) -> Hresult;
type GetString = unsafe extern "system" fn(Object, *mut *mut u16) -> Hresult;
type EventMethod = unsafe extern "system" fn(Object, Object, *mut i64) -> Hresult;

const IUNKNOWN: GUID = GUID::from_u128(0x00000000_0000_0000_c000_000000000046);
const ENVIRONMENT: GUID = GUID::from_u128(0x4e8a3389_c9d8_4bd2_b6b5_124fee6cc14d);
const CONTROLLER: GUID = GUID::from_u128(0x6c4819f3_c9b7_4260_8127_c9f5bde7f68c);
const DEVTOOLS: GUID = GUID::from_u128(0x5c4889f0_5ef6_4c5a_952c_d8f1b92d0574);
const NAVIGATION: GUID = GUID::from_u128(0x9adbe429_f36d_432b_9ddc_f8881fbd76e3);
const POPUP: GUID = GUID::from_u128(0xd4c185fe_c81c_4989_97af_2d3fa7ab5651);
const SITE: &str = "https://howlongtobeat.com";

// These slots are the stable Win32 WebView2 COM interfaces. IUnknown uses slots 0–2.
const CREATE_CONTROLLER: usize = 3;
const CONTROLLER_VISIBLE: usize = 4;
const CONTROLLER_BOUNDS: usize = 6;
const CONTROLLER_CLOSE: usize = 24;
const CONTROLLER_VIEW: usize = 25;
const VIEW_SOURCE: usize = 4;
const VIEW_NAVIGATE: usize = 5;
const VIEW_NAVIGATION_STARTING: usize = 7;
const VIEW_DEVTOOLS: usize = 36;
const VIEW_NEW_WINDOW: usize = 44;
const ARGS_URI: usize = 3;
const ARGS_CANCEL_NAVIGATION: usize = 8;
const ARGS_HANDLE_POPUP: usize = 6;

fn checked(code: Hresult) -> Result<(), Hresult> {
    if code < 0 { Err(code) } else { Ok(()) }
}

unsafe fn method<T: Copy>(object: Object, slot: usize) -> T {
    let table = unsafe { *object.cast::<*const *const c_void>() };
    let address = unsafe { *table.add(slot) };
    unsafe { std::mem::transmute_copy(&address) }
}

pub struct Com(Object);

impl Com {
    unsafe fn retain(object: Object) -> Self {
        let add_ref: unsafe extern "system" fn(Object) -> u32 = unsafe { method(object, 1) };
        unsafe { add_ref(object); }
        Self(object)
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        let release: unsafe extern "system" fn(Object) -> u32 = unsafe { method(self.0, 2) };
        unsafe { release(self.0); }
    }
}

#[repr(C)]
struct Unknown {
    query: unsafe extern "system" fn(*mut Callback, *const GUID, *mut Object) -> Hresult,
    add_ref: unsafe extern "system" fn(*mut Callback) -> u32,
    release: unsafe extern "system" fn(*mut Callback) -> u32,
}

#[repr(C)]
struct Completion {
    unknown: Unknown,
    invoke: unsafe extern "system" fn(*mut Callback, Hresult, Object) -> Hresult,
}

#[repr(C)]
struct ViewEvent {
    unknown: Unknown,
    invoke: unsafe extern "system" fn(*mut Callback, Object, Object) -> Hresult,
}

type OnComplete = Box<dyn Fn(Hresult, Object)>;

#[repr(C)]
struct Callback {
    vtable: *const Unknown,
    refs: AtomicU32,
    iid: GUID,
    completed: Option<OnComplete>,
}

fn same_guid(left: &GUID, right: &GUID) -> bool {
    left.data1 == right.data1 && left.data2 == right.data2 && left.data3 == right.data3
        && left.data4 == right.data4
}

unsafe extern "system" fn query(this: *mut Callback, iid: *const GUID, out: *mut Object) -> Hresult {
    if iid.is_null() || out.is_null() { return E_POINTER; }
    unsafe {
        *out = null_mut();
        if !same_guid(&*iid, &IUNKNOWN) && !same_guid(&*iid, &(*this).iid) { return E_NOINTERFACE; }
        add_ref(this);
        *out = this.cast();
    }
    S_OK
}

unsafe extern "system" fn add_ref(this: *mut Callback) -> u32 {
    unsafe { (*this).refs.fetch_add(1, Ordering::Relaxed) + 1 }
}

unsafe extern "system" fn release(this: *mut Callback) -> u32 {
    let remaining = unsafe { (*this).refs.fetch_sub(1, Ordering::Release) - 1 };
    if remaining == 0 {
        std::sync::atomic::fence(Ordering::Acquire);
        unsafe { drop(Box::from_raw(this)); }
    }
    remaining
}

unsafe extern "system" fn complete(this: *mut Callback, code: Hresult, result: Object) -> Hresult {
    if let Some(callback) = unsafe { &(*this).completed } {
        callback(code, result);
    }
    S_OK
}

unsafe extern "system" fn navigation(_: *mut Callback, _: Object, args: Object) -> Hresult {
    if !unsafe { get_string(args, ARGS_URI) }.is_ok_and(|url| trusted(&url)) {
        let cancel: SetBool = unsafe { method(args, ARGS_CANCEL_NAVIGATION) };
        return unsafe { cancel(args, 1) };
    }
    S_OK
}

unsafe extern "system" fn popup(_: *mut Callback, view: Object, args: Object) -> Hresult {
    let handle: SetBool = unsafe { method(args, ARGS_HANDLE_POPUP) };
    let result = unsafe { handle(args, 1) };
    if let Ok(url) = unsafe { get_string(args, ARGS_URI) } {
        if trusted(&url) {
            let _ = unsafe { navigate(view, &url) };
        }
    }
    result
}

fn trusted(url: &str) -> bool {
    url == SITE || url.strip_prefix(SITE).is_some_and(|rest| rest.starts_with('/'))
}

const UNKNOWN: Unknown = Unknown { query, add_ref, release };
static COMPLETION: Completion = Completion { unknown: UNKNOWN, invoke: complete };
static NAVIGATION_EVENT: ViewEvent = ViewEvent { unknown: UNKNOWN, invoke: navigation };
static POPUP_EVENT: ViewEvent = ViewEvent { unknown: UNKNOWN, invoke: popup };

fn callback(vtable: &'static Unknown, iid: GUID, completed: Option<OnComplete>) -> Com {
    Com(Box::into_raw(Box::new(Callback {
        vtable,
        refs: AtomicU32::new(1),
        iid,
        completed,
    })).cast())
}

fn object_callback(iid: GUID, done: impl Fn(Result<Com, Hresult>) + 'static) -> Com {
    callback(&COMPLETION.unknown, iid, Some(Box::new(move |code, result| {
        done(checked(code).and_then(|()| {
            if result.is_null() { Err(E_FAIL) } else { Ok(unsafe { Com::retain(result) }) }
        }));
    })))
}

unsafe fn read_utf16(value: *const u16) -> String {
    let mut length = 0;
    while unsafe { *value.add(length) } != 0 { length += 1; }
    String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(value, length) })
}

unsafe fn get_string(object: Object, slot: usize) -> Result<String, Hresult> {
    let get: GetString = unsafe { method(object, slot) };
    let mut value = null_mut();
    checked(unsafe { get(object, &mut value) })?;
    if value.is_null() { return Err(E_FAIL); }
    let text = unsafe { read_utf16(value) };
    unsafe { CoTaskMemFree(value.cast()); }
    Ok(text)
}

unsafe fn navigate(view: Object, url: &str) -> Result<(), Hresult> {
    let call: unsafe extern "system" fn(Object, *const u16) -> Hresult = unsafe { method(view, VIEW_NAVIGATE) };
    checked(unsafe { call(view, wide(url).as_ptr()) })
}

type OfficialLoader = unsafe extern "system" fn(*const u16, *const u16, Object, Object) -> Hresult;
type RuntimeLoader = unsafe extern "system" fn(bool, i32, *const u16, Object, Object) -> Hresult;

#[derive(Clone, Copy)]
enum Loader {
    Official(OfficialLoader),
    Evergreen(RuntimeLoader),
}

static LOADER: OnceLock<Loader> = OnceLock::new();

fn runtime_paths() -> Vec<PathBuf> {
    let mut folders = Vec::new();
    for base in ["ProgramFiles(x86)", "ProgramFiles", "LOCALAPPDATA"].into_iter().filter_map(std::env::var_os) {
        let folder = PathBuf::from(base).join("Microsoft").join("EdgeWebView").join("Application");
        if let Ok(entries) = fs::read_dir(folder) {
            for entry in entries.flatten() {
                let name = entry.file_name();
                let Some(version) = name.to_str().and_then(|version| {
                    version.split('.').map(str::parse::<u32>).collect::<Result<Vec<_>, _>>().ok()
                }) else { continue; };
                let library = entry.path().join("EBWebView").join("x64").join("EmbeddedBrowserWebView.dll");
                if version.len() == 4 && library.is_file() {
                    folders.push((version, library));
                }
            }
        }
    }
    folders.sort_unstable_by(|left, right| right.0.cmp(&left.0));
    folders.into_iter().map(|(_, path)| path).collect()
}

fn load() -> Result<Loader, String> {
    if let Some(loader) = LOADER.get() { return Ok(*loader); }
    let flags = LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32;
    if let Ok(exe) = std::env::current_exe() {
        let path = exe.with_file_name("WebView2Loader.dll");
        let module = unsafe { LoadLibraryExW(wide_path(&path).as_ptr(), null_mut(), flags) };
        if !module.is_null() {
            if let Some(symbol) = unsafe { GetProcAddress(module, c"CreateCoreWebView2EnvironmentWithOptions".as_ptr().cast()) } {
                let loader = Loader::Official(unsafe { std::mem::transmute::<_, OfficialLoader>(symbol) });
                return Ok(*LOADER.get_or_init(|| loader));
            }
            unsafe { FreeLibrary(module); }
        }
    }
    // Evergreen exposes this entry point in the installed runtime to support direct startup.
    // The SDK loader above takes priority when supplied next to the application.
    for path in runtime_paths() {
        let module = unsafe { LoadLibraryExW(wide_path(&path).as_ptr(), null_mut(), flags) };
        if !module.is_null() {
            if let Some(symbol) = unsafe { GetProcAddress(module, c"CreateWebViewEnvironmentWithOptionsInternal".as_ptr().cast()) } {
                let loader = Loader::Evergreen(unsafe { std::mem::transmute::<_, RuntimeLoader>(symbol) });
                return Ok(*LOADER.get_or_init(|| loader));
            }
            unsafe { FreeLibrary(module); }
        }
    }
    Err("Microsoft Edge WebView2 Runtime bulunamadı. Windows'a WebView2 Runtime kurup tekrar dene.".into())
}

pub fn start(profile: &Path, done: impl Fn(Result<Com, Hresult>) + 'static) -> Result<(), String> {
    let loader = load()?;
    let path = wide_path(profile);
    let completion = object_callback(ENVIRONMENT, done);
    let code = unsafe {
        match loader {
            Loader::Official(start) => start(null(), path.as_ptr(), null_mut(), completion.0),
            Loader::Evergreen(start) => start(true, 0, path.as_ptr(), null_mut(), completion.0),
        }
    };
    checked(code).map_err(|code| format!("WebView2 başlatılamadı (0x{:08X}).", code as u32))
}

pub fn attach(environment: &Com, parent: HWND, done: impl Fn(Result<Com, Hresult>) + 'static) -> Result<(), Hresult> {
    let completion = object_callback(CONTROLLER, done);
    let create: unsafe extern "system" fn(Object, HWND, Object) -> Hresult =
        unsafe { method(environment.0, CREATE_CONTROLLER) };
    checked(unsafe { create(environment.0, parent, completion.0) })
}

pub struct Controller {
    view: Com,
    controller: Com,
}

impl Controller {
    pub fn new(controller: Com) -> Result<Self, Hresult> {
        let get: unsafe extern "system" fn(Object, *mut Object) -> Hresult =
            unsafe { method(controller.0, CONTROLLER_VIEW) };
        let mut view = null_mut();
        checked(unsafe { get(controller.0, &mut view) })?;
        if view.is_null() { return Err(E_FAIL); }
        let instance = Self { view: Com(view), controller };
        instance.event(VIEW_NAVIGATION_STARTING, NAVIGATION, &NAVIGATION_EVENT)?;
        instance.event(VIEW_NEW_WINDOW, POPUP, &POPUP_EVENT)?;
        let visible: SetBool = unsafe { method(instance.controller.0, CONTROLLER_VISIBLE) };
        checked(unsafe { visible(instance.controller.0, 1) })?;
        Ok(instance)
    }

    fn event(&self, slot: usize, iid: GUID, table: &'static ViewEvent) -> Result<(), Hresult> {
        let handler = callback(&table.unknown, iid, None);
        let add: EventMethod = unsafe { method(self.view.0, slot) };
        let mut token = 0;
        checked(unsafe { add(self.view.0, handler.0, &mut token) })
    }

    pub fn source(&self) -> Result<String, Hresult> {
        unsafe { get_string(self.view.0, VIEW_SOURCE) }
    }

    pub fn navigate(&self, url: &str) -> Result<(), Hresult> {
        unsafe { navigate(self.view.0, url) }
    }

    pub fn resize(&self, bounds: RECT) {
        let resize: unsafe extern "system" fn(Object, RECT) -> Hresult =
            unsafe { method(self.controller.0, CONTROLLER_BOUNDS) };
        unsafe { resize(self.controller.0, bounds); }
    }

    pub fn cookies(&self, record: u64, done: impl Fn(Result<String, Hresult>) + 'static) -> Result<(), Hresult> {
        let completed = callback(&COMPLETION.unknown, DEVTOOLS, Some(Box::new(move |code, value| {
            done(checked(code).and_then(|()| {
                if value.is_null() { Err(E_FAIL) } else { Ok(unsafe { read_utf16(value.cast()) }) }
            }));
        })));
        let call: unsafe extern "system" fn(Object, *const u16, *const u16, Object) -> Hresult =
            unsafe { method(self.view.0, VIEW_DEVTOOLS) };
        let params = wide(&format!(
            r#"{{"urls":["{SITE}/","{SITE}/api/submit","{SITE}/submit/edit/{record}"]}}"#
        ));
        checked(unsafe { call(self.view.0, wide("Network.getCookies").as_ptr(), params.as_ptr(), completed.0) })
    }
}

impl Drop for Controller {
    fn drop(&mut self) {
        let close: Method = unsafe { method(self.controller.0, CONTROLLER_CLOSE) };
        unsafe { close(self.controller.0); }
    }
}
