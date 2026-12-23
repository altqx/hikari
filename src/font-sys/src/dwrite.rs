use std::collections::HashMap;
use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::path::Path;

use hikari_fonts::{FaceListProgress, SystemFace, face_covers_all};
use windows::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
use windows::Win32::Globalization::GetUserDefaultLocaleName;
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_STRETCH, DWRITE_FONT_STYLE_NORMAL,
    DWRITE_INFORMATIONAL_STRING_ID, DWRITE_INFORMATIONAL_STRING_POSTSCRIPT_NAME,
    DWRITE_INFORMATIONAL_STRING_PREFERRED_FAMILY_NAMES,
    DWRITE_INFORMATIONAL_STRING_WIN32_FAMILY_NAMES,
    DWRITE_INFORMATIONAL_STRING_WIN32_SUBFAMILY_NAMES, DWriteCreateFactory, IDWriteFactory,
    IDWriteFont, IDWriteFontCollection, IDWriteLocalFontFileLoader, IDWriteLocalizedStrings,
};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAG_BACKUP_SEMANTICS, FILE_NAME_NORMALIZED, FILE_READ_ATTRIBUTES,
    FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, GETFINALPATHNAMEBYHANDLE_FLAGS,
    GetFinalPathNameByHandleW, OPEN_EXISTING, VOLUME_NAME_DOS,
};
use windows::core::{BOOL, Interface, PCWSTR};

fn width_percent(stretch: DWRITE_FONT_STRETCH) -> i32 {
    match stretch.0 {
        1 => 50,
        2 => 63,
        3 => 75,
        4 => 88,
        6 => 113,
        7 => 125,
        8 => 150,
        9 => 200,
        _ => 100,
    }
}

fn utf16_to_string(slice: &[u16]) -> String {
    let end = slice.iter().position(|&c| c == 0).unwrap_or(slice.len());
    OsString::from_wide(&slice[..end])
        .to_string_lossy()
        .into_owned()
}

fn on_disk_path(wide: &[u16]) -> String {
    let mut nul_term = wide.to_vec();
    if nul_term.last().copied() != Some(0) {
        nul_term.push(0);
    }
    // SAFETY: `nul_term` is NUL-terminated UTF-16 and we only read file attributes.
    let handle = unsafe {
        CreateFileW(
            PCWSTR(nul_term.as_ptr()),
            FILE_READ_ATTRIBUTES.0,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            None,
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS,
            None,
        )
    };
    let Ok(handle) = handle else {
        return utf16_to_string(wide);
    };
    if handle == INVALID_HANDLE_VALUE {
        return utf16_to_string(wide);
    }
    let flags = GETFINALPATHNAMEBYHANDLE_FLAGS(FILE_NAME_NORMALIZED.0 | VOLUME_NAME_DOS.0);
    let mut buf = vec![0u16; 260];
    // SAFETY: `handle` is open and `buf` is a writable UTF-16 buffer.
    let mut n = unsafe { GetFinalPathNameByHandleW(handle, &mut buf, flags) } as usize;
    if n >= buf.len() {
        buf.resize(n + 1, 0);
        // SAFETY: resized buffer holds `n + 1` UTF-16 code units.
        n = unsafe { GetFinalPathNameByHandleW(handle, &mut buf, flags) } as usize;
    }
    // SAFETY: `handle` was opened by CreateFileW above.
    let _ = unsafe { CloseHandle(handle) };
    if n == 0 || n >= buf.len() {
        return utf16_to_string(wide);
    }
    let path = utf16_to_string(&buf[..n]);
    if let Some(rest) = path.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{rest}")
    } else if let Some(rest) = path.strip_prefix(r"\\?\") {
        rest.to_owned()
    } else {
        path
    }
}

fn get_info_strings(font: &IDWriteFont, id: DWRITE_INFORMATIONAL_STRING_ID) -> Vec<String> {
    let mut out = Vec::new();
    let mut list: Option<IDWriteLocalizedStrings> = None;
    let mut exists = BOOL(0);
    // SAFETY: COM call on valid IDWriteFont interface pointer.
    let ok = unsafe { font.GetInformationalStrings(id, &mut list, &mut exists) };
    if ok.is_err() || !exists.as_bool() {
        return out;
    }
    let Some(list) = list else {
        return out;
    };
    // SAFETY: `list` is a valid IDWriteLocalizedStrings interface.
    let count = unsafe { list.GetCount() };
    for i in 0..count {
        // SAFETY: `i < count` on valid COM list.
        let Ok(len) = (unsafe { list.GetStringLength(i) }) else {
            continue;
        };
        let mut buf = vec![0u16; len as usize + 1];
        // SAFETY: `buf` has space for `len + 1` UTF-16 units including NUL.
        if unsafe { list.GetString(i, &mut buf) }.is_ok() {
            out.push(utf16_to_string(&buf));
        }
    }
    out
}

