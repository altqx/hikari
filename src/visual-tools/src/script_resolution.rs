use hikari_document::SubtitleDocument;
use hikari_subtitle::{Document, LinePayload, SubtitleFormat};

use crate::format::atoi_bytes;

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
