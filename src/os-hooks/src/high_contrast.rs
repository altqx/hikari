/// Whether Windows' high-contrast mode is on; always `false` on other systems.
pub fn high_contrast_on() -> bool {
    platform::high_contrast_on()
}

#[cfg(windows)]
mod platform {
    use windows_sys::Win32::UI::Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW};
    use windows_sys::Win32::UI::WindowsAndMessaging::{SPI_GETHIGHCONTRAST, SystemParametersInfoW};

    pub fn high_contrast_on() -> bool {
        let mut contrast = HIGHCONTRASTW {
            cbSize: std::mem::size_of::<HIGHCONTRASTW>() as u32,
            ..Default::default()
        };
        // SAFETY: `contrast` is a writable HIGHCONTRASTW whose cbSize is set.
        let read = unsafe {
            SystemParametersInfoW(
                SPI_GETHIGHCONTRAST,
                contrast.cbSize,
                (&raw mut contrast).cast(),
                0,
            )
        } != 0;
        read && contrast.dwFlags & HCF_HIGHCONTRASTON != 0
    }
}

#[cfg(not(windows))]
mod platform {
    pub fn high_contrast_on() -> bool {
        false
    }
}