fn get_localized_string(font: &IDWriteFont, id: DWRITE_INFORMATIONAL_STRING_ID) -> String {
    let mut list: Option<IDWriteLocalizedStrings> = None;
    let mut exists = BOOL(0);
    // SAFETY: COM call on valid IDWriteFont interface pointer.
    let ok = unsafe { font.GetInformationalStrings(id, &mut list, &mut exists) };
    if ok.is_err() || !exists.as_bool() {
        return String::new();
    }
    let Some(list) = list else {
        return String::new();
    };
    let mut index = 0u32;
    let mut found = BOOL(0);
    let mut locale = [0u16; 85];
    // SAFETY: `locale` is a writable UTF-16 buffer of LOCALE_NAME_MAX_LENGTH (85).
    if unsafe { GetUserDefaultLocaleName(&mut locale) } > 0 {
        // SAFETY: `locale` is NUL-terminated UTF-16.
        let _ = unsafe { list.FindLocaleName(PCWSTR(locale.as_ptr()), &mut index, &mut found) };
    }
    if !found.as_bool() {
        let en_us: Vec<u16> = "en-us\0".encode_utf16().collect();
        // SAFETY: `en_us` is NUL-terminated UTF-16.
        let _ = unsafe { list.FindLocaleName(PCWSTR(en_us.as_ptr()), &mut index, &mut found) };
    }
    if !found.as_bool() {
        index = 0;
    }
    // SAFETY: `list` is valid; check bounds before indexing.
    let count = unsafe { list.GetCount() };
    if index >= count {
        return String::new();
    }
    // SAFETY: `index < count`.
    let Ok(len) = (unsafe { list.GetStringLength(index) }) else {
        return String::new();
    };
    let mut buf = vec![0u16; len as usize + 1];
    // SAFETY: `buf` has space for `len + 1` UTF-16 units.
    if unsafe { list.GetString(index, &mut buf) }.is_ok() {
        utf16_to_string(&buf)
    } else {
        String::new()
    }
}

