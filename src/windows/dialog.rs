use super::wide;
use std::{mem::zeroed, ptr::{null, null_mut}};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::{GetStockObject, DEFAULT_GUI_FONT},
    System::LibraryLoader::GetModuleHandleW,
    UI::{Controls::{EM_SETLIMITTEXT, EM_SETSEL}, Input::KeyboardAndMouse::{EnableWindow, SetFocus}, WindowsAndMessaging::*},
};

pub fn create(parent: HWND, class: &str, title: &str, width: i32, height: i32,
    procedure: WNDPROC, resizable: bool) -> HWND
{
    let class = wide(class);
    let instance = unsafe { GetModuleHandleW(null()) };
    let definition = WNDCLASSW {
        lpfnWndProc: procedure,
        hInstance: instance,
        lpszClassName: class.as_ptr(),
        hCursor: unsafe { LoadCursorW(null_mut(), IDC_ARROW) },
        hbrBackground: (windows_sys::Win32::Graphics::Gdi::COLOR_WINDOW as usize + 1) as _,
        ..unsafe { zeroed() }
    };
    let style = WS_CAPTION | WS_SYSMENU | if resizable { WS_THICKFRAME | WS_MAXIMIZEBOX } else { 0 };
    unsafe {
        RegisterClassW(&definition);
        CreateWindowExW(WS_EX_DLGMODALFRAME | WS_EX_CONTROLPARENT, class.as_ptr(),
            wide(title).as_ptr(), style, CW_USEDEFAULT, CW_USEDEFAULT, width, height,
            parent, null_mut(), instance, null())
    }
}

pub fn control(window: HWND, class: &str, label: &str, style: u32,
    id: usize, bounds: [i32; 4]) -> HWND
{
    let [x, y, width, height] = bounds;
    unsafe {
        let control = CreateWindowExW(0, wide(class).as_ptr(), wide(label).as_ptr(),
            WS_CHILD | WS_VISIBLE | style, x, y, width, height, window, id as HMENU,
            GetModuleHandleW(null()), null());
        SendMessageW(control, WM_SETFONT, GetStockObject(DEFAULT_GUI_FONT) as usize, 0);
        control
    }
}

pub struct Modal {
    pub window: HWND,
    parent: HWND,
}

impl Modal {
    pub fn open(parent: HWND, window: HWND) -> Self {
        unsafe {
            EnableWindow(parent, 0);
            ShowWindow(window, SW_SHOW);
        }
        Self { window, parent }
    }

    pub fn next(&self) -> Option<MSG> {
        if unsafe { IsWindow(self.window) } == 0 {
            return None;
        }
        let mut message: MSG = unsafe { zeroed() };
        match unsafe { GetMessageW(&mut message, null_mut(), 0, 0) } {
            1.. => Some(message),
            0 => {
                unsafe { PostQuitMessage(message.wParam as i32); }
                None
            }
            _ => None,
        }
    }

    pub fn dispatch(&self, message: &mut MSG) {
        unsafe {
            if IsDialogMessageW(self.window, message) == 0 {
                TranslateMessage(message);
                DispatchMessageW(message);
            }
        }
    }
}

impl Drop for Modal {
    fn drop(&mut self) {
        unsafe {
            EnableWindow(self.parent, 1);
            if IsWindow(self.window) != 0 {
                DestroyWindow(self.window);
            }
            SetForegroundWindow(self.parent);
        }
    }
}

pub const ACTION: u32 = WM_APP + 32;

pub unsafe extern "system" fn procedure(window: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if msg == WM_COMMAND && w & 0xffff == IDOK as usize {
        unsafe { PostMessageW(window, ACTION, 0, 0); }
        return 0;
    }
    if msg == WM_COMMAND && w & 0xffff == IDCANCEL as usize {
        unsafe { DestroyWindow(window); }
        return 0;
    }
    unsafe { DefWindowProcW(window, msg, w, l) }
}

pub fn rename(parent: HWND, current: &str) -> Option<Option<String>> {
    text_entry(parent, "Oyun adını değiştir", "Görünen ad (boş bırakırsan dosya adı kullanılır)",
        current, "Kaydet", |value| Ok((!value.is_empty()).then(|| value.to_owned())))
}

