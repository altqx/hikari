use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError, Weak, mpsc};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime};

use futures::channel::oneshot;
use hikari_ai::StillWaiting;
use hikari_api::{
    AlignRequest, AlignResult, AlignedWord, ApiError, ApiResult, AskedGit, BurnClipRequest,
    BurnModeChoice, ClipStore, CollectedMuxFonts, ExtractAudioRequest, GrammarFinding,
    HssTemplateEvalOutcome, HssTemplatePreviewOutcome, LuaRun, LuaScript, LuaStart, MacroRequest,
    MacroStart, MediaInspectRequest, MediaStreamInfo, MuxJobSpec, OverlayFrame, PixelRect,
    ReloadDocumentOutcome, SmallFrames, TemplatePreviewOutcome, VcsFailure, VideoFrameData,
    VideoFrameRequest, composite_overlay, errors as api_errors,
    media_mux_ops::{
        check_mux_output_conflict, execute_burn_clip_exact, execute_burn_clip_fast,
        execute_extract_audio, execute_media_inspect, execute_mux_plan, execute_mux_run,
    },
};
use hikari_ass::load_ass;
use hikari_audio_core::{DisplayAudio, detect_vocal_onsets};
use hikari_document::{DocumentId, SubtitleDocument};
use hikari_external_aligner::{AlignJob, AlignOutcomeKind, AlignProgram, AudioSource, run_aligner};
use hikari_hss::{CompileOptions, HssId, IncludeError, IncludeResolver, compile_to_ass, parse_hss};
use hikari_hss_compile::{CheckDiagnostic, CheckSeverity};
use hikari_hss_generate::{DEFAULT_LUA_TIMEOUT, Stop};
use hikari_lua_protocol::MacroSnapshot;
use hikari_matroska::ffmpeg::{FfmpegError, find_ffmpeg};
use hikari_matroska::mux::find_mkvtoolnix;
use hikari_media_helper::shrink::shrink_frame;
use hikari_seams::{
    SubtitleRenderConfig, SubtitleRenderStatus, SubtitleRenderer, SubtitleRendererFactory,
    SubtitleSurface,
};
use hikari_spelling_ui::GrammarBackend;
use hikari_video::frame::{VideoDecodeError, VideoDecoder, VideoDecoderFactory};
use hikari_video::overlay::FontLease;
use hikari_video::properties::MatrixInput;
use hikari_video::sources::{DummyVideoDecoder, is_dummy_video};
use serde_json::Value;

use super::media::MuxFontWork;
use crate::line_generators::LineGenerators;

/// The renderer the video's subtitles are drawn with, and its fonts besides the installed ones.
#[derive(Clone)]
pub(super) struct TitleLook {
    pub(super) renderers: Arc<dyn SubtitleRendererFactory>,
    pub(super) fonts: Vec<FontLease>,
}

impl PartialEq for TitleLook {
    fn eq(&self, other: &Self) -> bool {
        let same_font = |(font, other): (&FontLease, &FontLease)| {
            font.family == other.family && Arc::ptr_eq(&font.bytes, &other.bytes)
        };
        Arc::ptr_eq(&self.renderers, &other.renderers)
            && self.fonts.len() == other.fonts.len()
            && self.fonts.iter().zip(&other.fonts).all(same_font)
    }
}

/// A script drawn over frames, with each frame's start time in milliseconds.
#[derive(Clone, PartialEq)]
pub(super) struct Titles {
    pub(super) script: Arc<[u8]>,
    pub(super) times_ms: Vec<i64>,
    pub(super) look: TitleLook,
}

/// A video file, read with the colours playback reads it with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct VideoFile {
    pub(super) path: PathBuf,
    pub(super) matrix: Option<MatrixInput>,
}

#[derive(Clone, PartialEq)]
pub(super) enum VideoWork {
    Picture {
        video: VideoFile,
        frame: u64,
        titles: Option<Titles>,
    },
    Small {
        video: VideoFile,
        request: VideoFrameRequest,
        titles: Option<Titles>,
    },
    Overlay {
        titles: Titles,
        width: u32,
        height: u32,
    },
}

#[derive(Clone)]
pub(super) struct ExactBurnVideo {
    pub(super) video: VideoFile,
    pub(super) frames: Vec<(u64, i64)>,
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) fps_num: u32,
    pub(super) fps_den: u32,
    pub(super) look: TitleLook,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct HssEvalKey {
    pub(super) file_path: PathBuf,
    pub(super) digest: [u8; 20],
    pub(super) block_id: Option<HssId>,
}

#[derive(Clone)]
pub(super) struct HssTemplateEvalItem {
    pub(super) source: Vec<u8>,
    pub(super) file_path: PathBuf,
    pub(super) includes: PreloadedIncludes,
    pub(super) generators: LineGenerators,
}

#[derive(Clone)]
pub(super) struct PreloadedIncludes {
    pub(super) files: Arc<HashMap<String, Result<Vec<u8>, IncludeError>>>,
}

impl IncludeResolver for PreloadedIncludes {
    fn load(&self, rel_path: &str) -> Result<Vec<u8>, IncludeError> {
        match self.files.get(rel_path) {
            Some(res) => res.clone(),
            None => Err(IncludeError::OutsideProject(rel_path.to_owned())),
        }
    }
}

