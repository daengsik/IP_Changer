//! Windows 셸과 맞닿는 부분. 다른 운영체제에서는 화면 확인용으로 아무 일도 하지 않는다.

pub use imp::*;

pub enum Instance {
    First(InstanceGuard),
    /// 이미 켜져 있는 창을 앞으로 불러냈다.
    Notified,
    /// v2가 실행 중이다.
    OlderVersion,
}

#[cfg(windows)]
mod imp {
    use std::mem::{size_of, zeroed};
    use std::path::Path;
    use std::ptr::{null, null_mut};

    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows_sys::Win32::Foundation::{
        CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HANDLE, HWND, RECT,
    };
    use windows_sys::Win32::Graphics::Dwm::DwmSetWindowAttribute;
    use windows_sys::Win32::Graphics::Gdi::{MonitorFromRect, MONITOR_DEFAULTTONULL};
    use windows_sys::Win32::System::Threading::{
        CreateEventW, CreateMutexW, OpenEventW, SetEvent, WaitForSingleObject, EVENT_MODIFY_STATE,
        INFINITE,
    };
    use windows_sys::Win32::UI::HiDpi::GetDpiForSystem;
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        AllowSetForegroundWindow, GetSystemMetrics, MessageBoxW, SetForegroundWindow,
        SystemParametersInfoW, ASFW_ANY, MB_ICONINFORMATION, SM_CYCAPTION, SPI_GETWORKAREA,
        SW_SHOWNORMAL,
    };

    use super::Instance;
    use crate::store::WindowRect;

    // v2와 같은 이름이다. 두 버전이 같은 데이터 파일을 동시에 고치지 못하게 막는다.
    const MUTEX: &str = "Local\\IPChanger_KDY_Single_Instance";
    const SHOW_EVENT: &str = "Local\\IPChanger_V3_Show";

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain([0]).collect()
    }

    pub struct InstanceGuard {
        _mutex: HANDLE,
        show: HANDLE,
    }

    pub fn claim_instance() -> Instance {
        unsafe {
            let mutex = CreateMutexW(null(), 0, wide(MUTEX).as_ptr());
            if !mutex.is_null() && GetLastError() == ERROR_ALREADY_EXISTS {
                CloseHandle(mutex);
                let show = OpenEventW(EVENT_MODIFY_STATE, 0, wide(SHOW_EVENT).as_ptr());
                if show.is_null() {
                    return Instance::OlderVersion;
                }
                AllowSetForegroundWindow(ASFW_ANY);
                SetEvent(show);
                CloseHandle(show);
                return Instance::Notified;
            }
            let show = CreateEventW(null(), 0, 0, wide(SHOW_EVENT).as_ptr());
            Instance::First(InstanceGuard { _mutex: mutex, show })
        }
    }

    impl InstanceGuard {
        /// 핸들은 프로세스가 끝날 때 Windows가 닫는다.
        pub fn on_second_launch(self, show_window: impl Fn() + Send + 'static) {
            let event = self.show as usize;
            if event != 0 {
                std::thread::spawn(move || {
                    while unsafe { WaitForSingleObject(event as HANDLE, INFINITE) } == 0 {
                        show_window();
                    }
                });
            }
        }
    }

    pub fn message(text: &str) {
        unsafe {
            MessageBoxW(
                null_mut(),
                wide(text).as_ptr(),
                wide("IP Changer").as_ptr(),
                MB_ICONINFORMATION,
            );
        }
    }

    pub fn open_folder(path: &Path) {
        let path = wide(&path.to_string_lossy());
        unsafe {
            ShellExecuteW(
                null_mut(),
                wide("open").as_ptr(),
                path.as_ptr(),
                null(),
                null(),
                SW_SHOWNORMAL,
            );
        }
    }

    fn hwnd(window: &slint::Window) -> Option<HWND> {
        let handle = window.window_handle();
        let raw = handle.window_handle().ok()?.as_raw();
        match raw {
            RawWindowHandle::Win32(h) => Some(h.hwnd.get() as HWND),
            _ => None,
        }
    }

    /// 제목 표시줄을 본문과 같은 색으로 칠한다. 색 지정은 Windows 11부터 되고, 10에서는 무시된다.
    pub fn style_title_bar(window: &slint::Window, dark: bool) {
        const IMMERSIVE_DARK_MODE: u32 = 20;
        const CAPTION_COLOR: u32 = 35;
        const TEXT_COLOR: u32 = 36;
        let Some(hwnd) = hwnd(window) else { return };
        // COLORREF는 0x00BBGGRR 순서다. 값은 theme.slint의 rail, ink와 같다.
        let (caption, text) =
            if dark { (0x0014_1210, 0x00F0_EFEC) } else { (0x00F4_F4F2, 0x001B_1916) };
        for (attribute, value) in
            [(IMMERSIVE_DARK_MODE, u32::from(dark)), (CAPTION_COLOR, caption), (TEXT_COLOR, text)]
        {
            unsafe {
                DwmSetWindowAttribute(
                    hwnd,
                    attribute,
                    (&raw const value).cast(),
                    size_of::<u32>() as u32,
                );
            }
        }
    }

    pub fn bring_to_front(window: &slint::Window) {
        if window.is_minimized() {
            window.set_minimized(false);
        }
        if let Some(hwnd) = hwnd(window) {
            unsafe { SetForegroundWindow(hwnd) };
        }
    }

    pub fn is_on_screen(rect: &WindowRect) -> bool {
        // 제목 표시줄이 보여야 창을 옮길 수 있다.
        let title = RECT {
            left: rect.x + 40,
            top: rect.y,
            right: rect.x + rect.width as i32 - 40,
            bottom: rect.y + unsafe { GetSystemMetrics(SM_CYCAPTION) },
        };
        rect.width >= 400
            && rect.height >= 300
            && !unsafe { MonitorFromRect(&title, MONITOR_DEFAULTTONULL) }.is_null()
    }

    pub fn centered(width: f32, height: f32) -> Option<WindowRect> {
        unsafe {
            let scale = GetDpiForSystem() as f32 / 96.0;
            let mut area: RECT = zeroed();
            if SystemParametersInfoW(SPI_GETWORKAREA, 0, (&raw mut area).cast(), 0) == 0 {
                return None;
            }
            let caption = GetSystemMetrics(SM_CYCAPTION);
            let (max_w, max_h) = (area.right - area.left, area.bottom - area.top - caption - 16);
            let (w, h) =
                (((width * scale) as i32).min(max_w), ((height * scale) as i32).min(max_h));
            Some(WindowRect {
                x: area.left + (max_w - w) / 2,
                y: area.top + (max_h - h) / 2,
                width: w.max(1) as u32,
                height: h.max(1) as u32,
            })
        }
    }
}

#[cfg(not(windows))]
mod imp {
    use super::Instance;
    use crate::store::WindowRect;

    pub struct InstanceGuard;

    impl InstanceGuard {
        pub fn on_second_launch(self, _show_window: impl Fn() + Send + 'static) {}
    }

    pub fn claim_instance() -> Instance {
        Instance::First(InstanceGuard)
    }
    pub fn message(text: &str) {
        eprintln!("{text}");
    }
    pub fn open_folder(_path: &std::path::Path) {}
    pub fn style_title_bar(_window: &slint::Window, _dark: bool) {}
    pub fn bring_to_front(_window: &slint::Window) {}
    pub fn is_on_screen(_rect: &WindowRect) -> bool {
        true
    }
    pub fn centered(_width: f32, _height: f32) -> Option<WindowRect> {
        None
    }
}
