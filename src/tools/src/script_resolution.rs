use hikari_document::SubtitleDocument;
use hikari_subtitle::SubtitleFormat;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Resolution {
    pub width: i32,
    pub height: i32,
}

pub(crate) fn atoi_bytes(bytes: &[u8]) -> i32 {
    let mut i = 0;
    while i < bytes.len() && matches!(bytes[i], b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c) {
        i += 1;
    }
    let mut neg = false;
    if i < bytes.len() && (bytes[i] == b'-' || bytes[i] == b'+') {
        neg = bytes[i] == b'-';
        i += 1;
    }
    let mut acc: i64 = 0;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        acc = acc
            .saturating_mul(10)
            .saturating_add((bytes[i] - b'0') as i64);
        i += 1;
    }
    if neg {
        (-acc).clamp(i32::MIN as i64, i32::MAX as i64) as i32
    } else {
        acc.clamp(i32::MIN as i64, i32::MAX as i64) as i32
    }
}

/// `atoi` of each key's last entry, 0 when missing.
pub fn written_script_resolution(document: &SubtitleDocument) -> Resolution {
    let read = |key: &[u8]| document.script_info(key).map(atoi_bytes).unwrap_or(0);
    Resolution {
        width: read(b"PlayResX"),
        height: read(b"PlayResY"),
    }
}

/// True when either axis is below 1.
pub const fn lacks_script_resolution(written: Resolution) -> bool {
    written.width < 1 || written.height < 1
}

/// 1280x720 when both are missing, a 16:9 partner when one is.
pub fn legacy_script_resolution(written: Resolution) -> Resolution {
    let (mut x, mut y) = (written.width, written.height);
    if x < 1 && y < 1 {
        return Resolution {
            width: 1280,
            height: 720,
        };
    }
    if x < 1 {
        x = ((y as f32 as f64) * (16.0 / 9.0)) as i32;
    } else if y < 1 {
        y = ((x as f32 as f64) * (9.0 / 16.0)) as i32;
    }
    Resolution {
        width: x,
        height: y,
    }
}

/// What libass and VSFilter render at: 384x288 when both are missing, a 4:3 partner when one is (1280 and 1024 pair up).
pub fn players_script_resolution(written: Resolution) -> Resolution {
    let (mut x, mut y) = (written.width, written.height);
    if x < 1 && y < 1 {
        return Resolution {
            width: 384,
            height: 288,
        };
    }
    if x < 1 {
        x = if y == 1024 {
            1280
        } else {
            ((y as i64 * 4 / 3) as i32).max(1)
        };
    } else if y < 1 {
        y = if x == 1280 {
            1024
        } else {
            ((x as i64 * 3 / 4) as i32).max(1)
        };
    }
    Resolution {
        width: x,
        height: y,
    }
}

/// The video's size for both keys when positive, else [`legacy_script_resolution`].
pub fn suggested_script_resolution(written: Resolution, video: Option<Resolution>) -> Resolution {
    if let Some(v) = video
        && v.width > 0
        && v.height > 0
    {
        return v;
    }
    legacy_script_resolution(written)
}

/// The size generated lines are laid out at: written keys, players' default when dialogue exists, else the suggestion.
pub fn layout_resolution(document: &SubtitleDocument, video: Option<Resolution>) -> Resolution {
    let has_dialogue = document.lines().any(|line| !line.comment);
    let written = written_script_resolution(document);
    if !lacks_script_resolution(written) {
        return written;
    }
    if has_dialogue {
        players_script_resolution(written)
    } else {
        suggested_script_resolution(written, video)
    }
}

/// Writes both keys only when one is missing. Returns false for non-ASS documents or when nothing was written.
pub fn stamp_script_resolution(document: &mut SubtitleDocument, resolution: Resolution) -> bool {
    if document.parts().format != SubtitleFormat::Ass
        || resolution.width < 1
        || resolution.height < 1
        || !lacks_script_resolution(written_script_resolution(document))
    {
        return false;
    }
    document.set_script_info(b"PlayResX", resolution.width.to_string().into_bytes())
        && document.set_script_info(b"PlayResY", resolution.height.to_string().into_bytes())
}