/// Work an operation waits for: slow work off the UI thread, or a script that runs.
#[derive(Clone)]
pub(super) enum Wanted {
    Video(VideoWork),
    Onsets(Arc<DisplayAudio>),
    Align {
        request: AlignRequest,
        audio: Option<Arc<DisplayAudio>>,
    },
    Macro {
        request: MacroRequest,
        wait: bool,
    },
    Script(LuaScript),
    Git(Box<AskedGit>),
    VideoStreams(PathBuf),
    MediaInspect {
        request: Box<MediaInspectRequest>,
        keyframes: Option<Vec<i64>>,
    },
    ExtractAudio {
        request: Box<ExtractAudioRequest>,
        clips_dir: PathBuf,
    },
    MuxFonts(Box<MuxFontWork>),
    MuxPlan(Box<MuxJobSpec>),
    MuxRun(Box<MuxJobSpec>),
    BurnClip {
        request: Box<BurnClipRequest>,
        clips_dir: PathBuf,
        renderer_name: String,
        mode: BurnModeChoice,
        exact: Option<ExactBurnVideo>,
    },
    Grammar {
        texts: Vec<String>,
        backend: Arc<dyn GrammarBackend>,
    },
    ReloadDocument {
        document: DocumentId,
        force: bool,
    },
    HssTemplateEval {
        key: HssEvalKey,
        payload: Option<Box<HssTemplateEvalItem>>,
    },
    HssTemplateEvalBatch {
        keys: Vec<HssEvalKey>,
        payload: Option<Vec<Option<HssTemplateEvalItem>>>,
    },
    HssKaraokePreview {
        key: HssEvalKey,
        payload: Option<Box<(HssTemplateEvalItem, Option<HssId>)>>,
    },
    KaraokeTemplatePreview {
        script: String,
        snapshot: Box<MacroSnapshot>,
    },
}

impl Wanted {
    /// Whether `other`'s answer serves this too. One call never gets a second run of an aligner, a
    /// macro, a script, Git, or a media/mux job, whatever changes meanwhile.
    fn is_same(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Video(work), Self::Video(other)) => work == other,
            (Self::Onsets(audio), Self::Onsets(other)) => Arc::ptr_eq(audio, other),
            (Self::VideoStreams(path), Self::VideoStreams(other)) => path == other,
            (
                Self::Grammar {
                    texts: a,
                    backend: ba,
                },
                Self::Grammar {
                    texts: b,
                    backend: bb,
                },
            ) => a == b && Arc::ptr_eq(ba, bb),
            (
                Self::ReloadDocument {
                    document: da,
                    force: fa,
                },
                Self::ReloadDocument {
                    document: db,
                    force: fb,
                },
            ) => da == db && fa == fb,
            (Self::HssTemplateEval { key: ka, .. }, Self::HssTemplateEval { key: kb, .. }) => {
                ka == kb
            }
            (
                Self::HssTemplateEvalBatch { keys: ka, .. },
                Self::HssTemplateEvalBatch { keys: kb, .. },
            ) => ka == kb,
            (Self::HssKaraokePreview { key: ka, .. }, Self::HssKaraokePreview { key: kb, .. }) => {
                ka == kb
            }
            (
                Self::KaraokeTemplatePreview { script: sa, .. },
                Self::KaraokeTemplatePreview { script: sb, .. },
            ) => sa == sb,
            (Self::Align { .. }, Self::Align { .. })
            | (Self::Macro { .. }, Self::Macro { .. })
            | (Self::Script(_), Self::Script(_))
            | (Self::Git(_), Self::Git(_))
            | (Self::MediaInspect { .. }, Self::MediaInspect { .. })
            | (Self::ExtractAudio { .. }, Self::ExtractAudio { .. })
            | (Self::MuxFonts(_), Self::MuxFonts(_))
            | (Self::MuxPlan(_), Self::MuxPlan(_))
            | (Self::MuxRun(_), Self::MuxRun(_))
            | (Self::BurnClip { .. }, Self::BurnClip { .. }) => true,
            _ => false,
        }
    }

    fn strip_payload(&mut self) {
        match self {
            Self::HssTemplateEval { payload, .. } => *payload = None,
            Self::HssTemplateEvalBatch { payload, .. } => *payload = None,
            Self::HssKaraokePreview { payload, .. } => *payload = None,
            _ => {}
        }
    }
}

#[derive(Clone)]
pub(super) enum Done {
    Picture(Option<VideoFrameData>),
    /// The pictures, or the first frame that could not be decoded.
    Small(Result<SmallFrames, u64>),
    Overlay(Option<OverlayFrame>),
    Onsets(Option<Vec<i32>>),
    Align(AlignResult),
    Macro(Result<LuaRun, MacroStart>),
    Script(Result<LuaRun, LuaStart>),
    Git(Result<Value, VcsFailure>),
    VideoStreams(Vec<MediaStreamInfo>),
    MuxFonts(CollectedMuxFonts),
    MediaMux(ApiResult),
    Grammar(Result<Vec<Vec<GrammarFinding>>, String>),
    ReloadDocument(ReloadDocumentOutcome),
    HssTemplateEval(HssTemplateEvalOutcome),
    HssTemplateEvalBatch(Vec<HssTemplateEvalOutcome>),
    HssKaraokePreview(HssTemplatePreviewOutcome),
    KaraokeTemplatePreview(TemplatePreviewOutcome),
}

/// Slow work for one API call: the call asks, stops at the first answer that isn't here yet, and
/// runs again once it is.
#[derive(Default)]
pub(super) struct SlowWork {
    done: Vec<(Wanted, Done)>,
    missing: Option<Wanted>,
    frame_shown: Option<u64>,
}

impl SlowWork {
    pub(super) fn ask(&mut self, wanted: Wanted) -> Option<Done> {
        if self.missing.is_some() {
            return None;
        }
        let found = self.done.iter().find(|(work, _)| work.is_same(&wanted));
        if let Some((_, done)) = found {
            return Some(done.clone());
        }
        self.missing = Some(wanted);
        None
    }

    pub(super) fn has_run_macro(&self) -> bool {
        let mut done = self.done.iter();
        done.any(|(_, done)| matches!(done, Done::Macro(Ok(_))))
    }

    /// The frame the video showed when the call began, however far playback is by now.
    pub(super) fn frame_shown(&mut self, now: impl FnOnce() -> u64) -> u64 {
        *self.frame_shown.get_or_insert_with(now)
    }

    pub(super) fn take_missing(&mut self) -> Option<Wanted> {
        self.missing.take()
    }

    pub(super) fn give(&mut self, mut wanted: Wanted, done: Done) {
        wanted.strip_payload();
        self.done.push((wanted, done));
    }
}

type Reply = oneshot::Sender<Done>;

enum VideoJob {
    Work(VideoWork, StillWaiting, Reply),
    KeepOnly(Option<PathBuf>),
}

