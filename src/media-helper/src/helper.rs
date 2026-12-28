//! One process owns one source and answers requests one at a time; only FrameBatch decodes on other threads, with
//! sources of its own.

use crate::backend::{
    Attachment, Audio, AudioProperties, Delay, Index, Indexer, MediaBackend, Resampler,
    SubtitlePacket, Text, TrackText, Video, track,
};
use crate::batch::{BatchRequest, BatchVideo, FrameBatcher, Sink};
use crate::index_file;
use crate::shrink::Shrunk;
use hikari_helper_endpoint::{Handler, Request as Incoming, Responder};
use hikari_helper_framing::{MAX_PAYLOAD, Outcome};
use hikari_media_protocol::replies::{
    self, AudioOpened, Chapter, FrameDone, Opened, Packets, ProbedTrack, Stage,
};
use hikari_media_protocol::{Command, EOF, NOT_OPEN, Request, RequestError};
use std::sync::Arc;

const EVERY_AUDIO_TRACK: i32 = -2;
const FFMS_FMT_S16: i32 = 1;
const PCM_CHUNK: i64 = 4096;

struct Source<B: MediaBackend> {
    batcher: Option<FrameBatcher<B>>,
    batch_video: Option<BatchVideo<B>>,
    path: Vec<u8>,
    index: Option<Arc<B::Index>>,
    video: Option<B::Video>,
    frames: i32,
    audio: Option<B::Audio>,
    audio_properties: AudioProperties,
    frame_bytes: usize,
    display: Option<B::Audio>,
    display_samples: i64,
    display_channels: i32,
    block: Vec<u8>,
}

impl<B: MediaBackend> Default for Source<B> {
    fn default() -> Self {
        Source {
            batcher: None,
            batch_video: None,
            path: Vec::new(),
            index: None,
            video: None,
            frames: 0,
            audio: None,
            audio_properties: AudioProperties::default(),
            frame_bytes: 0,
            display: None,
            display_samples: 0,
            display_channels: 0,
            block: Vec::new(),
        }
    }
}

#[derive(Clone, Copy)]
struct Open<'a> {
    path: &'a [u8],
    audio_track: i32,
    index_file: &'a [u8],
    handoff_file: &'a [u8],
    decode_threads: i32,
    batch_threads: i32,
}

/// Chunks continue one resampler, so they join without seams.
struct PcmSession<B: MediaBackend> {
    resampler: B::Resampler,
    cursor: i64,
    end: i64,
    expected: i64,
    produced: i64,
    out_channels: usize,
    flushed: bool,
}

pub struct MediaHelper<B: MediaBackend> {
    backend: Arc<B>,
    source: Source<B>,
    session: Option<PcmSession<B>>,
    probed: Option<(Vec<u8>, B::Indexer)>,
}

