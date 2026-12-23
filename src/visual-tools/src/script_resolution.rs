use hikari_document::{Command, CommandRefusal, DocumentSession, SubtitleDocument};
use hikari_subtitle::{Document, LinePayload, SubtitleFormat};
use std::collections::BTreeSet;

use crate::format::atoi_bytes;

pub const SCRIPT_RESOLUTION_STEP: &[u8] = b"Setting the script resolution";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Resolution {
    pub width: i32,
    pub height: i32,
}

impl Resolution {
    pub const fn new(width: i32, height: i32) -> Self {
        Self { width, height }
    }
}

pub fn written_script_resolution<L: LinePayload>(document: &Document<L>) -> Resolution {
    let read = |key: &[u8]| document.script_info(key).map(atoi_bytes).unwrap_or(0);
    Resolution {
        width: read(b"PlayResX"),
        height: read(b"PlayResY"),
    }
}

pub const fn lacks_script_resolution(written: Resolution) -> bool {
    written.width < 1 || written.height < 1
}

pub fn legacy_script_resolution(written: Resolution) -> Resolution {
    let mut x = written.width;
    let mut y = written.height;
    if x < 1 && y < 1 {
        return Resolution::new(1280, 720);
    }
    if x < 1 {
        x = ((y as f32) as f64 * (16.0 / 9.0)) as i32;
    } else if y < 1 {
        y = ((x as f32) as f64 * (9.0 / 16.0)) as i32;
    }
    Resolution::new(x, y)
}

pub fn players_script_resolution(written: Resolution) -> Resolution {
    let mut x = written.width;
    let mut y = written.height;
    if x < 1 && y < 1 {
        return Resolution::new(384, 288);
    }
    if x < 1 {
        x = if y == 1024 {
            1280
        } else {
            (i64::from(y) * 4 / 3).max(1) as i32
        };
    } else if y < 1 {
        y = if x == 1280 {
            1024
        } else {
            (i64::from(x) * 3 / 4).max(1) as i32
        };
    }
    Resolution::new(x, y)
}

pub fn script_resolution<L: LinePayload>(document: &Document<L>) -> Resolution {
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

pub fn layout_resolution<L: LinePayload>(
    document: &Document<L>,
    video: Option<Resolution>,
) -> Resolution {
    let dialogue = document.lines().any(|l| !l.view().comment);
    let written = written_script_resolution(document);
    if !lacks_script_resolution(written) {
        return written;
    }
    if dialogue {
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
    let rx = resolution.width.to_string().into_bytes();
    let ry = resolution.height.to_string().into_bytes();
    document.set_script_info(b"PlayResX", rx) && document.set_script_info(b"PlayResY", ry)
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
    let rx = resolution.width.to_string().into_bytes();
    let ry = resolution.height.to_string().into_bytes();
    if session.document().script_info(b"PlayResX") == Some(rx.as_slice())
        && session.document().script_info(b"PlayResY") == Some(ry.as_slice())
    {
        return Ok(());
    }
    let rev = session.revision();
    session.run(Command::new(
        SCRIPT_RESOLUTION_STEP,
        rev,
        BTreeSet::new(),
        false,
        move |doc| doc.set_script_info(b"PlayResX", rx) && doc.set_script_info(b"PlayResY", ry),
    ))
}