/// Does API calls' slow work: one thread decodes and draws, apart from playback's decoder.
pub(super) struct Studio {
    decoders: Arc<dyn VideoDecoderFactory>,
    video: mpsc::Sender<VideoJob>,
    onsets: Arc<Mutex<Option<FoundOnsets>>>,
    streams: Arc<Mutex<Option<FoundStreams>>>,
    aligners: Mutex<Vec<JoinHandle<()>>>,
    quitting: Arc<AtomicBool>,
}

struct FoundOnsets {
    audio: Weak<DisplayAudio>,
    onsets: Vec<i32>,
}

fn onsets_of(audio: &Arc<DisplayAudio>, found: &Mutex<Option<FoundOnsets>>) -> Option<Vec<i32>> {
    let mut found = found.lock().unwrap_or_else(PoisonError::into_inner);
    let same = found
        .as_ref()
        .filter(|found| Weak::ptr_eq(&found.audio, &Arc::downgrade(audio)));
    if let Some(found) = same {
        return Some(found.onsets.clone());
    }
    let onsets = detect_vocal_onsets(audio.as_ref(), None)?;
    *found = Some(FoundOnsets {
        audio: Arc::downgrade(audio),
        onsets: onsets.clone(),
    });
    Some(onsets)
}

const STREAMS_TIMEOUT: Duration = Duration::from_secs(5);

struct FoundStreams {
    path: PathBuf,
    modified: Option<SystemTime>,
    streams: Vec<MediaStreamInfo>,
}

fn streams_of(
    path: PathBuf,
    cancel: &AtomicBool,
    found: &Mutex<Option<FoundStreams>>,
) -> Vec<MediaStreamInfo> {
    let modified = std::fs::metadata(&path)
        .and_then(|file| file.modified())
        .ok();
    let mut found = found.lock().unwrap_or_else(PoisonError::into_inner);
    let same = found
        .as_ref()
        .filter(|found| found.path == path && found.modified == modified);
    if let Some(found) = same {
        return found.streams.clone();
    }
    let request = MediaInspectRequest {
        display_name: path.to_string_lossy().into_owned(),
        source: path,
        include_keyframes: false,
        include_chapters: false,
        is_active_video: true,
    };
    let mkv = find_mkvtoolnix(None, None).ok();
    let ff = find_ffmpeg(None, None).ok();
    let inspected = execute_media_inspect(&request, mkv.as_ref(), ff.as_ref(), None, Some(cancel));
    let streams = inspected.map_or_else(|_| Vec::new(), |media| inspected_streams(&media));
    if !streams.is_empty() {
        *found = Some(FoundStreams {
            path: request.source,
            modified,
            streams: streams.clone(),
        });
    }
    streams
}

fn inspected_streams(media: &Value) -> Vec<MediaStreamInfo> {
    let tracks = media["tracks"].as_array().into_iter().flatten();
    tracks
        .filter_map(|track| {
            let text = |key: &str| {
                let text = track[key].as_str().filter(|text| !text.is_empty());
                text.map(str::to_owned)
            };
            Some(MediaStreamInfo {
                index: u32::try_from(track["id"].as_u64()?).ok()?,
                kind: text("type")?,
                codec: text("codec"),
                language: text("language"),
                title: text("name"),
            })
        })
        .collect()
}

impl Studio {
    pub(super) fn start(decoders: Arc<dyn VideoDecoderFactory>) -> std::io::Result<Self> {
        let (video, jobs) = mpsc::channel::<VideoJob>();
        let desk_decoders = Arc::clone(&decoders);
        std::thread::Builder::new()
            .name("api-frames".to_owned())
            .spawn(move || {
                let mut desk = Desk {
                    decoders: desk_decoders,
                    video: None,
                    titles: None,
                };
                for job in jobs {
                    match job {
                        VideoJob::Work(work, waiting, reply) => {
                            if waiting() {
                                let _ = reply.send(desk.run(&work, &waiting));
                            }
                        }
                        VideoJob::KeepOnly(video) => desk.keep_only(video.as_deref()),
                    }
                }
            })?;
        Ok(Self {
            decoders,
            video,
            onsets: Arc::default(),
            streams: Arc::default(),
            aligners: Mutex::default(),
            quitting: Arc::default(),
        })
    }

    /// Closes the decoder unless it has `video` open, so a long video is indexed only once.
    pub(super) fn keep_only(&self, video: Option<PathBuf>) {
        let _ = self.video.send(VideoJob::KeepOnly(video));
    }

