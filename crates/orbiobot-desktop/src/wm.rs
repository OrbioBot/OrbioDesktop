//! Window-manager integration for "close parks the app in the tray".
//!
//! GPUI 0.2.2 only exposes minimize; on Windows SW_MINIMIZE sends the window
//! to the taskbar, which is not tray semantics. On Windows the close veto
//! hides the window instead, and the tray Show command restores it.
//! Everywhere else minimize is the fallback.

#[cfg(not(target_os = "windows"))]
pub fn hide_to_tray() {}

#[cfg(not(target_os = "windows"))]
pub fn restore_from_tray() {}

#[cfg(target_os = "windows")]
pub fn hide_to_tray() {
    use windows_sys::Win32::UI::WindowsAndMessaging::{FindWindowW, SW_HIDE, ShowWindow};
    unsafe {
        let title: Vec<u16> = "Orbiobot Desktop\0".encode_utf16().collect();
        let hwnd = FindWindowW(std::ptr::null(), title.as_ptr());
        if hwnd != 0 {
            ShowWindow(hwnd, SW_HIDE);
        }
    }
}

#[cfg(target_os = "windows")]
pub fn restore_from_tray() {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        FindWindowW, SW_SHOW, SetForegroundWindow, ShowWindow,
    };
    unsafe {
        let title: Vec<u16> = "Orbiobot Desktop\0".encode_utf16().collect();
        let hwnd = FindWindowW(std::ptr::null(), title.as_ptr());
        if hwnd != 0 {
            ShowWindow(hwnd, SW_SHOW);
            SetForegroundWindow(hwnd);
        }
    }
}
