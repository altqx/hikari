use crate::backend::{Audio, Indexer, MediaBackend, SubtitlePacket, Text, TrackText, track};
use crate::index_file;
use hikari_helper_endpoint::{Handler, Request as Incoming, Responder};
use hikari_helper_framing::Outcome;
use hikari_media_protocol::replies::{self, AudioOpened, Packets, ProbedTrack, Stage};
use hikari_media_protocol::{Command, EOF, NOT_OPEN, Request, RequestError};

const FFMS_FMT_S16: i32 = 1;

struct Source<B: MediaBackend> {
    display: Option<B::Audio>,
    display_samples: i64,
    display_channels: i32,
    block: Vec<u8>,
}

impl<B: MediaBackend> Default for Source<B> {
    fn default() -> Self {
        Source {
            display: None,
            display_samples: 0,
            display_channels: 0,
            block: Vec::new(),
        }
    }
}

pub struct MediaHelper<B: MediaBackend> {
    backend: B,
    source: Source<B>,
    probed: Option<(Vec<u8>, B::Indexer)>,
}

impl<B: MediaBackend> MediaHelper<B> {
    pub fn new(backend: B) -> Self {
        MediaHelper {
            backend,
            source: Source::default(),
            probed: None,
        }
    }
}

fn staged(r: &mut Responder<'_>, outcome: Outcome, stage: Stage, text: &[u8]) {
    r.finish(outcome, &replies::staged(stage, text));
}

/// FFMS2 reports every packet, so only permille changes are sent; a cancel is checked every packet.
fn indexing_progress<'r>(r: &'r mut Responder<'_>) -> impl FnMut(i64, i64) -> bool + 'r {
    let mut sent = -2;
    move |done, total| {
        let permille = if total <= 0 {
            -1
        } else if done <= 0 {
            0
        } else if done >= total {
            1000
        } else {
            done * 1000 / total
        };
        if permille != sent {
            sent = permille;
            r.progress(&replies::indexing(done, total));
        }
        !r.cancelled()
    }
}

fn ensure_index<B: MediaBackend>(
    backend: &B,
    probed: Option<B::Indexer>,
    path: &[u8],
    audio_track: i32,
    index_file: &[u8],
    handoff_file: &[u8],
    r: &mut Responder<'_>,
) {
    let mut indexer = match probed.map_or_else(|| backend.indexer(path), Ok) {
        Ok(indexer) => indexer,
        Err(Text(text)) => return staged(r, Outcome::InvalidInput, Stage::Indexer, &text),
    };
    if index_file::read(backend, path, index_file).is_some() {
        return r.finish(Outcome::Ok, &[]);
    }
    if (0..indexer.track_count()).contains(&audio_track)
        && indexer.track_type(audio_track) == track::AUDIO
    {
        indexer.index_audio(audio_track);
    }
    let indexed = indexer.index(false, &mut indexing_progress(r));
    let index = match indexed {
        Ok(index) => index,
        Err(Text(text)) => return staged(r, ended_by(r), Stage::Indexing, &text),
    };
    if !index_file::write(&index, index_file) && !index_file.is_empty() {
        index_file::hand_off(&index, handoff_file);
    }
    r.finish(Outcome::Ok, &[]);
}

fn ended_by(r: &Responder<'_>) -> Outcome {
    if r.cancelled() {
        Outcome::Cancelled
    } else {
        Outcome::Failed
    }
}

impl<B: MediaBackend> Handler for MediaHelper<B> {
    fn request(&mut self, request: &Incoming<'_>, r: &mut Responder<'_>) {
        match Request::decode(request.payload) {
            Err(RequestError::UnknownCommand(_)) => {
                r.finish(Outcome::Unsupported, b"unknown command")
            }
            Err(RequestError::Malformed(command)) => malformed(command, r),
            Ok(request) => self.answer(request, r),
        }
    }
}

fn malformed(command: Command, r: &mut Responder<'_>) {
    use Command as C;
    match command {
        C::OpenDisplayAudio => staged(r, Outcome::InvalidInput, Stage::Host, b"malformed open"),
        C::Probe => staged(r, Outcome::InvalidInput, Stage::Host, b"malformed probe"),
        C::Index => staged(r, Outcome::InvalidInput, Stage::Host, b"malformed index"),
        C::DisplayRead => staged(r, Outcome::InvalidInput, Stage::Host, NOT_OPEN),
        C::SubtitleTracks => r.finish(Outcome::InvalidInput, b"malformed SubtitleTracks"),
        C::Subtitles => r.finish(Outcome::InvalidInput, b"malformed Subtitles"),
        C::Close => r.finish(Outcome::InvalidInput, NOT_OPEN),
    }
}