    /// The answer, or a cancelled receiver when the work can't be started or nobody waits for it.
    pub(super) fn run(&self, wanted: Wanted, waiting: &StillWaiting) -> oneshot::Receiver<Done> {
        let (reply, done) = oneshot::channel();
        match wanted {
            Wanted::Video(work) => {
                let _ = self
                    .video
                    .send(VideoJob::Work(work, Arc::clone(waiting), reply));
            }
            Wanted::Onsets(audio) => {
                let found = Arc::clone(&self.onsets);
                let _ = run_apart(reply, move || Done::Onsets(onsets_of(&audio, &found)));
            }
            Wanted::Align { request, audio } => {
                let quitting = Arc::clone(&self.quitting);
                let waiting = Arc::clone(waiting);
                let started = run_apart(reply, move || {
                    let wanted = || waiting() && !quitting.load(Ordering::SeqCst);
                    Done::Align(align(request, audio, &wanted))
                });
                let mut aligners = self.aligners.lock().unwrap_or_else(PoisonError::into_inner);
                aligners.retain(|aligner| !aligner.is_finished());
                aligners.extend(started);
            }
            Wanted::VideoStreams(path) => {
                let quitting = Arc::clone(&self.quitting);
                let waiting = Arc::clone(waiting);
                let found = Arc::clone(&self.streams);
                self.spawn_cancellable_with_timeout(
                    reply,
                    quitting,
                    waiting,
                    Some(STREAMS_TIMEOUT),
                    move |cancel| Done::VideoStreams(streams_of(path, &cancel, &found)),
                );
            }
            Wanted::MediaInspect { request, keyframes } => {
                let quitting = Arc::clone(&self.quitting);
                let waiting = Arc::clone(waiting);
                self.spawn_cancellable(reply, quitting, waiting, move |cancel| {
                    let mkv = find_mkvtoolnix(None, None).ok();
                    let ff = find_ffmpeg(None, None).ok();
                    Done::MediaMux(execute_media_inspect(
                        &request,
                        mkv.as_ref(),
                        ff.as_ref(),
                        keyframes,
                        Some(&cancel),
                    ))
                });
            }
            Wanted::ExtractAudio { request, clips_dir } => {
                let quitting = Arc::clone(&self.quitting);
                let waiting = Arc::clone(waiting);
                self.spawn_cancellable(reply, quitting, waiting, move |cancel| {
                    let res = match find_ffmpeg(None, None) {
                        Ok(ff) => {
                            let store = ClipStore::new(clips_dir);
                            execute_extract_audio(&request, &store, &ff, Some(&cancel), |_| {})
                        }
                        Err(e) => Err(Box::new(ApiError::new(
                            api_errors::UNAVAILABLE,
                            e.to_string(),
                        ))),
                    };
                    Done::MediaMux(res)
                });
            }
            Wanted::MuxFonts(work) => {
                let quitting = Arc::clone(&self.quitting);
                let waiting = Arc::clone(waiting);
                self.spawn_cancellable(reply, quitting, waiting, move |cancel| {
                    Done::MuxFonts(work.collect(&cancel))
                });
            }
            Wanted::MuxPlan(spec) => {
                let quitting = Arc::clone(&self.quitting);
                let waiting = Arc::clone(waiting);
                self.spawn_cancellable(reply, quitting, waiting, move |cancel| {
                    let res = match find_mkvtoolnix(None, None) {
                        Ok(tools) => execute_mux_plan(&spec, &tools, Some(&cancel)),
                        Err(e) => Err(Box::new(ApiError::new(
                            api_errors::UNAVAILABLE,
                            format!("{e:?}"),
                        ))),
                    };
                    Done::MediaMux(res)
                });
            }
            Wanted::MuxRun(spec) => {
                let quitting = Arc::clone(&self.quitting);
                let waiting = Arc::clone(waiting);
                self.spawn_cancellable(reply, quitting, waiting, move |cancel| {
                    let res = match check_mux_output_conflict(&spec) {
                        Err(e) => Err(e),
                        Ok(()) => match find_mkvtoolnix(None, None) {
                            Ok(tools) => {
                                let ff = find_ffmpeg(None, None).ok();
                                execute_mux_run(&spec, &tools, ff.as_ref(), Some(&cancel), |_| {})
                            }
                            Err(e) => Err(Box::new(ApiError::new(
                                api_errors::UNAVAILABLE,
                                format!("{e:?}"),
                            ))),
                        },
                    };
                    Done::MediaMux(res)
                });
            }
            Wanted::BurnClip {
                request,
                clips_dir,
                renderer_name,
                mode,
                exact,
            } => {
                let quitting = Arc::clone(&self.quitting);
                let waiting = Arc::clone(waiting);
                let decoders = Arc::clone(&self.decoders);
                self.spawn_cancellable(reply, quitting, waiting, move |cancel| {
                    let res = run_burn_clip_job(
                        &request,
                        clips_dir,
                        &renderer_name,
                        mode,
                        exact,
                        decoders,
                        &cancel,
                    );
                    Done::MediaMux(res)
                });
            }
            Wanted::HssTemplateEval { payload, .. } => {
                let quitting = Arc::clone(&self.quitting);
                let waiting = Arc::clone(waiting);
                self.spawn_cancellable_with_timeout(
                    reply,
                    quitting,
                    waiting,
                    Some(DEFAULT_LUA_TIMEOUT),
                    move |cancel| {
                        let Some(mut item) = payload else {
                            return Done::HssTemplateEval(HssTemplateEvalOutcome::Untrusted);
                        };
                        item.generators.inputs.stop = Stop::from(cancel);
                        item.generators.inputs.lua_timeout = Some(DEFAULT_LUA_TIMEOUT);
                        Done::HssTemplateEval(run_hss_template_eval(
                            &item.source,
                            &item.file_path,
                            &item.includes,
                            &item.generators,
                        ))
                    },
                );
            }
            Wanted::HssTemplateEvalBatch { keys, payload } => {
                let quitting = Arc::clone(&self.quitting);
                let waiting = Arc::clone(waiting);
                let batch_timeout =
                    Duration::from_secs((keys.len().min(6) as u64).saturating_mul(10).max(10));
                self.spawn_cancellable_with_timeout(
                    reply,
                    quitting,
                    waiting,
                    Some(batch_timeout),
                    move |cancel| {
                        let Some(items) = payload else {
                            return Done::HssTemplateEvalBatch(vec![
                                HssTemplateEvalOutcome::Untrusted;
                                keys.len()
                            ]);
                        };
                        let stop = Stop::from(Arc::clone(&cancel));
                        let mut outcomes = Vec::with_capacity(items.len());
                        for item in items {
                            if cancel.load(Ordering::SeqCst) {
                                outcomes.push(HssTemplateEvalOutcome::Evaluated {
                                    compiled_lines: 0,
                                    diagnostics: vec![CheckDiagnostic {
                                        line: 1,
                                        column: 1,
                                        severity: CheckSeverity::Error,
                                        code: "template_timeout".to_owned(),
                                        message: format!(
                                            "{:?}",
                                            hikari_hss::GeneratorFailure::Stopped
                                        ),
                                        excerpt: None,
                                    }],
                                    not_run_blocks: Vec::new(),
                                    valid: false,
                                });
                                continue;
                            }
                            let Some(mut item) = item else {
                                outcomes.push(HssTemplateEvalOutcome::Untrusted);
                                continue;
                            };
                            item.generators.inputs.stop = stop.clone();
                            item.generators.inputs.lua_timeout = Some(DEFAULT_LUA_TIMEOUT);
                            outcomes.push(run_hss_template_eval(
                                &item.source,
                                &item.file_path,
                                &item.includes,
                                &item.generators,
                            ));
                        }
                        Done::HssTemplateEvalBatch(outcomes)
                    },
                );
            }
            Wanted::HssKaraokePreview { payload, .. } => {
                let quitting = Arc::clone(&self.quitting);
                let waiting = Arc::clone(waiting);
                self.spawn_cancellable_with_timeout(
                    reply,
                    quitting,
                    waiting,
                    Some(DEFAULT_LUA_TIMEOUT),
                    move |cancel| {
                        let Some(boxed) = payload else {
                            return Done::HssKaraokePreview(HssTemplatePreviewOutcome::Untrusted);
                        };
                        let (mut item, block_id) = *boxed;
                        item.generators.inputs.stop = Stop::from(cancel);
                        item.generators.inputs.lua_timeout = Some(DEFAULT_LUA_TIMEOUT);
                        Done::HssKaraokePreview(run_hss_karaoke_preview(
                            &item.source,
                            &item.file_path,
                            &item.includes,
                            &item.generators,
                            block_id.as_ref(),
                        ))
                    },
                );
            }
            Wanted::Macro { .. }
            | Wanted::Script(_)
            | Wanted::Git(_)
            | Wanted::Grammar { .. }
            | Wanted::ReloadDocument { .. }
            | Wanted::KaraokeTemplatePreview { .. } => {}
        }
        done
    }

