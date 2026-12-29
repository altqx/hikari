use crate::decode_path::{AutomationPathContext, decode_automation_path};
use crate::extents_cache::TextMeasurePort;
use crate::frame_times::AegisubFrameTimes;
use crate::frequency_peaks::{AudioPcmSource, FrequencyPeaks, legacy_frequency_peaks};
use crate::script_resolution::Resolution;
use hikari_lua_protocol::{HostService, HostServiceReply, HostServiceRequest};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct VideoSize {
    pub width: i32,
    pub height: i32,
    pub ar_x: i32,
    pub ar_y: i32,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct VideoFrame {
    pub width: i32,
    pub height: i32,
    pub bgra: Vec<u8>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ProjectProperties {
    pub video_frame_shown: i64,
    pub audio_file: String,
    pub video_file: String,
    pub video_setup: VideoSetup,
}

#[derive(Debug, Clone, PartialEq)]
pub struct VideoSetup {
    pub keyframes_file: String,
    pub timecodes_file: String,
    pub zoom: f64,
}

impl Default for VideoSetup {
    fn default() -> Self {
        Self {
            keyframes_file: String::new(),
            timecodes_file: String::new(),
            zoom: 1.0,
        }
    }
}

/// The sound `FrequencyPeaks` measures.
#[derive(Clone, Default)]
pub enum PeakAudio {
    #[default]
    None,
    /// The audio is still being opened.
    Opening,
    Ready(Arc<dyn AudioPcmSource>),
}

pub type PeakWork = Box<dyn FnOnce() -> FrequencyPeaks + Send>;

pub trait MacroMediaPort {
    fn frame_from_ms(&self, ms: i64) -> Option<i64>;
    fn ms_from_frame(&self, frame: i64) -> Option<i64>;
    fn frame_times(&self) -> Option<AegisubFrameTimes>;
    fn video_size(&self) -> Option<VideoSize>;
    fn keyframes(&self) -> Option<Vec<i64>>;
    fn frame(
        &mut self,
        frame: i64,
        with_subtitles: bool,
        reply: Box<dyn FnOnce(Option<VideoFrame>)>,
    );
    fn audio_selection(&self) -> Option<(i64, i64)>;
    fn project(&self) -> Option<ProjectProperties>;
    fn file_name(&self) -> Option<String>;
    fn peak_audio(&self) -> PeakAudio {
        PeakAudio::None
    }
    /// Does `work`, which can take seconds for a long range, and hands on what it finds.
    fn measure_peaks(&mut self, work: PeakWork, reply: Box<dyn FnOnce(FrequencyPeaks)>) {
        reply(work());
    }
}

pub trait ClipboardPort {
    fn text(&self) -> String;
    fn set_text(&mut self, text: &str) -> bool;
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum FilePickerMode {
    #[default]
    Open,
    OpenMultiple,
    Save,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FilePickerRequest {
    pub mode: FilePickerMode,
    pub title: String,
    pub dir: String,
    pub file: String,
    pub wildcard: String,
    pub must_exist: bool,
    pub prompt_overwrite: bool,
    pub script: String,
}

impl Default for FilePickerRequest {
    fn default() -> Self {
        Self {
            mode: FilePickerMode::Open,
            title: String::new(),
            dir: String::new(),
            file: String::new(),
            wildcard: String::new(),
            must_exist: true,
            prompt_overwrite: true,
            script: String::new(),
        }
    }
}

pub trait FilePickerPort {
    fn pick(&mut self, request: FilePickerRequest, reply: Box<dyn FnOnce(Option<Vec<String>>)>);
    fn withdraw(&mut self);
}

pub trait EditorPort {
    fn selection(&self) -> Option<(i64, i64)>;
    fn set_selection(&mut self, start: i64, end: i64);
    fn modified(&self) -> bool;
    fn set_status_text(&mut self, text: &str);
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ScriptResolutionRequest {
    pub script: String,
    pub written: Resolution,
}

pub trait ScriptResolutionPort {
    fn resolve(
        &mut self,
        request: ScriptResolutionRequest,
        reply: Box<dyn FnOnce(Option<Resolution>)>,
    );
    fn withdraw(&mut self);
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct GlyphStyle {
    pub family: String,
    pub size: f64,
    pub scale_x: f64,
    pub scale_y: f64,
    pub spacing: f64,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strike_out: bool,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct GlyphOutline {
    pub drawing: String,
    pub width: f64,
    pub height: f64,
    pub ascent: f64,
    pub descent: f64,
}

pub trait GlyphOutlinePort {
    fn outline(&mut self, style: &GlyphStyle, text: &str) -> Option<GlyphOutline>;
}

/// Transport seam for spawning and talking to `hikari-lua-helper` over framed IPC.
pub trait HelperTransport {
    fn send_request(&mut self, payload: &[u8]) -> Result<(), String>;
    fn cancel(&mut self);
    fn force_stop(&mut self);
}

const HELD_FRAMES: usize = 2;

struct HeldFrame {
    script: String,
    run: u64,
    number: i64,
    with_subtitles: bool,
    frame: Arc<VideoFrame>,
}

type Question = Rc<()>;

fn close_question(open: &mut Option<Question>, asked: &Question) -> bool {
    open.take_if(|question| Rc::ptr_eq(question, asked))
        .is_some()
}

#[derive(Default)]
struct RouterState {
    open_picker: Option<Question>,
    open_resolution: Option<Question>,
    frames: Vec<HeldFrame>,
}

/// What a router keeps between requests: open questions and the last frames.
#[derive(Clone, Default)]
pub struct RouterMemory(Rc<RefCell<RouterState>>);

impl RouterMemory {
    /// Forgets the frames; an answer to a question that is still open is then ignored.
    pub fn withdraw(&self) {
        *self.0.borrow_mut() = RouterState::default();
    }
}

type PathContextFn<'a> = Box<dyn Fn() -> AutomationPathContext + 'a>;
type TranslateFn<'a> = Box<dyn Fn(&str) -> String + 'a>;

pub struct AutomationServiceRouter<'a> {
    media: Option<&'a mut dyn MacroMediaPort>,
    clipboard: Option<&'a mut dyn ClipboardPort>,
    measure: Option<&'a mut dyn TextMeasurePort>,
    picker: Option<&'a mut dyn FilePickerPort>,
    editor: Option<&'a mut dyn EditorPort>,
    resolution: Option<&'a mut dyn ScriptResolutionPort>,
    glyphs: Option<&'a mut dyn GlyphOutlinePort>,
    paths: Option<PathContextFn<'a>>,
    translate: Option<TranslateFn<'a>>,
    state: Rc<RefCell<RouterState>>,
}

impl Default for AutomationServiceRouter<'_> {
    fn default() -> Self {
        Self::new()
    }
}

fn integer(request: &HostServiceRequest, index: usize) -> i64 {
    request.integers.get(index).copied().unwrap_or(0)
}

fn string(request: &HostServiceRequest, index: usize) -> &str {
    request.strings.get(index).map_or("", String::as_str)
}

fn integers_reply(values: Vec<i64>) -> HostServiceReply {
    HostServiceReply {
        integers: values,
        ..HostServiceReply::ok()
    }
}

fn strings_reply(values: Vec<String>) -> HostServiceReply {
    HostServiceReply {
        strings: values,
        ..HostServiceReply::ok()
    }
}

impl<'a> AutomationServiceRouter<'a> {
    pub fn new() -> Self {
        Self::with_memory(&RouterMemory::default())
    }

    pub fn with_memory(memory: &RouterMemory) -> Self {
        Self {
            media: None,
            clipboard: None,
            measure: None,
            picker: None,
            editor: None,
            resolution: None,
            glyphs: None,
            paths: None,
            translate: None,
            state: Rc::clone(&memory.0),
        }
    }

    pub fn set_media(&mut self, port: Option<&'a mut dyn MacroMediaPort>) {
        self.media = port;
    }

    pub fn set_clipboard(&mut self, port: Option<&'a mut dyn ClipboardPort>) {
        self.clipboard = port;
    }

    pub fn set_text_measure(&mut self, port: Option<&'a mut dyn TextMeasurePort>) {
        self.measure = port;
    }

    pub fn set_file_picker(&mut self, port: Option<&'a mut dyn FilePickerPort>) {
        self.picker = port;
    }

    pub fn set_editor(&mut self, port: Option<&'a mut dyn EditorPort>) {
        self.editor = port;
    }

    pub fn set_script_resolution(&mut self, port: Option<&'a mut dyn ScriptResolutionPort>) {
        self.resolution = port;
    }

    pub fn set_glyph_outlines(&mut self, port: Option<&'a mut dyn GlyphOutlinePort>) {
        self.glyphs = port;
    }

    pub fn set_path_context(&mut self, context: impl Fn() -> AutomationPathContext + 'a) {
        self.paths = Some(Box::new(context));
    }

    pub fn set_translation(&mut self, translate: impl Fn(&str) -> String + 'a) {
        self.translate = Some(Box::new(translate));
    }

    pub fn handle(
        &mut self,
        request: &HostServiceRequest,
        reply: Box<dyn FnOnce(HostServiceReply)>,
    ) {
        match request.service {
            HostService::FrameFromMs | HostService::MsFromFrame => {
                let times = self.media.as_deref().and_then(|m| m.frame_times());
                let Some(times) = times else {
                    reply(HostServiceReply::unavailable());
                    return;
                };
                let value = if request.service == HostService::FrameFromMs {
                    times.frame_from_ms(integer(request, 0))
                } else {
                    times.ms_from_frame(integer(request, 0))
                };
                reply(integers_reply(vec![value]));
            }
            HostService::VideoSize => {
                let size = self.media.as_deref().and_then(|m| m.video_size());
                match size {
                    Some(v) => reply(integers_reply(vec![
                        i64::from(v.width),
                        i64::from(v.height),
                        i64::from(v.ar_x),
                        i64::from(v.ar_y),
                    ])),
                    None => reply(HostServiceReply::unavailable()),
                }
            }
            HostService::Keyframes => {
                let keys = self.media.as_deref().and_then(|m| m.keyframes());
                match keys {
                    Some(v) => reply(integers_reply(v)),
                    None => reply(HostServiceReply::unavailable()),
                }
            }
            HostService::FrameTimes => {
                let times = self.media.as_deref().and_then(|m| m.frame_times());
                let Some(times) = times else {
                    reply(HostServiceReply::unavailable());
                    return;
                };
                let tc = times.timecodes();
                let mut ints = Vec::with_capacity(2 + tc.starts_ms.len());
                ints.push(tc.numerator);
                ints.push(tc.last);
                ints.extend(tc.starts_ms);
                reply(integers_reply(ints));
            }
            HostService::Frame | HostService::FrameSize | HostService::FramePixel => {
                if self.media.is_none() {
                    reply(HostServiceReply::unavailable());
                    return;
                }
                let service = request.service;
                let x = integer(request, 2);
                let y = integer(request, 3);
                self.frame_for(
                    request,
                    Box::new(move |frame| {
                        let Some(f) = frame else {
                            reply(HostServiceReply::unavailable());
                            return;
                        };
                        if service != HostService::FramePixel {
                            let mut out =
                                integers_reply(vec![i64::from(f.width), i64::from(f.height)]);
                            if service == HostService::Frame {
                                out.pixels = f.bgra.clone();
                            }
                            reply(out);
                            return;
                        }
                        let expected_bytes = (f.width as usize)
                            .saturating_mul(f.height as usize)
                            .saturating_mul(4);
                        if x < 0
                            || y < 0
                            || x >= i64::from(f.width)
                            || y >= i64::from(f.height)
                            || f.bgra.len() != expected_bytes
                        {
                            reply(HostServiceReply::unavailable());
                            return;
                        }
                        let offset = ((y as usize) * (f.width as usize) + (x as usize)) * 4;
                        reply(integers_reply(vec![
                            i64::from(f.bgra[offset]),
                            i64::from(f.bgra[offset + 1]),
                            i64::from(f.bgra[offset + 2]),
                        ]));
                    }),
                );
            }
            HostService::AudioSelection => {
                let sel = self.media.as_deref().and_then(|m| m.audio_selection());
                match sel {
                    Some((start, end)) => reply(integers_reply(vec![start, end])),
                    None => reply(HostServiceReply::unavailable()),
                }
            }
            HostService::ProjectProperties => {
                let props = self.media.as_deref().and_then(|m| m.project());
                let Some(v) = props else {
                    reply(HostServiceReply::unavailable());
                    return;
                };
                let mut out = integers_reply(vec![v.video_frame_shown]);
                out.strings = vec![v.audio_file, v.video_file];
                out.strings
                    .extend([v.video_setup.keyframes_file, v.video_setup.timecodes_file]);
                out.numbers.push(v.video_setup.zoom);
                reply(out);
            }
            HostService::FileName => {
                let name = self.media.as_deref().and_then(|m| m.file_name());
                match name {
                    Some(v) => reply(strings_reply(vec![v])),
                    None => reply(HostServiceReply::unavailable()),
                }
            }
            HostService::TextExtents => {
                let extents = self
                    .measure
                    .as_deref_mut()
                    .and_then(|m| m.measure(&request.style, string(request, 0)));
                let Some(v) = extents else {
                    reply(HostServiceReply::unavailable());
                    return;
                };
                let mut out = HostServiceReply::ok();
                out.numbers = vec![v.width, v.height, v.descent, v.ext_lead];
                reply(out);
            }
            HostService::TextExtentsMany => {
                let Some(measure) = self.measure.as_deref_mut() else {
                    reply(HostServiceReply::unavailable());
                    return;
                };
                let mut out = HostServiceReply::ok();
                for entry in measure.measure_many(&request.style, &request.strings) {
                    out.integers.push(i64::from(entry.is_some()));
                    let e = entry.unwrap_or_default();
                    out.numbers
                        .extend([e.width, e.height, e.descent, e.ext_lead]);
                }
                reply(out);
            }
            HostService::TextOutline => {
                let Some(glyphs) = self.glyphs.as_deref_mut() else {
                    reply(HostServiceReply::unavailable());
                    return;
                };
                if request.style.len() < 5 {
                    reply(HostServiceReply::unavailable());
                    return;
                }
                let parse_f64 =
                    |i: usize| request.style[i].trim_start().parse::<f64>().unwrap_or(0.0);
                let style = GlyphStyle {
                    family: request.style[0].clone(),
                    size: parse_f64(1),
                    scale_x: parse_f64(2) * 100.0,
                    scale_y: parse_f64(3) * 100.0,
                    spacing: parse_f64(4),
                    bold: integer(request, 0) != 0,
                    italic: integer(request, 1) != 0,
                    underline: integer(request, 2) != 0,
                    strike_out: integer(request, 3) != 0,
                };
                let Some(outline) = glyphs.outline(&style, string(request, 0)) else {
                    reply(HostServiceReply::unavailable());
                    return;
                };
                let mut out = strings_reply(vec![outline.drawing]);
                out.numbers = vec![
                    outline.width,
                    outline.height,
                    outline.ascent,
                    outline.descent,
                ];
                reply(out);
            }
            HostService::ClipboardGet => match self.clipboard.as_deref() {
                Some(clip) => reply(strings_reply(vec![clip.text()])),
                None => reply(HostServiceReply::unavailable()),
            },
            HostService::ClipboardSet => match self.clipboard.as_deref_mut() {
                Some(clip) => reply(integers_reply(vec![i64::from(
                    clip.set_text(string(request, 0)),
                )])),
                None => reply(HostServiceReply::unavailable()),
            },
            HostService::OpenFiles | HostService::SaveFile => {
                let already_open = self.state.borrow().open_picker.is_some();
                let Some(picker) = self.picker.as_deref_mut() else {
                    reply(HostServiceReply::unavailable());
                    return;
                };
                if already_open {
                    reply(HostServiceReply::unavailable());
                    return;
                }
                let mode = if request.service == HostService::SaveFile {
                    FilePickerMode::Save
                } else if integer(request, 0) != 0 {
                    FilePickerMode::OpenMultiple
                } else {
                    FilePickerMode::Open
                };
                let mut picker_req = FilePickerRequest {
                    mode,
                    title: string(request, 0).to_owned(),
                    dir: string(request, 1).to_owned(),
                    file: string(request, 2).to_owned(),
                    wildcard: string(request, 3).to_owned(),
                    script: request.script.clone(),
                    ..FilePickerRequest::default()
                };
                if request.service == HostService::SaveFile {
                    picker_req.prompt_overwrite = integer(request, 0) != 0;
                } else {
                    picker_req.must_exist = integer(request, 1) != 0;
                }
                let asked = Question::default();
                self.state.borrow_mut().open_picker = Some(Rc::clone(&asked));
                let state = Rc::clone(&self.state);
                picker.pick(
                    picker_req,
                    Box::new(move |paths| {
                        if !close_question(&mut state.borrow_mut().open_picker, &asked) {
                            return;
                        }
                        match paths {
                            Some(p) if !p.is_empty() => reply(strings_reply(p)),
                            _ => reply(HostServiceReply::unavailable()),
                        }
                    }),
                );
            }
            HostService::StatusText => {
                let Some(editor) = self.editor.as_deref_mut() else {
                    reply(HostServiceReply::unavailable());
                    return;
                };
                editor.set_status_text(string(request, 0));
                reply(HostServiceReply::ok());
            }
            HostService::DecodePath => {
                let ctx = self
                    .paths
                    .as_deref()
                    .map_or_else(AutomationPathContext::default, |f| f());
                reply(strings_reply(vec![decode_automation_path(
                    string(request, 0),
                    &ctx,
                )]));
            }
            HostService::EditorCursor | HostService::EditorSelection => {
                let sel = self.editor.as_deref().and_then(|e| e.selection());
                let Some((start, end)) = sel else {
                    reply(HostServiceReply::unavailable());
                    return;
                };
                if request.service == HostService::EditorCursor {
                    reply(integers_reply(vec![start]));
                } else {
                    reply(integers_reply(vec![start, end]));
                }
            }
            HostService::SetEditorCursor | HostService::SetEditorSelection => {
                let Some(editor) = self.editor.as_deref_mut() else {
                    reply(HostServiceReply::unavailable());
                    return;
                };
                let start = integer(request, 0);
                let end = if request.service == HostService::SetEditorCursor {
                    start
                } else {
                    integer(request, 1)
                };
                editor.set_selection(start, end);
                reply(HostServiceReply::ok());
            }
            HostService::EditorModified => match self.editor.as_deref() {
                Some(editor) => reply(integers_reply(vec![i64::from(editor.modified())])),
                None => reply(HostServiceReply::unavailable()),
            },
            HostService::FrequencyPeaks => {
                let Some(media) = self.media.as_deref_mut() else {
                    reply(HostServiceReply::unavailable());
                    return;
                };
                match media.peak_audio() {
                    PeakAudio::None => reply(HostServiceReply::unavailable()),
                    PeakAudio::Opening => reply(integers_reply(vec![1])),
                    PeakAudio::Ready(audio) => {
                        let [start, end] = [0, 1].map(|at| integer(request, at));
                        let [lowest, highest, peek] =
                            [2, 3, 4].map(|at| integer(request, at) as i32);
                        if start < 0 || end < 0 || start >= end {
                            return reply(integers_reply(vec![0]));
                        }
                        let work = move || {
                            legacy_frequency_peaks(
                                audio.as_ref(),
                                start,
                                end,
                                lowest,
                                highest,
                                peek,
                            )
                        };
                        media.measure_peaks(
                            Box::new(work),
                            Box::new(move |peaks| {
                                let mut out = integers_reply(vec![0]);
                                out.integers.extend(peaks.times.into_iter().map(i64::from));
                                out.numbers
                                    .extend(peaks.intensities.into_iter().map(f64::from));
                                reply(out);
                            }),
                        );
                    }
                }
            }
            HostService::Gettext => match self.translate.as_deref() {
                Some(translate) => reply(strings_reply(vec![translate(string(request, 0))])),
                None => reply(HostServiceReply::unavailable()),
            },
            HostService::ScriptResolution => {
                let already_open = self.state.borrow().open_resolution.is_some();
                let Some(port) = self.resolution.as_deref_mut() else {
                    reply(HostServiceReply::unavailable());
                    return;
                };
                if already_open {
                    reply(HostServiceReply::unavailable());
                    return;
                }
                let q = ScriptResolutionRequest {
                    script: request.script.clone(),
                    written: Resolution {
                        width: integer(request, 0) as i32,
                        height: integer(request, 1) as i32,
                    },
                };
                let asked = Question::default();
                self.state.borrow_mut().open_resolution = Some(Rc::clone(&asked));
                let state = Rc::clone(&self.state);
                port.resolve(
                    q,
                    Box::new(move |chosen| {
                        if !close_question(&mut state.borrow_mut().open_resolution, &asked) {
                            return;
                        }
                        match chosen {
                            Some(res) if res.width >= 1 && res.height >= 1 => {
                                reply(integers_reply(vec![
                                    i64::from(res.width),
                                    i64::from(res.height),
                                ]));
                            }
                            _ => reply(HostServiceReply::unavailable()),
                        }
                    }),
                );
            }
        }
    }

    fn frame_for(
        &mut self,
        request: &HostServiceRequest,
        reply: Box<dyn FnOnce(Option<Arc<VideoFrame>>)>,
    ) {
        let number = integer(request, 0);
        let with_subtitles = integer(request, 1) != 0;
        {
            let mut guard = self.state.borrow_mut();
            guard
                .frames
                .retain(|h| h.script == request.script && h.run == request.run);
            if let Some(held) = guard
                .frames
                .iter()
                .find(|h| h.number == number && h.with_subtitles == with_subtitles)
            {
                let frame = Arc::clone(&held.frame);
                drop(guard);
                reply(Some(frame));
                return;
            }
        }
        let state = Rc::clone(&self.state);
        let script = request.script.clone();
        let run = request.run;
        if let Some(media) = self.media.as_deref_mut() {
            media.frame(
                number,
                with_subtitles,
                Box::new(move |decoded| {
                    let Some(frame) = decoded else {
                        reply(None);
                        return;
                    };
                    let arc = Arc::new(frame);
                    if run != 0 {
                        let mut guard = state.borrow_mut();
                        if guard.frames.len() >= HELD_FRAMES {
                            guard.frames.remove(0);
                        }
                        guard.frames.push(HeldFrame {
                            script,
                            run,
                            number,
                            with_subtitles,
                            frame: Arc::clone(&arc),
                        });
                    }
                    reply(Some(arc));
                }),
            );
        }
    }

    pub fn withdraw(&mut self) {
        let (withdraw_resolution, withdraw_picker) = {
            let mut guard = self.state.borrow_mut();
            guard.frames.clear();
            (
                guard.open_resolution.take().is_some(),
                guard.open_picker.take().is_some(),
            )
        };
        if withdraw_resolution && let Some(port) = self.resolution.as_deref_mut() {
            port.withdraw();
        }
        if withdraw_picker && let Some(port) = self.picker.as_deref_mut() {
            port.withdraw();
        }
    }
}