pub fn subtract_minutes(parent: HWND) -> Option<u64> {
    text_entry(parent, "Süreden çıkar", "Çıkarılacak süreyi dakika olarak gir.", "", "Çıkar", |value| {
        if value.bytes().all(|byte| byte.is_ascii_digit()) && value.bytes().any(|byte| byte != b'0') {
            Ok(value.trim_start_matches('0').parse().unwrap_or(u64::MAX))
        } else {
            Err("Dakika için sıfırdan büyük bir tam sayı gir.")
        }
    })
}

fn text_entry<T>(parent: HWND, title: &str, prompt: &str, current: &str, action: &str,
    parse: impl Fn(&str) -> Result<T, &'static str>) -> Option<T>
{
    let window = create(parent, "OyunSaat.TextEntry", title, 400, 155, Some(procedure), false);
    if window.is_null() { return None; }
    let label = control(window, "STATIC", prompt, 0, 0, [14, 12, 360, 22]);
    let edit = control(window, "EDIT", current,
        WS_TABSTOP | WS_BORDER | ES_AUTOHSCROLL as u32, 20, [14, 36, 355, 26]);
    control(window, "BUTTON", action, WS_TABSTOP | BS_DEFPUSHBUTTON as u32, IDOK as usize, [201, 75, 80, 26]);
    control(window, "BUTTON", "İptal", WS_TABSTOP, IDCANCEL as usize, [289, 75, 80, 26]);
    unsafe { SendMessageW(edit, EM_SETLIMITTEXT, 120, 0); }
    let modal = Modal::open(parent, window);
    unsafe { SetFocus(edit); SendMessageW(edit, EM_SETSEL, 0, -1); }
    while let Some(mut message) = modal.next() {
        if message.hwnd == window && message.message == ACTION {
            let mut value = [0_u16; 121];
            let length = unsafe { GetWindowTextW(edit, value.as_mut_ptr(), value.len() as i32) };
            let value = String::from_utf16_lossy(&value[..length as usize]);
            match parse(value.trim()) {
                Ok(value) => return Some(value),
                Err(error) => unsafe {
                    SetWindowTextW(label, wide(error).as_ptr());
                    SetFocus(edit);
                    SendMessageW(edit, EM_SETSEL, 0, -1);
                },
            }
            continue;
        }
        modal.dispatch(&mut message);
    }
    None
}

pub fn merge_target(parent: HWND, choices: &[(usize, String)]) -> Option<usize> {
    let window = create(parent, "OyunSaat.Merge", "Hedef oyunu seç", 570, 340, Some(procedure), false);
    if window.is_null() { return None }
    let list = control(window, "LISTBOX", "", WS_TABSTOP | WS_BORDER | WS_VSCROLL | WS_HSCROLL,
        20, [14, 14, 526, 228]);
    control(window, "BUTTON", "Seç", WS_TABSTOP | BS_DEFPUSHBUTTON as u32, IDOK as usize, [372, 254, 80, 26]);
    control(window, "BUTTON", "İptal", WS_TABSTOP, IDCANCEL as usize, [460, 254, 80, 26]);
    unsafe {
        let mut extent = 0;
        for (i, (_, text)) in choices.iter().enumerate() {
            let text = wide(text);
            if SendMessageW(list, LB_ADDSTRING, 0, text.as_ptr() as isize) != i as isize {
                DestroyWindow(window);
                return None
            }
            extent = extent.max(text.len() * 10);
        }
        SendMessageW(list, LB_SETHORIZONTALEXTENT, extent, 0);
        SendMessageW(list, LB_SETCURSEL, 0, 0);
    }
    let modal = Modal::open(parent, window);
    unsafe { SetFocus(list); }
    while let Some(mut message) = modal.next() {
        if message.hwnd == window && message.message == ACTION {
            let selected = unsafe { SendMessageW(list, LB_GETCURSEL, 0, 0) };
            return choices.get(selected as usize).map(|c| c.0);
        }
        modal.dispatch(&mut message);
    }
    None
}