    fn spawn_cancellable(
        &self,
        reply: Reply,
        quitting: Arc<AtomicBool>,
        waiting: StillWaiting,
        work: impl FnOnce(Arc<AtomicBool>) -> Done + Send + 'static,
    ) {
        self.spawn_cancellable_with_timeout(reply, quitting, waiting, None, work);
    }

    fn spawn_cancellable_with_timeout(
        &self,
        reply: Reply,
        quitting: Arc<AtomicBool>,
        waiting: StillWaiting,
        timeout: Option<Duration>,
        work: impl FnOnce(Arc<AtomicBool>) -> Done + Send + 'static,
    ) {
        let deadline = timeout.map(|d| Instant::now() + d);
        let started = run_apart(reply, move || {
            let cancel = Arc::new(AtomicBool::new(false));
            let done_flag = Arc::new(AtomicBool::new(false));
            let cancel_watch = Arc::clone(&cancel);
            let done_watch = Arc::clone(&done_flag);
            let watcher = std::thread::Builder::new()
                .name("api-cancel-watch".to_owned())
                .spawn(move || {
                    while !done_watch.load(Ordering::SeqCst) {
                        if !waiting()
                            || quitting.load(Ordering::SeqCst)
                            || deadline.is_some_and(|at| Instant::now() >= at)
                        {
                            cancel_watch.store(true, Ordering::SeqCst);
                            break;
                        }
                        std::thread::sleep(Duration::from_millis(25));
                    }
                });
            let result = work(cancel);
            done_flag.store(true, Ordering::SeqCst);
            if let Ok(handle) = watcher {
                let _ = handle.join();
            }
            result
        });
        let mut jobs = self.aligners.lock().unwrap_or_else(PoisonError::into_inner);
        jobs.retain(|job| !job.is_finished());
        jobs.extend(started);
    }

    /// Ends the aligners that still run and waits until their work folders are gone.
    pub(super) fn end_aligners(&self) {
        self.quitting.store(true, Ordering::SeqCst);
        let aligners =
            std::mem::take(&mut *self.aligners.lock().unwrap_or_else(PoisonError::into_inner));
        for aligner in aligners {
            let _ = aligner.join();
        }
    }
}

fn run_apart(
    reply: Reply,
    work: impl FnOnce() -> Done + Send + 'static,
) -> std::io::Result<JoinHandle<()>> {
    std::thread::Builder::new()
        .name("api-audio".to_owned())
        .spawn(move || {
            let _ = reply.send(work());
        })
}

struct AlignedAudio(Arc<DisplayAudio>);

impl AudioSource for AlignedAudio {
    fn sample_rate(&self) -> u32 {
        self.0.sample_rate().max(0).unsigned_abs()
    }

    fn sample_count(&self) -> usize {
        usize::try_from(self.0.sample_count()).unwrap_or_default()
    }

    fn is_finished(&self) -> bool {
        self.0.finished()
    }

    fn read_pcm_i16(&self, start_sample: usize, out: &mut [i16]) {
        self.0
            .read(i64::try_from(start_sample).unwrap_or(i64::MAX), out);
    }
}

fn align(
    request: AlignRequest,
    audio: Option<Arc<DisplayAudio>>,
    wanted: &dyn Fn() -> bool,
) -> AlignResult {
    let job = AlignJob {
        program: if request.program == "mfa" {
            AlignProgram::Mfa
        } else {
            AlignProgram::WhisperX
        },
        start_ms: request.start_ms,
        end_ms: request.end_ms,
        text: request.text,
        language: request.language,
        dictionary: request.dictionary,
        acoustic_model: request.acoustic_model,
    };
    let audio = audio.map(AlignedAudio);
    let program = hikari_agent_catalog::program_on_path(job.program.binary_name());
    let outcome = run_aligner(
        &std::env::temp_dir(),
        program.as_deref(),
        &job,
        audio.as_ref().map(|audio| audio as &dyn AudioSource),
        wanted,
    );
    AlignResult {
        outcome: match outcome.kind {
            AlignOutcomeKind::Aligned => "aligned",
            AlignOutcomeKind::Missing => "missing",
            AlignOutcomeKind::NoAudio => "no_audio",
            AlignOutcomeKind::Failed => "failed",
        }
        .to_owned(),
        message: outcome.message,
        words: outcome
            .words
            .into_iter()
            .map(|word| AlignedWord {
                text: word.text,
                start_ms: word.start_ms,
                end_ms: word.end_ms,
            })
            .collect(),
    }
}

struct PreparedTitles {
    script: Arc<[u8]>,
    look: TitleLook,
    renderer: Box<dyn SubtitleRenderer>,
    drawn: Option<OverlayFrame>,
}

