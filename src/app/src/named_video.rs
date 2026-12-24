//! What a `.hss` that isn't open takes from the video that its header names.

use std::path::{Path, PathBuf, absolute};
use std::sync::Arc;

use gpui::App;
use hikari_document::SubtitleDocument;
use hikari_fonts::{FontAttachment, fonts_of_video};
use hikari_hss_generate::Stop;
use hikari_motion_data::FrameTimes;
use hikari_seams::Timecodes;
use hikari_video::frame::{VideoDecodeError, VideoDecoder, VideoDecoderFactory};
use hikari_video::sources::{DummyVideoDecoder, is_dummy_video};
use hikari_workspace::{MediaReference, resolve_media_associations};

use crate::api_host::ApiVideoDecoders;
use crate::media_commands::timecodes_of_file;

const MAX_FRAMES: i64 = 4_000_000;

#[derive(Clone)]
pub(crate) struct VideoReader(Arc<dyn VideoDecoderFactory>);

pub(crate) struct ReadVideo {
    pub frame_times: Option<FrameTimes>,
    pub size: Option<(u32, u32)>,
}

pub(crate) struct NamedVideo {
    /// As it is written in the file.
    pub name: String,
    place: Option<PathBuf>,
    timecodes: Option<PathBuf>,
}

pub(crate) fn frame_times_of(codes: &Timecodes) -> Option<FrameTimes> {
    let frames = 0..codes.frame_count().min(MAX_FRAMES);
    let starts: Option<Vec<i64>> = frames.map(|frame| codes.ms_at_frame(frame)).collect();
    FrameTimes::from_frame_starts(starts?)
}

impl NamedVideo {
    /// `file` is the place of `document`. A full path isn't followed: a `.hss` holds relative ones.
    pub(crate) fn of(document: &SubtitleDocument, file: &Path) -> Option<Self> {
        let is_file = |path: &str| Path::new(path).is_file();
        let file = absolute(file).unwrap_or_else(|_| file.to_path_buf());
        let file = file.to_string_lossy();
        let media = resolve_media_associations(document, &file, is_file, cfg!(windows));
        let place = |media: &MediaReference| {
            let is_relative = !media.authored.starts_with(['/', '\\'])
                && !Path::new(&media.authored).has_root()
                && media.authored.get(1..2) != Some(":");
            let is_followed = is_relative || is_dummy_video(&media.authored);
            let resolved = media.resolved.as_ref().filter(|_| is_followed);
            resolved.map(PathBuf::from)
        };
        let video = media.video?;
        Some(Self {
            place: place(&video),
            timecodes: media.timecodes.as_ref().and_then(place),
            name: video.authored,
        })
    }

    /// The fonts attached to the video. `None` when it can't be read.
    pub(crate) fn fonts(&self) -> Option<Vec<FontAttachment>> {
        fonts_of_video(self.place.as_deref()?)
    }

    pub(crate) fn read(&self, reader: &VideoReader, stop: &Stop) -> Option<ReadVideo> {
        reader.read(self.place.as_deref()?, self.timecodes.as_deref(), stop)
    }
}

impl VideoReader {
    pub(crate) fn of(cx: &App) -> Option<Self> {
        let videos = cx.try_global::<ApiVideoDecoders>()?;
        Some(Self(Arc::clone(&videos.0)))
    }

    /// `timecodes` is a file that replaces the video's own times.
    pub(crate) fn read(
        &self,
        video: &Path,
        timecodes: Option<&Path>,
        stop: &Stop,
    ) -> Option<ReadVideo> {
        let decoder = self.open(video, stop).ok()?;
        let meta = decoder.metadata();
        let replaced = timecodes.and_then(|file| timecodes_of_file(file, meta.frame_count));
        let codes = replaced.as_ref().unwrap_or_else(|| decoder.timecodes());
        Some(ReadVideo {
            frame_times: frame_times_of(codes),
            size: meta.width.try_into().ok().zip(meta.height.try_into().ok()),
        })
    }

    fn open(&self, video: &Path, stop: &Stop) -> Result<Box<dyn VideoDecoder>, VideoDecodeError> {
        let name = video.to_string_lossy();
        if is_dummy_video(&name) {
            return Ok(Box::new(DummyVideoDecoder::from_spec(&name)?));
        }
        self.0
            .open_with_progress(video, &mut |_, _| !stop.is_stopped())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mux::open_saved_hss;

    #[test]
    fn a_file_named_without_its_folder_finds_the_video_beside_it() {
        let file = Path::new("ep.hss");
        let source = b"HikariSub Source 1\nvideo: Cargo.toml\n";
        let named = NamedVideo::of(&open_saved_hss(source, file), file).unwrap();
        assert_eq!(named.place, Some(absolute("Cargo.toml").unwrap()));
    }
}