impl<B: MediaBackend> MediaHelper<B> {
    fn answer(&mut self, request: Request<'_>, r: &mut Responder<'_>) {
        let probed = self.probed.take();
        match request {
            Request::OpenDisplayAudio {
                path,
                track,
                index_file,
            } => self.open_display_audio(path, track, index_file, r),
            Request::DisplayRead {
                start,
                frames,
                decode,
                fresh,
            } => self.display_read(start, frames, decode, fresh, r),
            Request::Probe { path } => self.probe(path, r),
            Request::Index {
                path,
                audio_track,
                index_file,
                handoff_file,
            } => {
                let probed = probed.filter(|(probed, _)| probed == path);
                let probed = probed.map(|(_, indexer)| indexer);
                ensure_index(
                    &self.backend,
                    probed,
                    path,
                    audio_track,
                    index_file,
                    handoff_file,
                    r,
                );
            }
            Request::SubtitleTracks { path } => self.subtitle_tracks(path, r),
            Request::Subtitles { path, track } => self.subtitles(path, track, r),
            Request::Close => {
                self.source = Source::default();
                r.finish(Outcome::Ok, &[]);
            }
        }
    }

    fn open_display_audio(
        &mut self,
        path: &[u8],
        audio_track: i32,
        index_file: &[u8],
        r: &mut Responder<'_>,
    ) {
        self.source = Source::default();
        let backend = &self.backend;
        let mut indexer = match backend.indexer(path) {
            Ok(indexer) => indexer,
            Err(Text(text)) => return staged(r, Outcome::InvalidInput, Stage::Indexer, &text),
        };
        if !(0..indexer.track_count()).contains(&audio_track)
            || indexer.track_type(audio_track) != track::AUDIO
        {
            drop(indexer);
            return staged(r, Outcome::Unsupported, Stage::Host, b"no audio track");
        }
        let saved = index_file::read(backend, path, index_file);
        let new_index = saved.is_none();
        let index = match saved {
            Some(index) => {
                drop(indexer);
                index
            }
            None => {
                indexer.index_audio(audio_track);
                let indexed = indexer.index(true, &mut indexing_progress(r));
                let index = match indexed {
                    Ok(index) => index,
                    Err(Text(text)) => return staged(r, ended_by(r), Stage::Indexing, &text),
                };
                index_file::write(&index, index_file);
                index
            }
        };
        let mut audio = match backend.audio(path, audio_track, &index) {
            Ok(audio) => audio,
            Err(Text(text)) => return staged(r, Outcome::Unsupported, Stage::Source, &text),
        };
        let stereo = audio.properties().channels > 1;
        let layout = match audio.output_display() {
            Ok(layout) => layout,
            Err(Text(text)) => return staged(r, Outcome::Unsupported, Stage::Convert, &text),
        };
        let properties = audio.properties();
        self.source.display_channels = if stereo { 2 } else { 1 };
        self.source.display_samples = properties.samples;
        self.source.display = Some(audio);
        let opened = AudioOpened {
            track: audio_track,
            sample_format: FFMS_FMT_S16,
            sample_rate: properties.sample_rate,
            bits_per_sample: 16,
            channels: self.source.display_channels,
            channel_layout: layout,
            samples: properties.samples,
            origin_us: 0,
        };
        r.finish(Outcome::Ok, &opened.encode_display(new_index));
    }

    fn display_read(
        &mut self,
        start: i64,
        frames: i64,
        decode: i64,
        fresh: bool,
        r: &mut Responder<'_>,
    ) {
        let source = &mut self.source;
        let Some(display) = source
            .display
            .as_mut()
            .filter(|_| frames >= 0 && (0..=frames).contains(&decode))
        else {
            return staged(r, Outcome::InvalidInput, Stage::Host, NOT_OPEN);
        };
        if decode > 0 && (start < 0 || start >= source.display_samples) {
            return staged(r, Outcome::InvalidInput, Stage::Host, EOF);
        }
        let bytes = frames as usize * 2 * source.display_channels as usize;
        let mut new_block = Vec::new();
        let buffer = if fresh {
            &mut new_block
        } else {
            &mut source.block
        };
        if buffer.len() < bytes {
            buffer.resize(bytes, 0);
        }
        // MUST KILL: zeroes samples [decode, frames), not frames, so stereo clears only half
        for sample in decode as usize..frames as usize {
            buffer[sample * 2..sample * 2 + 2].fill(0);
        }
        if decode > 0
            && let Err(Text(text)) = display.read(buffer, start, decode)
        {
            return r.finish(
                Outcome::Failed,
                &replies::display_read_failed(&text, &buffer[..bytes]),
            );
        }
        r.finish(
            Outcome::Ok,
            &replies::samples(start, frames, &buffer[..bytes]),
        );
    }

