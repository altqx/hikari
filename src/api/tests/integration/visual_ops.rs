use std::cell::RefCell;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use hikari_api::{
    AiReviewHost, Api, ApiHost, AttachedMotionTrack, Caller, DocumentHost, MediaHost, MotionHost,
    MotionTrackKind, OverlayFrame, PixelRect, ProjectHost, ProjectList, ProjectState, RenderHost,
    SettingInfo, SettingRefusal, SettingsHost, StagedFile, TypesetHost, VideoFrameData,
    WorkspaceDocument, errors,
};
use hikari_ass::load_ass;
use hikari_document::{ContentId, DocumentId, DocumentSession, Selection, SubtitleDocument};
use hikari_hss_session::open_hss;
use hikari_motion_data::Track as MotionTrack;
use hikari_seams::{TextExtents, TextMeasurePort, TextMeasureStyle};
use hikari_subtitle::LineId;
use hikari_visual_tools::{PerspectiveTextMeasure, PointF, PowerPin};
use serde_json::{Value, json};

static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(tag: &str) -> Self {
        let n = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "hikari-api-visual-{tag}-{}-{n}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        Self { path }
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn make_bmp_24(width: u32, height: u32, pixel_rgb: impl Fn(u32, u32) -> (u8, u8, u8)) -> Vec<u8> {
    let row_raw = (width as usize) * 3;
    let row_stride = (row_raw + 3) & !3;
    let img_size = row_stride * (height as usize);
    let file_size = 54 + img_size;
    let mut out = vec![0u8; file_size];
    out[0..2].copy_from_slice(b"BM");
    out[2..6].copy_from_slice(&(file_size as u32).to_le_bytes());
    out[10..14].copy_from_slice(&54u32.to_le_bytes());
    out[14..18].copy_from_slice(&40u32.to_le_bytes());
    out[18..22].copy_from_slice(&(width as i32).to_le_bytes());
    out[22..26].copy_from_slice(&(height as i32).to_le_bytes());
    out[26..28].copy_from_slice(&1u16.to_le_bytes());
    out[28..30].copy_from_slice(&24u16.to_le_bytes());
    out[34..38].copy_from_slice(&(img_size as u32).to_le_bytes());
    for y in 0..height {
        let dst_y = (height - 1 - y) as usize;
        let row_off = 54 + dst_y * row_stride;
        for x in 0..width {
            let (r, g, b) = pixel_rgb(x, y);
            let px = row_off + (x as usize) * 3;
            out[px] = b;
            out[px + 1] = g;
            out[px + 2] = r;
        }
    }
    out
}

struct FakeDocs {
    docs: HashMap<DocumentId, DocumentSession>,
    active: DocumentId,
    committed: Vec<DocumentId>,
}

impl FakeDocs {
    fn single(session: DocumentSession) -> Self {
        let id = DocumentId(1);
        let mut docs = HashMap::new();
        docs.insert(id, session);
        Self {
            docs,
            active: id,
            committed: Vec::new(),
        }
    }
}

impl DocumentHost for FakeDocs {
    fn documents(&self) -> Vec<WorkspaceDocument> {
        self.docs
            .keys()
            .map(|&id| WorkspaceDocument {
                id,
                title: format!("doc-{}.ass", id.0),
                path: None,
                plugin_format: None,
            })
            .collect()
    }

    fn editing_target(&self) -> Option<DocumentId> {
        Some(self.active)
    }

    fn session(&self, document: DocumentId) -> Option<&DocumentSession> {
        self.docs.get(&document)
    }

    fn session_mut(&mut self, document: DocumentId) -> Option<&mut DocumentSession> {
        self.docs.get_mut(&document)
    }

    fn select(&mut self, document: DocumentId, selection: Selection) -> bool {
        let Some(s) = self.docs.get_mut(&document) else {
            return false;
        };
        s.set_selection(selection);
        true
    }

    fn committed(&mut self, document: DocumentId) {
        self.committed.push(document);
    }
}

#[derive(Default)]
struct RecordingReview {
    edits: Vec<(DocumentId, String, ContentId)>,
}

impl AiReviewHost for RecordingReview {
    fn stage_file(&mut self, _file: StagedFile<'_>) {}
    fn staged(&self, _path: &str) -> Option<Vec<u8>> {
        None
    }

    fn record_document_edit(
        &mut self,
        document: DocumentId,
        _caller_id: &str,
        _caller_label: &str,
        name: &str,
        _before: &SubtitleDocument,
        previous: ContentId,
        _session: &DocumentSession,
    ) {
        self.edits.push((document, name.to_owned(), previous));
    }
}

struct FakeMedia {
    width: u32,
    height: u32,
    fps: f64,
    frames: HashMap<u64, Vec<u8>>,
    renderer: Option<String>,
}

impl MediaHost for FakeMedia {
    fn video_open(&self) -> bool {
        true
    }

    fn video_size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    fn video_fps(&self) -> Option<f64> {
        Some(self.fps)
    }

    fn subtitle_renderer(&self) -> Option<String> {
        self.renderer.clone()
    }

    fn frame_shown(&self) -> u64 {
        0
    }

    fn frame_from_ms(&self, ms: i64) -> Option<u64> {
        if ms < 0 {
            return None;
        }
        Some(((ms as f64) * self.fps / 1000.0).floor() as u64)
    }

    fn ms_from_frame(&self, frame: u64) -> Option<i64> {
        Some(((frame as f64) * 1000.0 / self.fps).round() as i64)
    }

    fn frame_bgra(&mut self, frame: u64, _with_subtitles: bool) -> Option<VideoFrameData> {
        let bgra = self.frames.get(&frame)?.clone();
        Some(VideoFrameData {
            width: self.width,
            height: self.height,
            bgra,
        })
    }
}

struct VariableRateMedia(Vec<i64>);

impl MediaHost for VariableRateMedia {
    fn video_open(&self) -> bool {
        true
    }

    fn video_size(&self) -> (u32, u32) {
        (1920, 1080)
    }

    fn video_fps(&self) -> Option<f64> {
        Some(25.0)
    }

    fn video_frame_count(&self) -> Option<u64> {
        Some(self.0.len() as u64)
    }

    fn ms_from_frame(&self, frame: u64) -> Option<i64> {
        self.0.get(frame as usize).copied()
    }

    fn frame_bgra(&mut self, _frame: u64, _with_subtitles: bool) -> Option<VideoFrameData> {
        None
    }
}

struct BoxRenderer {
    seen_resolutions: Vec<(u32, u32)>,
    seen_times: Vec<i64>,
}

impl BoxRenderer {
    fn new() -> Self {
        Self {
            seen_resolutions: Vec::new(),
            seen_times: Vec::new(),
        }
    }

    fn draw_doc(&self, doc: &SubtitleDocument, width: u32, height: u32) -> OverlayFrame {
        let stride = (width as usize) * 4;
        let mut pixels = vec![0u8; stride * (height as usize)];
        let mut rect_drawn: Option<PixelRect> = None;

        for line in doc.lines() {
            let text = String::from_utf8_lossy(&line.text);
            let rect = if text.contains("EDGE") {
                PixelRect {
                    x: (width as i32) - 50,
                    y: 40,
                    width: 50,
                    height: 30,
                }
            } else if text.contains("OTHER") {
                PixelRect {
                    x: 150,
                    y: 110,
                    width: 100,
                    height: 60,
                }
            } else if text.contains("EMPTY") {
                continue;
            } else {
                PixelRect {
                    x: 100,
                    y: 100,
                    width: 100,
                    height: 50,
                }
            };
            for y in rect.y.max(0)..(rect.y + rect.height).min(height as i32) {
                for x in rect.x.max(0)..(rect.x + rect.width).min(width as i32) {
                    let off = (y as usize) * stride + (x as usize) * 4;
                    pixels[off..off + 4].copy_from_slice(&[255, 255, 255, 255]);
                }
            }
            rect_drawn = Some(rect);
        }

        OverlayFrame {
            width,
            height,
            stride,
            pixels,
            empty: rect_drawn.is_none(),
            bounds: rect_drawn,
        }
    }
}

impl RenderHost for BoxRenderer {
    fn render(
        &mut self,
        _document: DocumentId,
        subtitle_doc: &SubtitleDocument,
        _frame: u64,
        width: u32,
        height: u32,
    ) -> Option<OverlayFrame> {
        self.seen_resolutions.push((width, height));
        Some(self.draw_doc(subtitle_doc, width, height))
    }

    fn render_at_time(
        &mut self,
        _document: DocumentId,
        subtitle_doc: &SubtitleDocument,
        time_ms: i64,
        width: u32,
        height: u32,
    ) -> Option<OverlayFrame> {
        self.seen_resolutions.push((width, height));
        self.seen_times.push(time_ms);
        Some(self.draw_doc(subtitle_doc, width, height))
    }
}

struct FixedMeasure;

impl TextMeasurePort for FixedMeasure {
    fn measure(&self, style: &TextMeasureStyle, text: &str) -> Option<TextExtents> {
        let chars = text.chars().count().max(1) as f64;
        let size = style.font_size.max(1.0);
        Some(TextExtents {
            width: chars * size * 0.6,
            height: size,
            descent: size * 0.2,
            ext_lead: 0.0,
        })
    }
}

struct FakeTypeset(FixedMeasure);

impl TypesetHost for FakeTypeset {
    fn measure(&self) -> PerspectiveTextMeasure<'_> {
        PerspectiveTextMeasure {
            port: Some(&self.0),
            leased: None,
            falls_back_to_leased: None,
        }
    }
}

struct FakeProject(String);

impl ProjectHost for FakeProject {
    fn project(&self) -> Option<ProjectState> {
        Some(ProjectState {
            name: "host-proj".to_owned(),
            root: self.0.clone(),
            trusted: true,
        })
    }

    fn project_of(&self, _document: DocumentId) -> Option<ProjectState> {
        self.project()
    }

    fn kept_from_ai(&self, _folder: &Path) -> ProjectList {
        ProjectList::NoProject
    }

    fn unreadable_settings(&self, _settings_file: &Path) -> String {
        String::new()
    }
}

struct FakeMotion {
    tracks: Vec<AttachedMotionTrack>,
    seen_projects: RefCell<Vec<Option<PathBuf>>>,
}

impl FakeMotion {
    fn new(tracks: Vec<AttachedMotionTrack>) -> Self {
        Self {
            tracks,
            seen_projects: RefCell::new(Vec::new()),
        }
    }
}

impl MotionHost for FakeMotion {
    fn tracks(
        &self,
        _document: DocumentId,
        authorized_project: Option<&Path>,
    ) -> Vec<AttachedMotionTrack> {
        self.seen_projects
            .borrow_mut()
            .push(authorized_project.map(Path::to_path_buf));
        self.tracks
            .iter()
            .filter(|t| t.source != "project_file" || authorized_project.is_some())
            .cloned()
            .collect()
    }
}

struct ExcludeSetting(Value);

impl SettingsHost for ExcludeSetting {
    fn list(&self) -> Vec<SettingInfo> {
        vec![SettingInfo {
            key: "ai.exclude".to_owned(),
            value: self.0.clone(),
            ..Default::default()
        }]
    }

    fn set(&mut self, _key: &str, _value: &Value) -> Result<(), SettingRefusal> {
        Err(SettingRefusal::Refused)
    }

    fn open(&mut self, _setting: &str, _project: bool) {}
}

fn ass_session(script: &str) -> DocumentSession {
    DocumentSession::new(
        SubtitleDocument::new(load_ass(script.as_bytes()).document),
        false,
    )
}

fn ai_caller(project: &str) -> Caller {
    Caller {
        id: "ai:test".to_owned(),
        label: "AI Test".to_owned(),
        reviewed: true,
        project: project.to_owned(),
        ..Caller::default()
    }
}

#[test]
fn visual_sample_frame_color_exact_srgb_ass_rect_stats_and_wcag_contrast() {
    let mut bgra0 = vec![0u8; 8 * 8 * 4];
    let set_rgb = |buf: &mut [u8], x: usize, y: usize, r: u8, g: u8, b: u8| {
        let off = (y * 8 + x) * 4;
        buf[off] = b;
        buf[off + 1] = g;
        buf[off + 2] = r;
        buf[off + 3] = 255;
    };
    set_rgb(&mut bgra0, 2, 3, 0x12, 0x34, 0x56);

    let mut bgra1 = vec![0u8; 8 * 8 * 4];
    set_rgb(&mut bgra1, 1, 1, 20, 40, 60);
    set_rgb(&mut bgra1, 2, 1, 20, 40, 60);
    set_rgb(&mut bgra1, 1, 2, 20, 40, 60);
    set_rgb(&mut bgra1, 2, 2, 220, 240, 200);

    let mut frames = HashMap::new();
    frames.insert(0, bgra0);
    frames.insert(1, bgra1);
    let mut media = FakeMedia {
        width: 8,
        height: 8,
        fps: 25.0,
        frames,
        renderer: Some("libass".to_owned()),
    };
    let mut api = Api::new();
    let caller = ai_caller("");
    let mut host = ApiHost {
        media: Some(&mut media),
        ..ApiHost::default()
    };

    let pixel = api
        .call(
            &mut host,
            &caller,
            "visual.sample_frame_color",
            &json!({ "frame": 0, "x": 2, "y": 3, "compareColor": "#FFFFFF" }),
        )
        .unwrap();
    assert_eq!(pixel["mode"], "pixel");
    assert_eq!(pixel["exact"]["srgb"], "#123456");
    assert_eq!(pixel["exact"]["ass"], "&H563412&");
    assert_eq!(pixel["contrast"]["recommendedText"], "#FFFFFF");
    assert_eq!(pixel["contrast"]["recommendedAssText"], "&HFFFFFF&");
    assert_eq!(pixel["contrast"]["passesAA"], true);
    assert_eq!(pixel["contrast"]["passesAAA"], true);
    assert!(pixel["contrast"]["againstCompare"].as_f64().unwrap() > 12.0);

    let rect = api
        .call(
            &mut host,
            &caller,
            "visual.sample_frame_color",
            &json!({
                "timeMs": 40,
                "rect": { "x": 1, "y": 1, "width": 2, "height": 2 },
                "compareColor": "&HFFFFFF&"
            }),
        )
        .unwrap();
    assert_eq!(rect["frame"], 1);
    assert_eq!(rect["mode"], "rect");
    assert_eq!(rect["sampleCount"], 4);
    assert_eq!(rect["dominant"]["srgb"], "#14283C");
    assert_eq!(rect["dominant"]["ass"], "&H3C2814&");
    assert_eq!(rect["median"]["r"], 20);
    assert_eq!(rect["median"]["g"], 40);
    assert_eq!(rect["median"]["b"], 60);
    assert_eq!(rect["average"]["r"], 70);
    assert_eq!(rect["average"]["g"], 90);
    assert_eq!(rect["average"]["b"], 95);

    let oob = api
        .call(
            &mut host,
            &caller,
            "visual.sample_frame_color",
            &json!({ "frame": 0, "x": 8, "y": 0 }),
        )
        .unwrap_err();
    assert_eq!(oob.code, errors::INVALID_PARAMS);

    let both = api
        .call(
            &mut host,
            &caller,
            "visual.sample_frame_color",
            &json!({ "frame": 0, "timeMs": 0, "x": 0, "y": 0 }),
        )
        .unwrap_err();
    assert_eq!(both.code, errors::INVALID_PARAMS);
}

#[test]
fn visual_measure_text_bbox_offscreen_script_res_overflow_and_collision() {
    let script = "[Script Info]\nPlayResX: 1920\nPlayResY: 1080\n\n\
[V4+ Styles]\nFormat: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n\
Style: Default,Arial,60,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,0,2,10,10,10,1\n\n\
[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
Dialogue: 0,0:00:00.00,0:00:05.00,Default,,0,0,0,,SIGN\n\
Dialogue: 0,0:00:00.00,0:00:05.00,Default,,0,0,0,,OTHER\n";
    let session = ass_session(script);
    let ids: Vec<LineId> = session.document().lines().map(|l| l.id).collect();
    let rev_before = session.revision();
    let mut docs = FakeDocs::single(session);
    let mut render = BoxRenderer::new();
    let mut media = FakeMedia {
        width: 1280,
        height: 720,
        fps: 24.0,
        frames: HashMap::new(),
        renderer: Some("VSFilterMod".to_owned()),
    };
    let typeset = FakeTypeset(FixedMeasure);
    let mut api = Api::new();
    let caller = ai_caller("");
    let mut host = ApiHost {
        documents: Some(&mut docs),
        render: Some(&mut render),
        media: Some(&mut media),
        typeset: Some(&typeset),
        ..ApiHost::default()
    };

    let res = api
        .call(
            &mut host,
            &caller,
            "visual.measure_text_bbox",
            &json!({
                "lineId": ids[0].0,
                "timeMs": 1250,
                "againstLineId": ids[1].0
            }),
        )
        .unwrap();
    assert_eq!(res["playResX"], 1920);
    assert_eq!(res["playResY"], 1080);
    assert_eq!(res["renderer"], "VSFilterMod");
    assert_eq!(
        res["bounds"],
        json!({ "x": 100, "y": 100, "width": 100, "height": 50 })
    );
    assert_eq!(res["overflowsFrame"], false);
    assert_eq!(res["collision"]["collides"], true);
    assert_eq!(
        res["collision"]["intersection"],
        json!({ "x": 150, "y": 110, "width": 50, "height": 40 })
    );
    assert_eq!(res["collision"]["overlapArea"], 2000);
    assert_eq!(res["collision"]["minDistancePx"], 0.0);

    let edge = api
        .call(
            &mut host,
            &caller,
            "visual.measure_text_bbox",
            &json!({
                "text": "EDGE sign",
                "timeMs": 500,
                "againstRect": { "x": 100, "y": 40, "width": 50, "height": 30 }
            }),
        )
        .unwrap();
    assert_eq!(edge["overflowsFrame"], true);
    assert_eq!(edge["overflowEdges"]["right"], true);
    assert_eq!(edge["collision"]["collides"], false);
    assert!(edge["collision"]["minDistancePx"].as_f64().unwrap() > 1700.0);

    host.media = None;
    let timed_by_other = api
        .call(
            &mut host,
            &caller,
            "visual.measure_text_bbox",
            &json!({ "text": "SIGN", "againstLineId": ids[1].0 }),
        )
        .unwrap();
    assert_eq!(timed_by_other["timeMs"], 2500);

    assert_eq!(
        docs.session(DocumentId(1)).unwrap().revision(),
        rev_before,
        "measure_text_bbox must never mutate the document"
    );
    assert!(
        render
            .seen_resolutions
            .iter()
            .all(|&(w, h)| w == 1920 && h == 1080),
        "must render at script PlayRes rather than video size"
    );
}

#[test]
fn visual_solve_perspective_exact_tags_reprojection_and_degenerate_rejection() {
    let mut api = Api::new();
    let caller = ai_caller("");
    let mut host = ApiHost::default();

    let solved = api
        .call(
            &mut host,
            &caller,
            "visual.solve_perspective",
            &json!({
                "corners": [
                    { "x": 320.0, "y": 210.0 },
                    { "x": 760.0, "y": 180.0 },
                    { "x": 790.0, "y": 330.0 },
                    { "x": 300.0, "y": 340.0 }
                ],
                "width": 400.0,
                "height": 120.0,
                "originMode": "center"
            }),
        )
        .unwrap();

    let block = solved["overrideBlock"].as_str().unwrap();
    for tag in [
        "\\pos(", "\\org(", "\\fscx", "\\fscy", "\\frz", "\\frx", "\\fry", "\\fax", "\\fay",
    ] {
        assert!(block.contains(tag), "missing {tag} in {block}");
    }
    assert!(
        solved["maxReprojectionErrorPx"].as_f64().unwrap() < 0.5,
        "reprojection error too large: {solved}"
    );

    let bowtie = api
        .call(
            &mut host,
            &caller,
            "visual.solve_perspective",
            &json!({
                "corners": [
                    { "x": 100.0, "y": 100.0 },
                    { "x": 300.0, "y": 300.0 },
                    { "x": 300.0, "y": 100.0 },
                    { "x": 100.0, "y": 300.0 }
                ],
                "width": 200.0,
                "height": 100.0
            }),
        )
        .unwrap_err();
    assert_eq!(bowtie.code, errors::INVALID_PARAMS);

    let degen = api
        .call(
            &mut host,
            &caller,
            "visual.solve_perspective",
            &json!({
                "corners": [
                    { "x": 100.0, "y": 100.0 },
                    { "x": 200.0, "y": 100.0 },
                    { "x": 300.0, "y": 100.0 },
                    { "x": 400.0, "y": 100.0 }
                ]
            }),
        )
        .unwrap_err();
    assert_eq!(degen.code, errors::INVALID_PARAMS);
}

#[test]
fn motion_inspect_and_apply_tracking_2d_perspective_dry_run_and_atomic_undo() {
    let script = "[Script Info]\nPlayResX: 1920\nPlayResY: 1080\n\n\
[V4+ Styles]\nFormat: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n\
Style: Sign,Arial,60,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,0,5,10,10,10,1\n\n\
[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
Dialogue: 0,0:00:00.00,0:00:00.20,Sign,,0,0,0,,{\\pos(400,300)\\clip(350,250,450,350)}BOARD\n";
    let session = ass_session(script);
    let line_id = session.document().lines().next().unwrap().id;
    let orig_text = session.document().line(line_id).unwrap().text.clone();
    let mut docs = FakeDocs::single(session);
    let mut review = RecordingReview::default();
    let typeset = FakeTypeset(FixedMeasure);

    let ae_track = MotionTrack {
        x: vec![400.0, 410.0, 420.0, 430.0, 440.0],
        y: vec![300.0, 305.0, 310.0, 315.0, 320.0],
        scale_x: vec![100.0, 102.0, 104.0, 106.0, 108.0],
        scale_y: vec![100.0, 102.0, 104.0, 106.0, 108.0],
        rotation: vec![0.0, 1.0, 2.0, 3.0, 4.0],
        fps: 25.0,
        width: 1920,
        height: 1080,
    };
    let pin_track = PowerPin {
        frames: (0..5)
            .map(|i| {
                let dx = (i as f32) * 12.0;
                [
                    PointF::new(300.0 + dx, 240.0),
                    PointF::new(500.0 + dx, 235.0),
                    PointF::new(510.0 + dx, 360.0),
                    PointF::new(295.0 + dx, 365.0),
                ]
            })
            .collect(),
        fps: 25.0,
        width: 1920,
        height: 1080,
    };
    let motion_host = FakeMotion::new(vec![
        AttachedMotionTrack {
            id: "ae-1".to_owned(),
            name: "Board Pan".to_owned(),
            source: "attached".to_owned(),
            first_frame: Some(0),
            kind: MotionTrackKind::AfterEffects(ae_track.clone()),
        },
        AttachedMotionTrack {
            id: "pin-1".to_owned(),
            name: "Board Perspective".to_owned(),
            source: "attached".to_owned(),
            first_frame: Some(0),
            kind: MotionTrackKind::PowerPin(pin_track),
        },
        AttachedMotionTrack {
            id: "file:secret.txt".to_owned(),
            name: "secret.txt".to_owned(),
            source: "project_file".to_owned(),
            first_frame: None,
            kind: MotionTrackKind::AfterEffects(ae_track),
        },
    ]);
    let host_project = FakeProject("/host/secret/project".to_owned());

    let mut api = Api::new();
    let caller = ai_caller("");
    macro_rules! call_op {
        ($op:expr, $params:expr) => {{
            let mut host = ApiHost {
                documents: Some(&mut docs),
                review: Some(&mut review),
                motion: Some(&motion_host),
                project: Some(&host_project),
                typeset: Some(&typeset),
                ..ApiHost::default()
            };
            api.call(&mut host, &caller, $op, &$params)
        }};
    }

    let inspected = call_op!("motion.inspect", json!({ "includeFrames": true })).unwrap();
    assert_eq!(inspected["total"], 2);
    assert_eq!(motion_host.seen_projects.borrow().as_slice(), &[None]);
    let leaked = call_op!(
        "motion.apply_tracking",
        json!({
            "lineIds": [line_id.0],
            "trackId": "file:secret.txt",
            "fps": 25.0,
            "dryRun": true
        })
    )
    .unwrap_err();
    assert_eq!(leaked.code, errors::NOT_FOUND);
    assert_eq!(motion_host.seen_projects.borrow().last(), Some(&None));

    let proj_caller = ai_caller("/authorized/project");
    {
        let mut host = ApiHost {
            documents: Some(&mut docs),
            review: Some(&mut review),
            motion: Some(&motion_host),
            project: Some(&host_project),
            typeset: Some(&typeset),
            ..ApiHost::default()
        };
        let with_proj = api
            .call(&mut host, &proj_caller, "motion.inspect", &json!({}))
            .unwrap();
        assert_eq!(with_proj["total"], 3);
    }
    assert_eq!(
        motion_host.seen_projects.borrow().last(),
        Some(&Some(PathBuf::from("/authorized/project")))
    );
    assert_eq!(inspected["tracks"][0]["id"], "ae-1");
    assert_eq!(inspected["tracks"][0]["kind"], "transform");
    assert_eq!(inspected["tracks"][0]["frameCount"], 5);
    assert_eq!(inspected["tracks"][0]["stats"]["x"]["delta"], 40.0);
    assert_eq!(inspected["tracks"][1]["id"], "pin-1");
    assert_eq!(inspected["tracks"][1]["kind"], "perspective");
    assert_eq!(inspected["tracks"][1]["channels"]["perspective"], true);

    let dry = call_op!(
        "motion.apply_tracking",
        json!({
            "lineIds": [line_id.0],
            "trackId": "ae-1",
            "fps": 25.0,
            "dryRun": true
        })
    )
    .unwrap();
    assert_eq!(dry["applied"], false);
    assert_eq!(dry["dryRun"], true);
    assert_eq!(dry["mode"], "transform");
    assert_eq!(dry["generatedLines"], 5);
    assert_eq!(
        docs.session(DocumentId(1))
            .unwrap()
            .document()
            .lines()
            .count(),
        1
    );
    assert!(review.edits.is_empty());

    let live = call_op!(
        "motion.apply_tracking",
        json!({
            "lineIds": [line_id.0],
            "trackId": "ae-1",
            "fps": 25.0,
            "name": "Track sign"
        })
    )
    .unwrap();
    assert_eq!(live["applied"], true);
    assert_eq!(live["generatedLines"], 5);
    assert_eq!(review.edits.len(), 1);
    assert_eq!(review.edits[0].1, "Track sign");
    assert_eq!(
        docs.session(DocumentId(1))
            .unwrap()
            .document()
            .lines()
            .count(),
        5
    );

    let after_inspect = call_op!("motion.inspect", json!({})).unwrap();
    assert_eq!(after_inspect["total"], 3);

    assert!(docs.session_mut(DocumentId(1)).unwrap().undo());
    assert_eq!(
        docs.session(DocumentId(1))
            .unwrap()
            .document()
            .lines()
            .count(),
        1
    );
    assert_eq!(
        docs.session(DocumentId(1))
            .unwrap()
            .document()
            .line(line_id)
            .unwrap()
            .text,
        orig_text
    );

    let persp = call_op!(
        "motion.apply_tracking",
        json!({
            "lineIds": [line_id.0],
            "trackId": "pin-1",
            "mode": "perspective",
            "fps": 25.0
        })
    )
    .unwrap();
    assert_eq!(persp["applied"], true);
    assert_eq!(persp["mode"], "perspective");
    assert!(persp["generatedLines"].as_u64().unwrap() >= 5);
    assert!(docs.session_mut(DocumentId(1)).unwrap().undo());
    assert_eq!(
        docs.session(DocumentId(1))
            .unwrap()
            .document()
            .lines()
            .count(),
        1
    );

    let mut variable = VariableRateMedia(vec![0, 10, 20, 30, 40, 200, 240]);
    let mut variable_host = ApiHost {
        documents: Some(&mut docs),
        review: Some(&mut review),
        motion: Some(&motion_host),
        media: Some(&mut variable),
        typeset: Some(&typeset),
        ..ApiHost::default()
    };
    api.call(
        &mut variable_host,
        &caller,
        "motion.apply_tracking",
        &json!({ "lineIds": [line_id.0], "trackId": "ae-1" }),
    )
    .unwrap();
    let last_start = docs
        .session(DocumentId(1))
        .unwrap()
        .document()
        .lines()
        .map(|line| line.start.value.microseconds() / 1000)
        .max()
        .unwrap();
    assert!((30..=40).contains(&last_start), "{last_start}");

    let long_script = "[Script Info]\nPlayResX: 1920\nPlayResY: 1080\n\n\
[V4+ Styles]\nFormat: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n\
Style: Sign,Arial,60,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,0,5,10,10,10,1\n\n\
[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
Dialogue: 0,0:20:00.00,0:20:01.00,Sign,,0,0,0,,{\\pos(400,300)}LONG\n";
    let long_session = ass_session(long_script);
    let long_line_id = long_session.document().lines().next().unwrap().id;
    let mut long_docs = FakeDocs::single(long_session);
    let mut long_host = ApiHost {
        documents: Some(&mut long_docs),
        motion: Some(&motion_host),
        typeset: Some(&typeset),
        ..ApiHost::default()
    };
    let oom_guard = api
        .call(
            &mut long_host,
            &caller,
            "motion.apply_tracking",
            &json!({
                "lineIds": [long_line_id.0],
                "trackId": "pin-1",
                "mode": "perspective",
                "fps": 1000.0,
                "dryRun": true
            }),
        )
        .unwrap_err();
    assert_eq!(oom_guard.code, errors::REFUSED);
    assert_eq!(oom_guard.data["reason"], "frame_range_exceeded");
}

#[test]
fn node_trace_image_drawing_graph_dry_run_atomic_undo_and_confinement() {
    let dir = TempDir::new("trace");
    let proj = dir.path.join("project");
    let outside = dir.path.join("outside");
    fs::create_dir_all(proj.join("art")).unwrap();
    fs::create_dir_all(&outside).unwrap();

    let bmp = make_bmp_24(24, 24, |x, y| {
        if (6..18).contains(&x) && (6..18).contains(&y) {
            (255, 255, 255)
        } else {
            (0, 0, 0)
        }
    });
    fs::write(proj.join("art/logo.bmp"), &bmp).unwrap();
    fs::write(proj.join(".env.bmp"), &bmp).unwrap();
    fs::write(outside.join("secret.bmp"), &bmp).unwrap();

    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(proj.join("art/logo.bmp"), proj.join("art/file_link.bmp"))
            .unwrap();
        std::os::unix::fs::symlink(proj.join("art"), proj.join("dir_link")).unwrap();
    }

    let hss_src = "HikariSub Source 1\nseed: a2b3c4d5\nplayres: 1920 1080\n\n[style Default]\nfont: 60 Arial\nborder: 1 3 2\n\n@p7d4n2ce 0:00 0:05\nstyle: Default\n> base\n";
    let opened = open_hss(hss_src.as_bytes(), None);
    let session = DocumentSession::new(SubtitleDocument::new(opened.document), false);
    let mut docs = FakeDocs::single(session);
    let mut review = RecordingReview::default();
    let mut exclude = ExcludeSetting(json!([".env*"]));

    let mut api = Api::new();
    let caller = ai_caller(&proj.to_string_lossy());
    macro_rules! trace_call {
        ($who:expr, $params:expr) => {{
            let mut host = ApiHost {
                documents: Some(&mut docs),
                review: Some(&mut review),
                settings: Some(&mut exclude),
                ..ApiHost::default()
            };
            api.call(&mut host, $who, "node.trace_image", &$params)
        }};
    }

    let dry = trace_call!(
        &caller,
        json!({
            "path": "art/logo.bmp",
            "outputMode": "drawing",
            "cell": 2.0,
            "tolerance": 0.5,
            "dryRun": true
        })
    )
    .unwrap();
    assert_eq!(dry["applied"], false);
    assert_eq!(dry["dryRun"], true);
    assert_eq!(dry["image"]["width"], 24);
    assert_eq!(dry["image"]["height"], 24);
    let layers = dry["layers"].as_array().unwrap();
    assert_eq!(layers.len(), 1);
    assert!(layers[0]["contours"].as_u64().unwrap() >= 1);
    assert!(layers[0]["drawing"].as_str().unwrap().contains('m'));
    assert!(layers[0]["assText"].as_str().unwrap().contains("\\p1}"));
    assert_eq!(
        docs.session(DocumentId(1))
            .unwrap()
            .document()
            .lines()
            .count(),
        1
    );

    let committed = trace_call!(
        &caller,
        json!({
            "path": "art/logo.bmp",
            "outputMode": "drawing",
            "cell": 2.0,
            "position": { "x": 120, "y": 80 },
            "name": "Trace logo"
        })
    )
    .unwrap();
    assert_eq!(committed["applied"], true);
    assert_eq!(committed["lineIds"].as_array().unwrap().len(), 1);
    assert_eq!(review.edits.len(), 1);
    assert_eq!(review.edits[0].1, "Trace logo");
    assert_eq!(
        docs.session(DocumentId(1))
            .unwrap()
            .document()
            .lines()
            .count(),
        2
    );
    assert!(docs.session_mut(DocumentId(1)).unwrap().undo());
    assert_eq!(
        docs.session(DocumentId(1))
            .unwrap()
            .document()
            .lines()
            .count(),
        1
    );

    let graphed = trace_call!(
        &caller,
        json!({
            "path": "art/logo.bmp",
            "outputMode": "graph",
            "graphName": "Logo Trace"
        })
    )
    .unwrap();
    assert_eq!(graphed["applied"], true);
    assert_eq!(graphed["outputMode"], "graph");
    assert_eq!(graphed["graphValid"], true);
    let graph_str = serde_json::to_string(&graphed["graph"]).unwrap();
    assert!(graph_str.contains("textures.image"));
    assert!(graph_str.contains(graphed["image"]["sha256"].as_str().unwrap()));
    assert_eq!(review.edits.len(), 2);
    assert!(docs.session_mut(DocumentId(1)).unwrap().undo());

    let trav = trace_call!(
        &caller,
        json!({ "path": "../outside/secret.bmp", "dryRun": true })
    )
    .unwrap_err();
    assert_eq!(trav.code, errors::NOT_GRANTED);

    let excluded = trace_call!(&caller, json!({ "path": ".env.bmp", "dryRun": true })).unwrap_err();
    assert_eq!(excluded.code, errors::REFUSED);
    assert_eq!(excluded.data["reason"], "excluded");

    let dir_err = trace_call!(&caller, json!({ "path": "art", "dryRun": true })).unwrap_err();
    assert_eq!(dir_err.code, errors::REFUSED);
    assert_eq!(dir_err.data["reason"], "not_regular_file");

    #[cfg(unix)]
    {
        let file_sym = trace_call!(
            &caller,
            json!({ "path": "art/file_link.bmp", "dryRun": true })
        )
        .unwrap_err();
        assert_eq!(file_sym.code, errors::REFUSED);
        assert_eq!(file_sym.data["reason"], "symlink");

        let dir_sym = trace_call!(
            &caller,
            json!({ "path": "dir_link/logo.bmp", "dryRun": true })
        )
        .unwrap_err();
        assert_eq!(dir_sym.code, errors::REFUSED);
        assert_eq!(dir_sym.data["reason"], "symlink");

        let granted_sym_handle = api.grant_file(
            &caller.id,
            &proj.join("dir_link/logo.bmp").to_string_lossy(),
            false,
        );
        let granted_sym_err = trace_call!(
            &caller,
            json!({ "file": granted_sym_handle, "dryRun": true })
        )
        .unwrap_err();
        assert_eq!(granted_sym_err.code, errors::REFUSED);
        assert_eq!(granted_sym_err.data["reason"], "symlink");

        let granted_dotdot_handle = api.grant_file(
            &caller.id,
            &format!("{}/art/../art/logo.bmp", proj.to_string_lossy()),
            false,
        );
        let granted_dotdot_err = trace_call!(
            &caller,
            json!({ "file": granted_dotdot_handle, "dryRun": true })
        )
        .unwrap_err();
        assert_eq!(granted_dotdot_err.code, errors::REFUSED);
        assert_eq!(granted_dotdot_err.data["reason"], "invalid_path");
    }

    let huge_path = proj.join("art/huge.bmp");
    let huge = fs::File::create(&huge_path).unwrap();
    huge.set_len(17 * 1024 * 1024).unwrap();
    let too_big =
        trace_call!(&caller, json!({ "path": "art/huge.bmp", "dryRun": true })).unwrap_err();
    assert_eq!(too_big.code, errors::REFUSED);
    assert_eq!(too_big.data["reason"], "too_large");

    let ungranted_caller = ai_caller("");
    let ungranted = trace_call!(
        &ungranted_caller,
        json!({ "path": "art/logo.bmp", "dryRun": true })
    )
    .unwrap_err();
    assert_eq!(ungranted.code, errors::NOT_GRANTED);
}