struct Desk {
    decoders: Arc<dyn VideoDecoderFactory>,
    video: Option<(VideoFile, Box<dyn VideoDecoder>)>,
    titles: Option<PreparedTitles>,
}

impl Desk {
    fn keep_only(&mut self, video: Option<&Path>) {
        if self.video.as_ref().map(|(open, _)| open.path.as_path()) != video {
            self.video = None;
            self.titles = None;
        }
    }

    fn run(&mut self, work: &VideoWork, waiting: &StillWaiting) -> Done {
        match work {
            VideoWork::Picture {
                video,
                frame,
                titles,
            } => Done::Picture(self.picture(video, *frame, titles.as_ref(), 0)),
            VideoWork::Small {
                video,
                request,
                titles,
            } => Done::Small(self.small(video, *request, titles.as_ref(), waiting)),
            VideoWork::Overlay {
                titles,
                width,
                height,
            } => Done::Overlay(self.overlay(titles, 0, *width, *height)),
        }
    }

    fn picture(
        &mut self,
        video: &VideoFile,
        frame: u64,
        titles: Option<&Titles>,
        nth: usize,
    ) -> Option<VideoFrameData> {
        let decoder = self.decoder(video)?;
        let mut rows = Vec::new();
        let (width, height, stride) = decoder
            .decode_bgra(i64::try_from(frame).ok()?, &mut rows)
            .ok()?;
        let mut bgra = packed(rows, width, height, stride)?;
        if let Some(titles) = titles {
            let overlay = self.overlay(titles, nth, width, height)?;
            composite_overlay(&overlay, &mut bgra, width, height);
        }
        Some(VideoFrameData {
            width,
            height,
            bgra,
        })
    }

    /// The decoder for `video`; it is opened again to go back to the file's own colours.
    fn decoder(&mut self, video: &VideoFile) -> Option<&mut dyn VideoDecoder> {
        let usable = |open: &VideoFile| {
            open.path == video.path && (video.matrix.is_some() || open.matrix.is_none())
        };
        if !self.video.as_ref().is_some_and(|(open, _)| usable(open)) {
            self.video = None;
            let opened = VideoFile {
                path: video.path.clone(),
                matrix: None,
            };
            self.video = Some((opened, self.open(&video.path).ok()?));
        }
        let (open, decoder) = self.video.as_mut()?;
        if let Some(matrix) = video.matrix.filter(|_| open.matrix != video.matrix) {
            decoder
                .set_input_matrix(matrix.color_space, matrix.color_range)
                .ok()?;
            open.matrix = video.matrix;
        }
        Some(decoder.as_mut())
    }

    fn open(&self, path: &Path) -> Result<Box<dyn VideoDecoder>, VideoDecodeError> {
        let spec = path.to_string_lossy();
        if is_dummy_video(&spec) {
            return Ok(Box::new(DummyVideoDecoder::from_spec(&spec)?));
        }
        self.decoders.open(path)
    }

    fn small(
        &mut self,
        video: &VideoFile,
        request: VideoFrameRequest,
        titles: Option<&Titles>,
        waiting: &StillWaiting,
    ) -> Result<SmallFrames, u64> {
        let mut out = SmallFrames {
            width: 0,
            height: 0,
            pixels: Vec::new(),
        };
        for (nth, frame) in request.frames().enumerate() {
            if !waiting() {
                return Err(frame);
            }
            let picture = self.picture(video, frame, titles, nth).ok_or(frame)?;
            let shrunk = shrink_frame(
                &picture.bgra,
                i32::try_from(picture.width).map_err(|_| frame)?,
                i32::try_from(picture.height).map_err(|_| frame)?,
                picture.width as usize * 4,
                i32::try_from(request.max_edge).unwrap_or(i32::MAX),
                request.luma,
            );
            out.width = shrunk.width.unsigned_abs();
            out.height = shrunk.height.unsigned_abs();
            out.pixels.push(shrunk.bytes);
        }
        Ok(out)
    }

    fn overlay(
        &mut self,
        titles: &Titles,
        nth: usize,
        width: u32,
        height: u32,
    ) -> Option<OverlayFrame> {
        let prepared = match self.titles.take() {
            Some(prepared) if prepared.script == titles.script && prepared.look == titles.look => {
                prepared
            }
            earlier => {
                let mut renderer = match earlier {
                    Some(earlier) if earlier.look == titles.look => earlier.renderer,
                    _ => {
                        let mut renderer = titles.look.renderers.create().ok()?;
                        for font in &titles.look.fonts {
                            renderer.add_memory_font(&font.family, &font.bytes);
                        }
                        renderer
                    }
                };
                renderer.set_script(&titles.script).ok()?;
                PreparedTitles {
                    script: Arc::clone(&titles.script),
                    look: titles.look.clone(),
                    renderer,
                    drawn: None,
                }
            }
        };
        let prepared = self.titles.insert(prepared);
        let renderer = &mut prepared.renderer;
        renderer
            .configure(&SubtitleRenderConfig {
                frame_width: width,
                frame_height: height,
                storage_width: width,
                storage_height: height,
                ..SubtitleRenderConfig::default()
            })
            .ok()?;
        let stride = usize::try_from(width).ok()?.checked_mul(4)?;
        let mut pixels = vec![0; stride.checked_mul(usize::try_from(height).ok()?)?];
        let status = renderer
            .render_into(
                *titles.times_ms.get(nth)?,
                None,
                &mut SubtitleSurface {
                    width,
                    height,
                    stride_bytes: stride,
                    rgba8_premul: &mut pixels,
                },
            )
            .ok()?;
        let bounds = match status {
            SubtitleRenderStatus::Rendered { drawn_bounds, .. } => Some(drawn_bounds),
            SubtitleRenderStatus::Empty { .. } => None,
            SubtitleRenderStatus::Unchanged => {
                let same_size =
                    |drawn: &&OverlayFrame| drawn.width == width && drawn.height == height;
                if let Some(drawn) = prepared.drawn.as_ref().filter(same_size) {
                    return Some(drawn.clone());
                }
                None
            }
        }
        .filter(|bounds| bounds.width > 0 && bounds.height > 0);
        for pixel in pixels.as_chunks_mut::<4>().0 {
            pixel.swap(0, 2);
        }
        let overlay = OverlayFrame {
            width,
            height,
            stride,
            pixels,
            empty: bounds.is_none(),
            bounds: bounds.map(|bounds| PixelRect {
                x: bounds.x as i32,
                y: bounds.y as i32,
                width: bounds.width as i32,
                height: bounds.height as i32,
            }),
        };
        prepared.drawn = Some(overlay.clone());
        Some(overlay)
    }
}