pub fn list_system_faces(mut progress: Option<FaceListProgress<'_>>) -> Vec<SystemFace> {
    let mut out = Vec::new();
    // SAFETY: creates a shared DirectWrite factory.
    let Ok(factory): Result<IDWriteFactory, _> =
        (unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED) })
    else {
        return out;
    };
    let mut collection: Option<IDWriteFontCollection> = None;
    // SAFETY: `checkForUpdates = true` refreshes newly installed fonts from DirectWrite.
    if unsafe { factory.GetSystemFontCollection(&mut collection, true) }.is_err() {
        return out;
    }
    let Some(collection) = collection else {
        return out;
    };
    // SAFETY: `collection` is a valid IDWriteFontCollection.
    let family_count = unsafe { collection.GetFontFamilyCount() };
    let mut spelt: HashMap<Vec<u16>, String> = HashMap::new();
    let mut reported: i32 = -1;

    for f in 0..family_count {
        // SAFETY: `f < family_count`.
        let Ok(family) = (unsafe { collection.GetFontFamily(f) }) else {
            continue;
        };
        // SAFETY: `family` is valid.
        let font_count = unsafe { family.GetFontCount() };
        for i in 0..font_count {
            // SAFETY: `i < font_count`.
            let Ok(font) = (unsafe { family.GetFont(i) }) else {
                continue;
            };
            let mut families =
                get_info_strings(&font, DWRITE_INFORMATIONAL_STRING_WIN32_FAMILY_NAMES);
            let listed_family =
                get_localized_string(&font, DWRITE_INFORMATIONAL_STRING_WIN32_FAMILY_NAMES);
            for name in get_info_strings(&font, DWRITE_INFORMATIONAL_STRING_PREFERRED_FAMILY_NAMES)
            {
                if !families.contains(&name) {
                    families.push(name);
                }
            }
            let style = get_info_strings(&font, DWRITE_INFORMATIONAL_STRING_WIN32_SUBFAMILY_NAMES)
                .into_iter()
                .next()
                .unwrap_or_default();
            let postscript_name =
                get_info_strings(&font, DWRITE_INFORMATIONAL_STRING_POSTSCRIPT_NAME)
                    .into_iter()
                    .next()
                    .unwrap_or_default();
            // SAFETY: pure getters on valid IDWriteFont.
            let weight = unsafe { font.GetWeight() }.0;
            // SAFETY: pure getter on valid IDWriteFont.
            let width = width_percent(unsafe { font.GetStretch() });
            // SAFETY: pure getter on valid IDWriteFont.
            let italic = unsafe { font.GetStyle() } != DWRITE_FONT_STYLE_NORMAL;

            let mut index = 0i32;
            let mut path = String::new();
            // SAFETY: creates a font face for index and file path lookup.
            if let Ok(font_face) = unsafe { font.CreateFontFace() } {
                // SAFETY: pure getter on valid IDWriteFontFace.
                index = unsafe { font_face.GetIndex() } as i32;
                let mut file_count = 1u32;
                let mut file = [None];
                // SAFETY: `file` holds 1 slot matching `file_count`.
                if unsafe { font_face.GetFiles(&mut file_count, Some(file.as_mut_ptr())) }.is_ok()
                    && let Some(ff) = file[0].take()
                {
                    let mut key = std::ptr::null_mut();
                    let mut key_size = 0u32;
                    // SAFETY: `ff` is a valid IDWriteFontFile; `key` and `key_size` are valid out-pointers.
                    let has_key = unsafe { ff.GetReferenceKey(&mut key, &mut key_size) }.is_ok();
                    let loader = if has_key {
                        // SAFETY: `ff` is a valid IDWriteFontFile.
                        unsafe { ff.GetLoader() }.ok()
                    } else {
                        None
                    };
                    if let Some(loader) = loader
                        && let Ok(local) = loader.cast::<IDWriteLocalFontFileLoader>()
                    {
                        // SAFETY: `local` is a valid IDWriteLocalFontFileLoader and `key`/`key_size` came from `ff`.
                        if let Ok(len) = unsafe { local.GetFilePathLengthFromKey(key, key_size) } {
                            let mut path_buf = vec![0u16; len as usize + 1];
                            // SAFETY: `path_buf` has capacity `len + 1`.
                            if unsafe { local.GetFilePathFromKey(key, key_size, &mut path_buf) }
                                .is_ok()
                            {
                                path_buf.truncate(len as usize);
                                path = spelt
                                    .entry(path_buf.clone())
                                    .or_insert_with(|| on_disk_path(&path_buf))
                                    .clone();
                            }
                        }
                    }
                }
            }
            out.push(SystemFace {
                families,
                listed_family,
                style,
                postscript_name,
                path,
                index,
                weight,
                width,
                italic,
                ..SystemFace::default()
            });
        }

        let percent = (((f + 1) as usize) * 100)
            .checked_div(family_count as usize)
            .unwrap_or(100) as i32;
        if percent != reported
            && let Some(cb) = progress.as_deref_mut()
        {
            reported = percent;
            if !cb(spelt.len(), percent) {
                break;
            }
        }
    }
    out
}

pub fn fill_system_coverage(faces: &[SystemFace], characters: &[char], out: &mut [bool]) {
    let mut by_path: HashMap<&str, Vec<usize>> = HashMap::new();
    for (idx, face) in faces.iter().enumerate() {
        if face.external_file.is_empty() && !face.path.is_empty() {
            by_path.entry(face.path.as_str()).or_default().push(idx);
        }
    }
    for (path, indices) in by_path {
        let Some(bytes) = crate::read_bounded_font_file(Path::new(path)) else {
            continue;
        };
        for idx in indices {
            out[idx] = face_covers_all(&bytes, faces[idx].index.max(0) as u32, characters);
        }
    }
}

pub fn font_directories() -> Vec<String> {
    let mut out = Vec::new();
    if let Ok(windir) = std::env::var("WINDIR")
        && !windir.is_empty()
    {
        out.push(format!("{windir}\\Fonts\\"));
    }
    if let Ok(local) = std::env::var("LOCALAPPDATA")
        && !local.is_empty()
    {
        out.push(format!("{local}\\Microsoft\\Windows\\Fonts\\"));
    }
    out
}
