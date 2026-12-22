/// The user's regional short date and time patterns and the names they refer to, as Windows
/// "Region" settings hold them (user overrides included). Patterns use Windows picture syntax.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UserLocaleFormats {
    pub short_date: String,
    pub short_time: String,
    pub month_names: Vec<String>,
    pub month_abbreviations: Vec<String>,
    pub day_names: Vec<String>,
    pub day_abbreviations: Vec<String>,
    pub am: String,
    pub pm: String,
}

#[cfg(windows)]
pub fn user_locale_formats() -> Option<UserLocaleFormats> {
    use windows_sys::Win32::Globalization::{
        LOCALE_S1159, LOCALE_S2359, LOCALE_SABBREVDAYNAME1, LOCALE_SABBREVMONTHNAME1,
        LOCALE_SDAYNAME1, LOCALE_SMONTHNAME1, LOCALE_SSHORTDATE, LOCALE_SSHORTTIME,
    };

    fn info(kind: u32) -> Option<String> {
        let mut buffer = [0u16; 128];
        // SAFETY: a null locale name means LOCALE_NAME_USER_DEFAULT; the buffer length is passed in.
        let written = unsafe {
            windows_sys::Win32::Globalization::GetLocaleInfoEx(
                std::ptr::null(),
                kind,
                buffer.as_mut_ptr(),
                buffer.len() as i32,
            )
        };
        let len = usize::try_from(written).ok()?.checked_sub(1)?;
        Some(String::from_utf16_lossy(&buffer[..len]))
    }
    fn series(first: u32, count: u32) -> Option<Vec<String>> {
        (0..count).map(|i| info(first + i)).collect()
    }

    Some(UserLocaleFormats {
        short_date: info(LOCALE_SSHORTDATE)?,
        short_time: info(LOCALE_SSHORTTIME)?,
        month_names: series(LOCALE_SMONTHNAME1, 12)?,
        month_abbreviations: series(LOCALE_SABBREVMONTHNAME1, 12)?,
        day_names: series(LOCALE_SDAYNAME1, 7)?,
        day_abbreviations: series(LOCALE_SABBREVDAYNAME1, 7)?,
        am: info(LOCALE_S1159)?,
        pm: info(LOCALE_S2359)?,
    })
}

#[cfg(not(windows))]
pub fn user_locale_formats() -> Option<UserLocaleFormats> {
    None
}