fn packed(mut rows: Vec<u8>, width: u32, height: u32, stride: usize) -> Option<Vec<u8>> {
    let row = usize::try_from(width).ok()?.checked_mul(4)?;
    let height = usize::try_from(height).ok()?;
    let total = row.checked_mul(height)?;
    if stride == row {
        if rows.len() < total {
            return None;
        }
        rows.truncate(total);
        return Some(rows);
    }
    let mut out = Vec::with_capacity(total);
    for y in 0..height {
        let start = y.checked_mul(stride)?;
        out.extend_from_slice(rows.get(start..start.checked_add(row)?)?);
    }
    Some(out)
}

fn run_burn_clip_job(
    request: &BurnClipRequest,
    clips_dir: PathBuf,
    renderer_name: &str,
    mode: BurnModeChoice,
    exact: Option<ExactBurnVideo>,
    decoders: Arc<dyn VideoDecoderFactory>,
    cancel: &AtomicBool,
) -> ApiResult {
    let ff = find_ffmpeg(None, None)
        .map_err(|e| Box::new(ApiError::new(api_errors::UNAVAILABLE, e.to_string())))?;
    let store = ClipStore::new(clips_dir);
    if mode == BurnModeChoice::Fast {
        return execute_burn_clip_fast(request, &store, &ff, Some(cancel), |_| {});
    }
    let exact = exact.ok_or_else(|| {
        Box::new(ApiError::new(
            api_errors::UNAVAILABLE,
            "Exact-parity burn requires an active video decoder.",
        ))
    })?;
    let spec = exact.video.path.to_string_lossy();
    let mut decoder: Box<dyn VideoDecoder> = if is_dummy_video(&spec) {
        Box::new(
            DummyVideoDecoder::from_spec(&spec)
                .map_err(|e| Box::new(ApiError::new(api_errors::UNAVAILABLE, format!("{e:?}"))))?,
        )
    } else {
        decoders
            .open(&exact.video.path)
            .map_err(|e| Box::new(ApiError::new(api_errors::UNAVAILABLE, format!("{e:?}"))))?
    };
    if let Some(matrix) = exact.video.matrix {
        let _ = decoder.set_input_matrix(matrix.color_space, matrix.color_range);
    }
    let mut renderer = exact
        .look
        .renderers
        .create()
        .map_err(|e| Box::new(ApiError::new(api_errors::UNAVAILABLE, e.to_string())))?;
    for font in &exact.look.fonts {
        renderer.add_memory_font(&font.family, &font.bytes);
    }
    for font in &request.fonts {
        if let Some(bytes) = &font.bytes {
            let shared: Arc<[u8]> = Arc::from(bytes.as_slice());
            renderer.add_memory_font(&font.name, &shared);
        }
    }
    renderer
        .set_script(&request.ass_bytes)
        .map_err(|e| Box::new(ApiError::new(api_errors::UNAVAILABLE, e.to_string())))?;

    let frames = exact.frames;
    let width = exact.width;
    let height = exact.height;
    let stride = (width as usize) * 4;
    let mut rows = Vec::new();
    let mut overlay_pixels = vec![0u8; stride * (height as usize)];
    let mut last_overlay: Option<OverlayFrame> = None;
    let mut cached_source: Option<(u64, u32, u32, Vec<u8>)> = None;

    execute_burn_clip_exact(
        request,
        &store,
        &ff,
        renderer_name,
        width,
        height,
        exact.fps_num,
        exact.fps_den,
        move |idx, out_buf| {
            let Some(&(frame_no, pts_ms)) = frames.get(idx) else {
                return Ok(false);
            };
            let (fw, fh, mut bgra) = match &cached_source {
                Some((cached_no, cw, ch, bytes)) if *cached_no == frame_no => {
                    (*cw, *ch, bytes.clone())
                }
                _ => {
                    rows.clear();
                    let (dw, dh, dstride) = decoder
                        .decode_bgra(i64::try_from(frame_no).unwrap_or(i64::MAX), &mut rows)
                        .map_err(|e| {
                            FfmpegError::InvalidInput(format!("Video decode failed: {e:?}"))
                        })?;
                    let decoded =
                        packed(std::mem::take(&mut rows), dw, dh, dstride).ok_or_else(|| {
                            FfmpegError::InvalidInput("Decoded frame buffer malformed.".to_owned())
                        })?;
                    cached_source = Some((frame_no, dw, dh, decoded.clone()));
                    (dw, dh, decoded)
                }
            };

            renderer
                .configure(&SubtitleRenderConfig {
                    frame_width: fw,
                    frame_height: fh,
                    storage_width: fw,
                    storage_height: fh,
                    ..SubtitleRenderConfig::default()
                })
                .map_err(|e| FfmpegError::InvalidInput(e.to_string()))?;
            let f_stride = (fw as usize) * 4;
            let needed = f_stride * (fh as usize);
            if overlay_pixels.len() != needed {
                overlay_pixels.resize(needed, 0);
            } else {
                overlay_pixels.fill(0);
            }
            let status = renderer
                .render_into(
                    pts_ms,
                    None,
                    &mut SubtitleSurface {
                        width: fw,
                        height: fh,
                        stride_bytes: f_stride,
                        rgba8_premul: &mut overlay_pixels,
                    },
                )
                .map_err(|e| FfmpegError::InvalidInput(e.to_string()))?;
            let overlay = match status {
                SubtitleRenderStatus::Rendered { drawn_bounds, .. }
                    if drawn_bounds.width > 0 && drawn_bounds.height > 0 =>
                {
                    let mut bgra_overlay = overlay_pixels.clone();
                    for pixel in bgra_overlay.as_chunks_mut::<4>().0 {
                        pixel.swap(0, 2);
                    }
                    let frame = OverlayFrame {
                        width: fw,
                        height: fh,
                        stride: f_stride,
                        pixels: bgra_overlay,
                        empty: false,
                        bounds: Some(PixelRect {
                            x: drawn_bounds.x as i32,
                            y: drawn_bounds.y as i32,
                            width: drawn_bounds.width as i32,
                            height: drawn_bounds.height as i32,
                        }),
                    };
                    last_overlay = Some(frame.clone());
                    Some(frame)
                }
                SubtitleRenderStatus::Unchanged => last_overlay
                    .as_ref()
                    .filter(|o| o.width == fw && o.height == fh)
                    .cloned(),
                _ => {
                    last_overlay = None;
                    None
                }
            };
            if let Some(overlay) = overlay {
                composite_overlay(&overlay, &mut bgra, fw, fh);
            }
            out_buf.extend_from_slice(&bgra);
            Ok(true)
        },
        Some(cancel),
        |_| {},
    )
}