impl<B: MediaBackend> MediaHelper<B> {
    pub fn new(backend: B) -> Self {
        MediaHelper {
            backend: Arc::new(backend),
            source: Source::default(),
            session: None,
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

struct Indexed<I> {
    index: I,
    new_index: bool,
    handed_off: bool,
}

/// The saved index, or a new one written to `index_file`, else to `handoff_file`. `None` after a
/// failure, which has been answered.
fn read_or_index<B: MediaBackend>(
    backend: &B,
    probed: Option<B::Indexer>,
    path: &[u8],
    audio_track: i32,
    index_file: &[u8],
    handoff_file: &[u8],
    r: &mut Responder<'_>,
) -> Option<Indexed<B::Index>> {
    let mut indexer = match probed.map_or_else(|| backend.indexer(path), Ok) {
        Ok(indexer) => indexer,
        Err(Text(text)) => {
            staged(r, Outcome::InvalidInput, Stage::Indexer, &text);
            return None;
        }
    };
    if let Some(index) = index_file::read(backend, path, index_file) {
        return Some(Indexed {
            index,
            new_index: false,
            handed_off: false,
        });
    }
    if audio_track == EVERY_AUDIO_TRACK {
        indexer.index_audio(None);
    } else if (0..indexer.track_count()).contains(&audio_track)
        && indexer.track_type(audio_track) == track::AUDIO
    {
        indexer.index_audio(Some(audio_track));
    }
    let indexed = indexer.index(false, &mut indexing_progress(r));
    let index = match indexed {
        Ok(index) => index,
        Err(Text(text)) => {
            staged(r, ended_by(r), Stage::Indexing, &text);
            return None;
        }
    };
    let handed_off = !index_file::write(&index, index_file)
        && !index_file.is_empty()
        && index_file::hand_off(&index, handoff_file);
    Some(Indexed {
        index,
        new_index: true,
        handed_off,
    })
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
        let decoded = Request::decode(request.payload);
        if matches!(
            decoded,
            Ok(Request::OpenDisplayAudio { .. })
                | Err(RequestError::Malformed(Command::OpenDisplayAudio))
        ) {
            self.session = None;
        }
        match decoded {
            Err(RequestError::UnknownCommand(_)) => {
                r.finish(Outcome::Unsupported, b"unknown command")
            }
            Err(RequestError::Malformed(command)) => malformed(command, r),
            Ok(request) => self.answer(request, r),
        }
    }
}

/// What each command answers when its fields run short, as the C++ helper reads them.
fn malformed(command: Command, r: &mut Responder<'_>) {
    use Command as C;
    match command {
        C::Open | C::OpenDisplayAudio => {
            staged(r, Outcome::InvalidInput, Stage::Host, b"malformed open")
        }
        C::Probe => staged(r, Outcome::InvalidInput, Stage::Host, b"malformed probe"),
        C::Index => staged(r, Outcome::InvalidInput, Stage::Host, b"malformed index"),
        C::DisplayRead => staged(r, Outcome::InvalidInput, Stage::Host, NOT_OPEN),
        C::Chapters => r.finish(Outcome::InvalidInput, b"malformed Chapters"),
        C::SubtitleTracks => r.finish(Outcome::InvalidInput, b"malformed SubtitleTracks"),
        C::Subtitles => r.finish(Outcome::InvalidInput, b"malformed Subtitles"),
        C::Attachments => r.finish(Outcome::InvalidInput, b"malformed Attachments"),
        C::PcmBegin => r.finish(Outcome::InvalidInput, b"not open or invalid format"),
        C::PcmNext => r.finish(Outcome::InvalidInput, b"no PCM session"),
        C::Frame
        | C::OpenAudio
        | C::Audio
        | C::InputMatrix
        | C::FrameBatch
        | C::Close
        | C::FrameBatchDecoders => r.finish(Outcome::InvalidInput, NOT_OPEN),
    }
}

impl<B: MediaBackend> MediaHelper<B> {
    fn answer(&mut self, request: Request<'_>, r: &mut Responder<'_>) {
        let probed = self.probed.take();
        match request {
            Request::Open {
                path,
                audio_track,
                index_file,
                handoff_file,
                decode_threads,
                batch_threads,
            } => self.open(
                &Open {
                    path,
                    audio_track,
                    index_file,
                    handoff_file,
                    decode_threads,
                    batch_threads,
                },
                r,
            ),
            Request::Frame { index } => self.frame(index, r),
            Request::InputMatrix {
                color_space,
                color_range,
            } => self.input_matrix(color_space, color_range, r),
            Request::FrameBatch {
                from,
                to,
                stride,
                max_edge,
                luma,
                decoders,
                idle_ms,
            } => self.frame_batch(
                &BatchRequest {
                    from,
                    to,
                    stride,
                    max_edge,
                    luma,
                    decoders,
                    idle_ms,
                },
                r,
            ),
            Request::FrameBatchDecoders => {
                let open = self
                    .source
                    .batcher
                    .as_ref()
                    .map_or(0, FrameBatcher::open_decoders);
                r.finish(Outcome::Ok, &replies::decoders(open));
            }
            Request::OpenAudio { track } => self.open_audio(track, r),
            Request::Audio { start, count } => self.audio(start, count, r),
            Request::PcmBegin {
                start,
                count,
                out_rate,
                out_channels,
            } => self.pcm_begin(start, count, out_rate, out_channels, r),
            Request::PcmNext { max_frames } => self.pcm_next(max_frames, r),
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
                let backend = &*self.backend;
                let indexed = read_or_index(
                    backend,
                    probed,
                    path,
                    audio_track,
                    index_file,
                    handoff_file,
                    r,
                );
                if indexed.is_some() {
                    r.finish(Outcome::Ok, &[]);
                }
            }
            Request::Chapters { path } => self.chapters(path, r),
            Request::SubtitleTracks { path } => self.subtitle_tracks(path, r),
            Request::Subtitles { path, track } => self.subtitles(path, track, r),
            Request::Attachments { path } => self.attachments(path, r),
            Request::Close => {
                self.session = None;
                self.source = Source::default();
                r.finish(Outcome::Ok, &[]);
            }
        }
    }

    fn open(&mut self, request: &Open<'_>, r: &mut Responder<'_>) {
        let Open {
            path,
            audio_track,
            index_file,
            handoff_file,
            decode_threads,
            batch_threads,
        } = *request;
        if decode_threads < 1 || batch_threads < 1 {
            return staged(r, Outcome::InvalidInput, Stage::Host, b"malformed open");
        }
        self.source = Source::default();
        let backend = &*self.backend;
        let Some(Indexed {
            index,
            new_index,
            handed_off,
        }) = read_or_index(
            backend,
            None,
            path,
            audio_track,
            index_file,
            handoff_file,
            r,
        )
        else {
            return;
        };
        let Some(video_track) = index.first_track(track::VIDEO) else {
            return staged(r, Outcome::Unsupported, Stage::Host, b"no video track");
        };
        let mut video = match backend.video(path, video_track, &index, decode_threads) {
            Ok(video) => video,
            Err(Text(text)) => return staged(r, Outcome::Failed, Stage::Source, &text),
        };
        let properties = video.properties();
        let first = match video.frame(0) {
            Ok(first) => Opened {
                width: first.encoded_width,
                height: first.encoded_height,
                color_space: first.color_space,
                color_range: first.color_range,
                primaries: first.primaries,
                transfer: first.transfer,
                pixel_format: backend
                    .pixel_format(first.encoded_pixel_format)
                    .unwrap_or_default(),
                ..Opened::default()
            },
            Err(Text(text)) => return staged(r, Outcome::Failed, Stage::Source, &text),
        };
        if let Err(Text(text)) = video.output_bgra(first.width, first.height) {
            return staged(r, Outcome::Failed, Stage::Convert, &text);
        }
        let frames = properties.frames.max(0);
        let info: Vec<(i64, bool)> = (0..frames)
            .map(|frame| video.frame_info(frame).unwrap_or_default())
            .collect();
        let mut keyframe = 0;
        let keyframe_of = info
            .iter()
            .enumerate()
            .map(|(frame, (_, key))| {
                if *key {
                    keyframe = frame as i32;
                }
                keyframe
            })
            .collect();
        let opened = Opened {
            track: video_track,
            fps_num: properties.fps_num,
            fps_den: properties.fps_den,
            time_base_num: properties.time_base_num,
            time_base_den: properties.time_base_den,
            pts: info.iter().map(|(pts, _)| *pts).collect(),
            first_audio_track: index.first_track(track::AUDIO).unwrap_or(-1),
            audio_tracks: (0..index.track_count())
                .filter(|t| index.track_type(*t) == track::AUDIO)
                .collect(),
            keyframes: (0..frames)
                .filter(|frame| info[*frame as usize].1)
                .collect(),
            new_index,
            handed_off,
            sar_num: properties.sar_num,
            sar_den: properties.sar_den,
            ..first
        };
        let index = Arc::new(index);
        self.source.batch_video = Some(BatchVideo {
            path: path.to_vec(),
            index: Arc::clone(&index),
            track: video_track,
            width: opened.width,
            height: opened.height,
            frames: properties.frames,
            keyframe_of,
            input_matrix: None,
            threads: batch_threads,
        });
        self.source.path = path.to_vec();
        self.source.index = Some(index);
        self.source.video = Some(video);
        self.source.frames = properties.frames;
        r.finish(Outcome::Ok, &opened.encode());
    }

    fn frame(&mut self, n: i32, r: &mut Responder<'_>) {
        let frames = self.source.frames;
        let Some(video) = self.source.video.as_mut() else {
            return r.finish(Outcome::InvalidInput, NOT_OPEN);
        };
        if n < 0 || n >= frames {
            return r.finish(Outcome::InvalidInput, EOF);
        }
        let (width, height) = match video.frame(n) {
            Ok(frame) => {
                let row = frame.width.max(0) as usize * 4;
                let rows_per_reply = (MAX_PAYLOAD / row.max(1)).max(1);
                let height = frame.height.max(0) as usize;
                for first in (0..height).step_by(rows_per_reply) {
                    let rows = rows_per_reply.min(height - first);
                    let mut pixels = Vec::with_capacity(row * rows);
                    for y in first..first + rows {
                        pixels.extend_from_slice(&frame.pixels[y * frame.stride..][..row]);
                    }
                    r.reply(&pixels);
                }
                (frame.width, frame.height)
            }
            Err(Text(text)) => return r.finish(Outcome::Failed, &text),
        };
        let pts = video.frame_info(n).map_or(0, |(pts, _)| pts);
        let done = FrameDone {
            width,
            height,
            stride: width * 4,
            pts,
        };
        r.finish(Outcome::Ok, &done.encode());
    }

    /// The source's pixel format is kept.
    fn input_matrix(&mut self, color_space: i32, color_range: i32, r: &mut Responder<'_>) {
        let Some(video) = self.source.video.as_mut() else {
            return r.finish(Outcome::InvalidInput, NOT_OPEN);
        };
        if let Err(Text(text)) = video.input_matrix(color_space, color_range) {
            return r.finish(Outcome::Failed, &text);
        }
        if let Some(batch_video) = self.source.batch_video.as_mut() {
            batch_video.input_matrix = Some((color_space, color_range));
        }
        if let Some(batcher) = &self.source.batcher {
            batcher.set_input_matrix(color_space, color_range);
        }
        r.finish(Outcome::Ok, &[]);
    }

    fn frame_batch(&mut self, request: &BatchRequest, r: &mut Responder<'_>) {
        let (Some(_), Some(batch_video)) = (&self.source.video, &self.source.batch_video) else {
            return r.finish(Outcome::InvalidInput, NOT_OPEN);
        };
        if request.from < 0
            || request.to < request.from
            || request.to >= self.source.frames
            || request.stride < 1
            || request.max_edge < 1
        {
            return r.finish(Outcome::InvalidInput, EOF);
        }
        let backend = Arc::clone(&self.backend);
        let batcher = self
            .source
            .batcher
            .get_or_insert_with(|| FrameBatcher::new(backend, batch_video.clone()));
        let mut sink = Replies {
            responder: r,
            count: 0,
        };
        let failure = batcher.serve(request, &mut sink);
        let count = sink.count;
        match failure {
            Some(text) => r.finish(ended_by(r), &text),
            None => r.finish(Outcome::Ok, &replies::count(count)),
        }
    }

    fn open_audio(&mut self, track: i32, r: &mut Responder<'_>) {
        let Some(index) = &self.source.index else {
            return r.finish(Outcome::InvalidInput, NOT_OPEN);
        };
        let audio = match self
            .backend
            .audio(&self.source.path, track, index, Delay::NoShift)
        {
            Ok(audio) => audio,
            Err(Text(text)) => return r.finish(Outcome::Unsupported, &text),
        };
        let properties = audio.properties();
        self.source.frame_bytes = audio.frame_bytes();
        self.source.audio_properties = properties;
        self.source.audio = Some(audio);
        let opened = AudioOpened {
            track,
            sample_format: properties.sample_format,
            sample_rate: properties.sample_rate,
            bits_per_sample: properties.bits_per_sample,
            channels: properties.channels,
            channel_layout: properties.channel_layout,
            samples: properties.samples,
            origin_us: properties.origin_us,
        };
        r.finish(Outcome::Ok, &opened.encode());
    }

    fn audio(&mut self, start: i64, count: i64, r: &mut Responder<'_>) {
        let samples = self.source.audio_properties.samples;
        let frame_bytes = self.source.frame_bytes;
        let Some(audio) = self.source.audio.as_mut().filter(|_| count >= 0) else {
            return r.finish(Outcome::InvalidInput, NOT_OPEN);
        };
        if start < 0 || start >= samples {
            return r.finish(Outcome::InvalidInput, EOF);
        }
        let count = count.min(samples - start);
        let mut bytes = vec![0; count as usize * frame_bytes];
        if count > 0
            && let Err(Text(text)) = audio.read(&mut bytes, start, count)
        {
            return r.finish(Outcome::Failed, &text);
        }
        r.finish(Outcome::Ok, &replies::samples(start, count, &bytes));
    }

    fn pcm_begin(
        &mut self,
        start: i64,
        count: i64,
        out_rate: i32,
        out_channels: i32,
        r: &mut Responder<'_>,
    ) {
        let properties = self.source.audio_properties;
        if self.source.audio.is_none()
            || count < 0
            || out_rate <= 0
            || !(1..=8).contains(&out_channels)
        {
            return r.finish(Outcome::InvalidInput, b"not open or invalid format");
        }
        if start < 0 || start >= properties.samples {
            return r.finish(Outcome::InvalidInput, EOF);
        }
        let count = count.min(properties.samples - start);
        let Some(resampler) = self.backend.resampler(&properties, out_channels, out_rate) else {
            return r.finish(Outcome::Unsupported, b"cannot convert this audio");
        };
        let rate = i64::from(properties.sample_rate);
        let expected = (count * i64::from(out_rate) * 2 + rate) / (2 * rate);
        self.session = Some(PcmSession {
            resampler,
            cursor: start,
            end: start + count,
            expected,
            produced: 0,
            out_channels: out_channels as usize,
            flushed: false,
        });
        r.finish(Outcome::Ok, &replies::pcm_begun(start, count, expected));
    }

    fn pcm_next(&mut self, max_frames: i64, r: &mut Responder<'_>) {
        let frame_bytes = self.source.frame_bytes;
        let (Some(p), Some(audio)) = (self.session.as_mut(), self.source.audio.as_mut()) else {
            return r.finish(Outcome::InvalidInput, b"no PCM session");
        };
        if max_frames <= 0 {
            return r.finish(Outcome::InvalidInput, b"no PCM session");
        }
        let channels = p.out_channels;
        let want = max_frames.min(p.expected - p.produced).max(0) as usize;
        let mut out = vec![0f32; want * channels];
        let mut got = 0;
        let mut input = Vec::new();
        while got < want {
            let room = &mut out[got * channels..want * channels];
            let made = if p.cursor < p.end {
                let chunk = (p.end - p.cursor).min(PCM_CHUNK);
                input.resize(chunk as usize * frame_bytes, 0);
                if let Err(Text(text)) = audio.read(&mut input, p.cursor, chunk) {
                    return r.finish(Outcome::Failed, &text);
                }
                p.cursor += chunk;
                p.resampler.convert(room, Some(&input))
            } else if !p.flushed {
                let made = p.resampler.convert(room, None);
                p.flushed = matches!(made, Ok(0));
                made
            } else {
                break;
            };
            match made {
                Ok(made) => got += made,
                Err(_) => return r.finish(Outcome::Failed, b"resampling failed"),
            }
        }
        if p.cursor >= p.end && p.flushed && got < want {
            got = want;
        }
        p.produced += got as i64;
        out.truncate(got * channels);
        r.finish(
            Outcome::Ok,
            &replies::pcm_chunk(got as i64, p.produced >= p.expected, &out),
        );
    }

    /// The index file when usable, else the track indexed ignoring decode errors; sample 0 at the first video frame.
    fn open_display_audio(
        &mut self,
        path: &[u8],
        audio_track: i32,
        index_file: &[u8],
        r: &mut Responder<'_>,
    ) {
        self.source = Source::default();
        let backend = &*self.backend;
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
                indexer.index_audio(Some(audio_track));
                let indexed = indexer.index(true, &mut indexing_progress(r));
                let index = match indexed {
                    Ok(index) => index,
                    Err(Text(text)) => return staged(r, ended_by(r), Stage::Indexing, &text),
                };
                index_file::write(&index, index_file);
                index
            }
        };
        let mut audio = match backend.audio(path, audio_track, &index, Delay::FirstVideoTrack) {
            Ok(audio) => audio,
            Err(Text(text)) => return staged(r, Outcome::Unsupported, Stage::Source, &text),
        };
        self.source.path = path.to_vec();
        self.source.index = Some(Arc::new(index));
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

