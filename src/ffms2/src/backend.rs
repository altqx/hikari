//! `MediaBackend` over FFMS2: the owner types of `media`, as the helper's seam asks for them.

use crate::media::{self, MediaError};
use hikari_media_helper::backend::{
    self as seam, AudioProperties, CannotOpen, SubtitlePacket, Text, TrackText,
};

pub struct Ffms2;

fn text(error: MediaError) -> Text {
    Text(error.0)
}

impl seam::MediaBackend for Ffms2 {
    type Indexer = media::Indexer;
    type Index = media::Index;
    type Audio = media::AudioSource;

    fn indexer(&self, path: &[u8]) -> Result<media::Indexer, Text> {
        media::Indexer::open(path).map_err(text)
    }

    fn read_index(&self, path: &[u8]) -> Result<media::Index, Text> {
        media::Index::read(path).map_err(text)
    }

    fn audio(
        &self,
        path: &[u8],
        track: i32,
        index: &media::Index,
    ) -> Result<media::AudioSource, Text> {
        media::AudioSource::open(path, track, index, media::Delay::FirstVideoTrack).map_err(text)
    }

    fn subtitles(
        &self,
        path: &[u8],
        track: i32,
        each: &mut dyn FnMut(&SubtitlePacket<'_>) -> bool,
    ) -> Result<(), CannotOpen> {
        media::subtitles(path, track, |packet| {
            each(&SubtitlePacket {
                start_ms: packet.start_ms,
                duration_ms: packet.duration_ms,
                total_ms: packet.total_ms,
                line: packet.line,
            })
        })
        .map_err(|media::CannotOpen| CannotOpen)
    }
}

impl seam::Indexer for media::Indexer {
    type Index = media::Index;

    fn track_count(&self) -> i32 {
        media::Indexer::track_count(self)
    }

    fn track_type(&self, track: i32) -> i32 {
        media::Indexer::track_type(self, track)
    }

    fn text(&self, track: i32, which: TrackText) -> Option<Vec<u8>> {
        let which = match which {
            TrackText::Name => media::TrackText::Name,
            TrackText::Language => media::TrackText::Language,
            TrackText::Codec => media::TrackText::Codec,
            TrackText::SubtitleFormat => media::TrackText::SubtitleFormat,
            TrackText::SubtitleExtradata => media::TrackText::SubtitleExtradata,
        };
        media::Indexer::text(self, track, which)
    }

    fn index_audio(&mut self, track: i32) {
        media::Indexer::index_audio(self, Some(track));
    }

    fn index(
        self,
        ignore_errors: bool,
        progress: &mut dyn FnMut(i64, i64) -> bool,
    ) -> Result<media::Index, Text> {
        media::Indexer::index(self, ignore_errors, progress).map_err(text)
    }
}

impl seam::Index for media::Index {
    fn belongs_to(&self, source: &[u8]) -> Result<(), Text> {
        media::Index::belongs_to(self, source).map_err(text)
    }

    fn write(&self, path: &[u8]) -> Result<(), Text> {
        media::Index::write(self, path).map_err(text)
    }
}

impl seam::Audio for media::AudioSource {
    fn properties(&self) -> AudioProperties {
        let p = media::AudioSource::properties(self);
        AudioProperties {
            samples: p.sample_count,
            sample_rate: p.sample_rate,
            channels: p.channels,
        }
    }

    fn output_display(&mut self) -> Result<i64, Text> {
        media::AudioSource::output_display(self).map_err(text)
    }

    fn read(&mut self, out: &mut [u8], start: i64, count: i64) -> Result<(), Text> {
        media::AudioSource::read(self, out, start, count).map_err(text)
    }
}