fn run_hss_template_eval(
    source: &[u8],
    file_path: &Path,
    includes: &PreloadedIncludes,
    generators: &LineGenerators,
) -> HssTemplateEvalOutcome {
    let parsed = parse_hss(source);
    let root_path = file_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("untitled.hss");
    let options = CompileOptions {
        app_version: env!("CARGO_PKG_VERSION"),
        root_path,
        ..CompileOptions::default()
    };
    generators.run(file_path, |provider| {
        match compile_to_ass(&parsed.document, Some(includes), provider, &options) {
            Ok(compiled) => {
                let ass_doc = SubtitleDocument::new(load_ass(&compiled.ass_bytes).document);
                let mut diagnostics = Vec::new();
                for d in compiled.diagnostics {
                    let severity = match d.severity {
                        hikari_hss::HssSeverity::Error => CheckSeverity::Error,
                        hikari_hss::HssSeverity::Warning => CheckSeverity::Warning,
                        hikari_hss::HssSeverity::Info => CheckSeverity::Info,
                    };
                    diagnostics.push(CheckDiagnostic {
                        line: d.pos.line,
                        column: d.pos.column,
                        severity,
                        code: "template_compile".to_owned(),
                        message: format!("{:?}", d.kind),
                        excerpt: None,
                    });
                }
                let not_run_blocks: Vec<String> = compiled
                    .not_run
                    .iter()
                    .map(|block| block.as_str().to_owned())
                    .collect();
                let has_errors = diagnostics
                    .iter()
                    .any(|d| d.severity == CheckSeverity::Error);
                HssTemplateEvalOutcome::Evaluated {
                    compiled_lines: ass_doc.lines().count(),
                    diagnostics,
                    not_run_blocks,
                    valid: !has_errors,
                }
            }
            Err(hikari_hss::CompileError::Generator {
                failure: hikari_hss::GeneratorFailure::LuaNotAllowed,
                ..
            }) => HssTemplateEvalOutcome::Untrusted,
            Err(err) => HssTemplateEvalOutcome::Evaluated {
                compiled_lines: 0,
                diagnostics: vec![CheckDiagnostic {
                    line: 1,
                    column: 1,
                    severity: CheckSeverity::Error,
                    code: "generator_error".to_owned(),
                    message: format!("{err:?}"),
                    excerpt: None,
                }],
                not_run_blocks: Vec::new(),
                valid: false,
            },
        }
    })
}

fn run_hss_karaoke_preview(
    source: &[u8],
    file_path: &Path,
    includes: &PreloadedIncludes,
    generators: &LineGenerators,
    block_id: Option<&HssId>,
) -> HssTemplatePreviewOutcome {
    let parsed = parse_hss(source);
    let root_path = file_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("untitled.hss");
    let options = CompileOptions {
        app_version: env!("CARGO_PKG_VERSION"),
        root_path,
        ..CompileOptions::default()
    };
    generators.run(file_path, |provider| {
        match compile_to_ass(&parsed.document, Some(includes), provider, &options) {
            Ok(compiled) => {
                let ass_doc = SubtitleDocument::new(load_ass(&compiled.ass_bytes).document);
                let matched: Vec<hikari_subtitle::Line> = ass_doc
                    .lines()
                    .zip(&compiled.sources)
                    .filter(|(_, src)| {
                        !src.is_for_aegisub && block_id.is_none_or(|bid| &src.block == bid)
                    })
                    .map(|(line, _)| (**line).clone())
                    .collect();
                HssTemplatePreviewOutcome::Lines(matched)
            }
            Err(hikari_hss::CompileError::Generator {
                failure: hikari_hss::GeneratorFailure::LuaNotAllowed,
                ..
            }) => HssTemplatePreviewOutcome::Untrusted,
            Err(err) => HssTemplatePreviewOutcome::Failed(format!("{err:?}")),
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_call_keeps_its_aligner_run_and_its_frame_whatever_changes_meanwhile() {
        let wanted = |start_ms| Wanted::Align {
            request: AlignRequest {
                start_ms,
                ..AlignRequest::default()
            },
            audio: None,
        };
        let mut slow = SlowWork::default();
        assert!(slow.ask(wanted(0)).is_none());
        let run = slow.take_missing().unwrap();
        slow.give(run, Done::Align(AlignResult::default()));

        assert!(matches!(slow.ask(wanted(500)), Some(Done::Align(_))));
        assert!(slow.take_missing().is_none());
        assert_eq!([7, 8].map(|now| slow.frame_shown(|| now)), [7, 7]);
    }

    #[test]
    fn packed_truncates_slack_bytes_when_stride_matches_row() {
        let mut raw = vec![0xAAu8; 4 * 2 * 4 + 16];
        raw[0] = 0x11;
        let out = packed(raw, 4, 2, 16).unwrap();
        assert_eq!(out.len(), 32);
        assert_eq!(out[0], 0x11);
    }
}
