use hikari_document::{Command, CommandRefusal, DocumentSession, SubtitleDocument};
use hikari_lua_protocol::MacroInfoLine;
use hikari_settings::{Settings, SettingsStorage, ids};
use hikari_subtitle::SubtitleFormat;
use std::collections::BTreeSet;

pub const SCRIPT_RESOLUTION_STEP: &str = "Setting the script resolution";

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Resolution {
    pub width: i32,
    pub height: i32,
}

fn atoi_prefix(bytes: &[u8]) -> i32 {
    let text = String::from_utf8_lossy(bytes);
    let s = text.trim_start();
    let raw = s.as_bytes();
    if raw.is_empty() {
        return 0;
    }
    let (neg, start) = match raw[0] {
        b'-' => (true, 1),
        b'+' => (false, 1),
        _ => (false, 0),
    };
    let mut acc: i64 = 0;
    for &b in &raw[start..] {
        if !b.is_ascii_digit() {
            break;
        }
        acc = acc.saturating_mul(10).saturating_add(i64::from(b - b'0'));
    }
    if neg {
        (-acc).clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32
    } else {
        acc.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32
    }
}

pub fn written_script_resolution(document: &SubtitleDocument) -> Resolution {
    let read = |key: &[u8]| document.script_info(key).map_or(0, atoi_prefix);
    Resolution {
        width: read(b"PlayResX"),
        height: read(b"PlayResY"),
    }
}

pub fn written_staged_script_resolution(info: &[MacroInfoLine]) -> Resolution {
    let mut res = Resolution::default();
    for entry in info {
        if entry.key == "PlayResX" {
            res.width = atoi_prefix(entry.value.as_bytes());
        } else if entry.key == "PlayResY" {
            res.height = atoi_prefix(entry.value.as_bytes());
        }
    }
    res
}

pub fn lacks_script_resolution(written: Resolution) -> bool {
    written.width < 1 || written.height < 1
}

pub fn legacy_script_resolution(written: Resolution) -> Resolution {
    let (mut x, mut y) = (written.width, written.height);
    if x < 1 && y < 1 {
        return Resolution {
            width: 1280,
            height: 720,
        };
    }
    if x < 1 {
        x = (f64::from(y as f32) * (16.0 / 9.0)) as i32;
    } else if y < 1 {
        y = (f64::from(x as f32) * (9.0 / 16.0)) as i32;
    }
    Resolution {
        width: x,
        height: y,
    }
}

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
            ((i64::from(y) * 4 / 3) as i32).max(1)
        };
    } else if y < 1 {
        y = if x == 1280 {
            1024
        } else {
            ((i64::from(x) * 3 / 4) as i32).max(1)
        };
    }
    Resolution {
        width: x,
        height: y,
    }
}

pub fn script_resolution(document: &SubtitleDocument) -> Resolution {
    players_script_resolution(written_script_resolution(document))
}

pub fn suggested_script_resolution(written: Resolution, video: Option<Resolution>) -> Resolution {
    if let Some(v) = video
        && v.width > 0
        && v.height > 0
    {
        return v;
    }
    legacy_script_resolution(written)
}

/// Resolves a script's resolution without prompting when already written or when
/// `from_video` is enabled with a valid open video size.
pub fn auto_script_resolution(
    written: Resolution,
    video: Option<Resolution>,
    from_video: bool,
) -> Option<Resolution> {
    if !lacks_script_resolution(written) {
        return Some(written);
    }
    if from_video
        && let Some(v) = video
        && v.width > 0
        && v.height > 0
    {
        return Some(v);
    }
    None
}

/// Resolves a script's resolution using `automation.scriptResolutionFromVideo` from `settings`.
pub fn auto_script_resolution_from_settings<S: SettingsStorage>(
    written: Resolution,
    video: Option<Resolution>,
    settings: &Settings<S>,
) -> Option<Resolution> {
    auto_script_resolution(
        written,
        video,
        settings.boolean(ids::AUTOMATION_SCRIPT_RESOLUTION_FROM_VIDEO),
    )
}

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

pub fn layout_staged_resolution(
    info: &[MacroInfoLine],
    has_dialogue: bool,
    video: Option<Resolution>,
) -> Resolution {
    let written = written_staged_script_resolution(info);
    if !lacks_script_resolution(written) {
        return written;
    }
    if has_dialogue {
        players_script_resolution(written)
    } else {
        suggested_script_resolution(written, video)
    }
}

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

pub fn set_staged_script_info(info: &mut Vec<MacroInfoLine>, key: &str, value: String) {
    for entry in info.iter_mut().rev() {
        if entry.key == key {
            entry.value = value;
            return;
        }
    }
    info.push(MacroInfoLine {
        key: key.to_owned(),
        value,
    });
}

pub fn set_staged_script_resolution(info: &mut Vec<MacroInfoLine>, resolution: Resolution) {
    set_staged_script_info(info, "PlayResX", resolution.width.to_string());
    set_staged_script_info(info, "PlayResY", resolution.height.to_string());
}

pub fn set_script_resolution(
    session: &mut DocumentSession,
    resolution: Resolution,
) -> Result<(), CommandRefusal> {
    if session.document().parts().format != SubtitleFormat::Ass
        || resolution.width < 1
        || resolution.height < 1
    {
        return Err(CommandRefusal::Invalid);
    }
    let x = resolution.width.to_string().into_bytes();
    let y = resolution.height.to_string().into_bytes();
    if session.document().script_info(b"PlayResX") == Some(x.as_slice())
        && session.document().script_info(b"PlayResY") == Some(y.as_slice())
    {
        return Ok(());
    }
    let expected_revision = session.revision();
    session.run(Command::new(
        SCRIPT_RESOLUTION_STEP.as_bytes(),
        expected_revision,
        BTreeSet::new(),
        true,
        move |doc| doc.set_script_info(b"PlayResX", x) && doc.set_script_info(b"PlayResY", y),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use hikari_settings::MemoryStorage;

    #[test]
    fn auto_script_resolution_reads_setting_and_respects_written_and_video_bounds() {
        let mut settings = Settings::new(MemoryStorage::default());
        let hd = Resolution {
            width: 1920,
            height: 1080,
        };
        let written = Resolution {
            width: 1280,
            height: 720,
        };

        assert_eq!(
            auto_script_resolution_from_settings(written, Some(hd), &settings),
            Some(written)
        );
        assert_eq!(
            auto_script_resolution_from_settings(Resolution::default(), Some(hd), &settings),
            None
        );

        settings
            .set(ids::AUTOMATION_SCRIPT_RESOLUTION_FROM_VIDEO, true)
            .unwrap();
        assert_eq!(
            auto_script_resolution_from_settings(Resolution::default(), Some(hd), &settings),
            Some(hd)
        );
        assert_eq!(
            auto_script_resolution_from_settings(Resolution::default(), None, &settings),
            None
        );
        assert_eq!(
            auto_script_resolution_from_settings(
                Resolution::default(),
                Some(Resolution {
                    width: 0,
                    height: 1080,
                }),
                &settings,
            ),
            None
        );
    }
}