    fn probe(&mut self, path: &[u8], r: &mut Responder<'_>) {
        let indexer = match self.backend.indexer(path) {
            Ok(indexer) => indexer,
            Err(Text(text)) => return staged(r, Outcome::InvalidInput, Stage::Indexer, &text),
        };
        let mut has_video = false;
        let mut texts = Vec::new();
        for track_number in 0..indexer.track_count() {
            let kind = indexer.track_type(track_number);
            has_video |= kind == track::VIDEO;
            if kind == track::AUDIO {
                texts.push((
                    track_number,
                    indexer.text(track_number, TrackText::Name),
                    indexer.text(track_number, TrackText::Language),
                    indexer
                        .text(track_number, TrackText::Codec)
                        .unwrap_or_default(),
                ));
            }
        }
        let may_ask_for_a_track = texts.len() > 1;
        if !may_ask_for_a_track {
            self.probed = Some((path.to_vec(), indexer));
        }
        let tracks: Vec<ProbedTrack<'_>> = texts
            .iter()
            .map(|(track, name, language, codec)| ProbedTrack {
                track: *track,
                name: name.as_deref(),
                language: language.as_deref(),
                codec,
            })
            .collect();
        r.finish(Outcome::Ok, &replies::probed(has_video, &tracks));
    }

    fn indexer(&self, path: &[u8], r: &mut Responder<'_>) -> Option<B::Indexer> {
        self.backend
            .indexer(path)
            .map_err(|Text(text)| r.finish(Outcome::Failed, &text))
            .ok()
    }

    fn subtitle_tracks(&self, path: &[u8], r: &mut Responder<'_>) {
        if path.is_empty() {
            return r.finish(Outcome::InvalidInput, b"malformed SubtitleTracks");
        }
        let Some(indexer) = self.indexer(path, r) else {
            return;
        };
        let texts: Vec<(i32, [Vec<u8>; 3])> = (0..indexer.track_count())
            .filter(|t| indexer.track_type(*t) == track::SUBTITLE)
            .map(|t| {
                let text = |which| indexer.text(t, which).unwrap_or_default();
                (
                    t,
                    [
                        text(TrackText::Name),
                        text(TrackText::Language),
                        text(TrackText::SubtitleFormat),
                    ],
                )
            })
            .collect();
        let tracks: Vec<replies::SubtitleTrack<'_>> = texts
            .iter()
            .map(|(track, [name, language, codec])| replies::SubtitleTrack {
                track: *track,
                name,
                language,
                codec,
            })
            .collect();
        r.finish(Outcome::Ok, &replies::subtitle_tracks(&tracks));
    }

    fn subtitles(&self, path: &[u8], subtitle_track: i32, r: &mut Responder<'_>) {
        if path.is_empty() {
            return r.finish(Outcome::InvalidInput, b"malformed Subtitles");
        }
        let Some(indexer) = self.indexer(path, r) else {
            return;
        };
        if !(0..indexer.track_count()).contains(&subtitle_track)
            || indexer.track_type(subtitle_track) != track::SUBTITLE
        {
            return r.finish(Outcome::InvalidInput, b"not a subtitle track");
        }
        let mut packets = Packets::default();
        let read = self
            .backend
            .subtitles(path, subtitle_track, &mut |packet: &SubtitlePacket<'_>| {
                if !packets.is_empty()
                    && packets
                        .chunk_len()
                        .saturating_add(Packets::encoded_packet_size(packet.line.len()))
                        > replies::SUBTITLE_CHUNK_TARGET_BYTES
                {
                    r.reply(&packets.take_chunk());
                    if r.ended() {
                        return false;
                    }
                }
                packets.push(packet.start_ms, packet.duration_ms, packet.line);
                r.progress(&replies::subtitle_progress(
                    packet.start_ms,
                    packet.total_ms,
                ));
                !r.cancelled() && !r.ended()
            });
        if r.ended() {
            return;
        }
        if read.is_err() {
            return r.finish(Outcome::Failed, &cannot_open(path));
        }
        if r.cancelled() {
            return r.finish(Outcome::Cancelled, &[]);
        }
        let extradata = indexer
            .text(subtitle_track, TrackText::SubtitleExtradata)
            .unwrap_or_default();
        if !packets.is_empty()
            && packets.encoded_len(extradata.len()) > replies::SUBTITLE_CHUNK_TARGET_BYTES
        {
            r.reply(&packets.take_chunk());
            if r.ended() {
                return;
            }
        }
        r.finish(Outcome::Ok, &packets.encode(&extradata));
    }
}

fn cannot_open(path: &[u8]) -> Vec<u8> {
    [b"cannot open ".as_slice(), path].concat()
}