    /// From the indexer, before anything is indexed.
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

    /// Read here so FFmpeg stays out of the application.
    fn chapters(&self, path: &[u8], r: &mut Responder<'_>) {
        if path.is_empty() {
            return r.finish(Outcome::InvalidInput, b"malformed Chapters");
        }
        let mut read = Vec::new();
        let opened = self.backend.chapters(path, &mut |start_us, end_us, title| {
            read.push((start_us, end_us, title.to_vec()));
            true
        });
        if opened.is_err() {
            return r.finish(Outcome::Failed, &cannot_open(path));
        }
        let chapters: Vec<Chapter<'_>> = read
            .iter()
            .map(|(start_us, end_us, title)| Chapter {
                start_us: *start_us,
                end_us: *end_us,
                title,
            })
            .collect();
        r.finish(Outcome::Ok, &replies::chapters(&chapters));
    }

    /// A failure is Failed with the indexer's text.
    fn indexer(&self, path: &[u8], r: &mut Responder<'_>) -> Option<B::Indexer> {
        self.backend
            .indexer(path)
            .map_err(|Text(text)| r.finish(Outcome::Failed, &text))
            .ok()
    }

    /// In container order; the application keeps the text codecs.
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

    /// Every packet of the track, and its codec-private data.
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

    /// In container order, one Reply each.
    fn attachments(&self, path: &[u8], r: &mut Responder<'_>) {
        if path.is_empty() {
            return r.finish(Outcome::InvalidInput, b"malformed Attachments");
        }
        let Some(indexer) = self.indexer(path, r) else {
            return;
        };
        let mut count = 0;
        for t in 0..indexer.track_count() {
            if indexer.track_type(t) != track::ATTACHMENT {
                continue;
            }
            if r.cancelled() {
                return r.finish(Outcome::Cancelled, &[]);
            }
            let found = indexer.attachment(t, &mut |a: &Attachment<'_>| {
                r.reply(&replies::attachment(t, a.filename, a.mimetype, a.data));
            });
            count += i32::from(found);
        }
        r.finish(Outcome::Ok, &replies::count(count));
    }
}

fn cannot_open(path: &[u8]) -> Vec<u8> {
    [b"cannot open ".as_slice(), path].concat()
}

struct Replies<'a, 'r> {
    responder: &'a mut Responder<'r>,
    count: i32,
}

impl Sink for Replies<'_, '_> {
    fn frame(&mut self, frame: i32, shrunk: &Shrunk) {
        self.responder.reply(&replies::batch_frame(
            frame,
            shrunk.width,
            shrunk.height,
            &shrunk.bytes,
        ));
        self.count += 1;
    }

    fn cancelled(&self) -> bool {
        self.responder.cancelled()
    }
}
