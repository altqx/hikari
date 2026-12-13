use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

/// Switch passed when relaunching solely to apply a staged update without opening a main window.
pub const APPLY_UPDATE_SWITCH: &str = "--hikari-apply-update";

/// Theme polarity stored alongside splash-screen colours in `startup-look.txt`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThemeType {
    Light,
    Dark,
    HighContrastLight,
    HighContrastDark,
}

impl ThemeType {
    /// Returns the wire identifier written to `startup-look.txt`.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Light => "light",
            Self::Dark => "dark",
            Self::HighContrastLight => "highContrastLight",
            Self::HighContrastDark => "highContrastDark",
        }
    }

    /// Parses a wire theme-type token from `startup-look.txt`.
    pub fn parse(token: &str) -> Option<Self> {
        match token {
            "light" => Some(Self::Light),
            "dark" => Some(Self::Dark),
            "highContrastLight" => Some(Self::HighContrastLight),
            "highContrastDark" => Some(Self::HighContrastDark),
            _ => None,
        }
    }
}

/// Splash artwork polarity chosen for a startup [`Look`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArtVariant {
    Dark,
    Light,
}

/// Three 24-bit RGB colours plus an optional theme type describing the launcher splash look.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Look {
    pub background: u32,
    pub text: u32,
    pub muted: u32,
    pub theme_type: Option<ThemeType>,
}

/// Default first-start look matching the built-in dark theme.
pub const DARK_LOOK: Look = Look {
    background: 0x181B20,
    text: 0xE4E7EB,
    muted: 0xA0A8B2,
    theme_type: Some(ThemeType::Dark),
};

/// Default first-start look matching the built-in light theme.
pub const LIGHT_LOOK: Look = Look {
    background: 0xEEF0F3,
    text: 0x1E2329,
    muted: 0x56616C,
    theme_type: Some(ThemeType::Light),
};

/// Default look matching the built-in high-contrast dark theme.
pub const HIGH_CONTRAST_DARK_LOOK: Look = Look {
    background: 0x000000,
    text: 0xFFFFFF,
    muted: 0xEEEEEE,
    theme_type: Some(ThemeType::HighContrastDark),
};

/// Default look matching the built-in high-contrast light theme.
pub const HIGH_CONTRAST_LIGHT_LOOK: Look = Look {
    background: 0xFFFFFF,
    text: 0x000000,
    muted: 0x1A1A1A,
    theme_type: Some(ThemeType::HighContrastLight),
};

/// Serializes three 24-bit RGB colours and `theme_type` into the `startup-look.txt` format.
pub fn format_startup_look(
    background: u32,
    text: u32,
    muted: u32,
    theme_type: ThemeType,
) -> String {
    format!(
        "#{:06x} #{:06x} #{:06x} {}\n",
        background & 0x00FF_FFFF,
        text & 0x00FF_FFFF,
        muted & 0x00FF_FFFF,
        theme_type.as_str()
    )
}

/// Parses `"#RRGGBB #RRGGBB #RRGGBB [themeType]"` from `startup-look.txt`, rejecting malformed hex.
pub fn parse_look(text: &str) -> Option<Look> {
    let bytes = text.as_bytes();
    let mut at = 0usize;
    let is_space = |b: u8| matches!(b, b' ' | b'\t' | b'\r' | b'\n');
    let mut colours = [0u32; 3];
    for slot in &mut colours {
        while at < bytes.len() && is_space(bytes[at]) {
            at += 1;
        }
        if bytes.len().saturating_sub(at) < 7 || bytes[at] != b'#' {
            return None;
        }
        let mut colour = 0u32;
        for &c in &bytes[at + 1..at + 7] {
            let digit = match c {
                b'0'..=b'9' => u32::from(c - b'0'),
                b'a'..=b'f' => u32::from(c - b'a' + 10),
                b'A'..=b'F' => u32::from(c - b'A' + 10),
                _ => return None,
            };
            colour = (colour << 4) | digit;
        }
        *slot = colour;
        at += 7;
    }
    while at < bytes.len() && is_space(bytes[at]) {
        at += 1;
    }
    let mut end = at;
    while end < bytes.len() && !is_space(bytes[end]) {
        end += 1;
    }
    let token = text.get(at..end).unwrap_or("");
    Some(Look {
        background: colours[0],
        text: colours[1],
        muted: colours[2],
        theme_type: ThemeType::parse(token),
    })
}

/// Computes WCAG relative luminance of a 24-bit sRGB `0xRRGGBB` value.
pub fn relative_luminance(rgb: u32) -> f64 {
    let channel = |byte: u32| {
        let s = f64::from(byte & 0xFF) / 255.0;
        if s <= 0.04045 {
            s / 12.92
        } else {
            ((s + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * channel(rgb >> 16) + 0.7152 * channel(rgb >> 8) + 0.0722 * channel(rgb)
}

/// Selects splash artwork polarity from `look.theme_type`, falling back to background luminance.
pub fn art_for(look: &Look) -> Option<ArtVariant> {
    if let Some(theme_type) = look.theme_type {
        return match theme_type {
            ThemeType::Dark => Some(ArtVariant::Dark),
            ThemeType::Light => Some(ArtVariant::Light),
            ThemeType::HighContrastLight | ThemeType::HighContrastDark => None,
        };
    }
    if relative_luminance(look.background) < 0.179 {
        Some(ArtVariant::Dark)
    } else {
        Some(ArtVariant::Light)
    }
}

/// Returns `true` when `arguments` represent a GUI launch that shows a main window and splash.
pub fn starts_window<S: AsRef<str>>(arguments: &[S]) -> bool {
    if let Some(first) = arguments.first()
        && first.as_ref() == APPLY_UPDATE_SWITCH
    {
        return false;
    }
    for argument in arguments {
        let arg = argument.as_ref();
        if arg == "--version"
            || arg == "--export-docs"
            || arg.starts_with("--export-docs=")
            || arg == "--test-plugin"
        {
            return false;
        }
    }
    true
}

fn replace_file(tmp: &Path, target: &Path) -> io::Result<()> {
    match fs::rename(tmp, target) {
        Ok(()) => Ok(()),
        #[cfg(windows)]
        Err(_) if target.exists() => {
            let _ = fs::remove_file(target);
            fs::rename(tmp, target)
        }
        Err(err) => Err(err),
    }
}

/// Atomically updates `path` with `content` only when its existing bytes differ.
pub fn write_startup_look_if_changed(path: &Path, content: &str) -> io::Result<bool> {
    if let Ok(existing) = fs::read_to_string(path)
        && existing == content
    {
        return Ok(false);
    }
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }
    let mut tmp_os = path.as_os_str().to_os_string();
    tmp_os.push(format!(".tmp.{}", std::process::id()));
    let tmp = PathBuf::from(tmp_os);

    let write_result = (|| -> io::Result<()> {
        let mut file = fs::File::create(&tmp)?;
        file.write_all(content.as_bytes())?;
        file.sync_all()
    })();
    if let Err(err) = write_result {
        let _ = fs::remove_file(&tmp);
        return Err(err);
    }
    if let Err(err) = replace_file(&tmp, path) {
        let _ = fs::remove_file(&tmp);
        return Err(err);
    }
    Ok(true)
}
