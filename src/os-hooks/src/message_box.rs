/// Shows an error in the system's own message box and waits until it is closed. Does nothing where
/// the system has none.
pub fn show_error_box(title: &str, text: &str) {
    platform::show_error_box(title, text);
}

#[cfg(windows)]
mod platform {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        MB_ICONERROR, MB_OK, MB_SETFOREGROUND, MessageBoxW,
    };

    pub fn show_error_box(title: &str, text: &str) {
        let wide = |text: &str| -> Vec<u16> { text.encode_utf16().chain(Some(0)).collect() };
        let (title, text) = (wide(title), wide(text));
        // SAFETY: both strings end with a zero and outlive the call; a null owner is allowed.
        unsafe {
            MessageBoxW(
                std::ptr::null_mut(),
                text.as_ptr(),
                title.as_ptr(),
                MB_OK | MB_ICONERROR | MB_SETFOREGROUND,
            );
        }
    }
}

#[cfg(not(windows))]
mod platform {
    pub fn show_error_box(_title: &str, _text: &str) {}
}
