use std::borrow::Cow;
use std::mem;
use std::path::{Path, PathBuf};

use gpui::{
    AnyElement, App, AppContext as _, ClickEvent, Context, Div, ElementId, Entity, FocusHandle,
    Global, KeyDownEvent, Render, ScrollHandle, SharedString, Subscription, Window, accesskit, div,
    prelude::*, px, size,
};
use gpui_component::input::{InputEvent, InputState};
use hikari_matroska::mux::split::{SPLIT_MODES, split_parts};
use hikari_matroska::mux::track_fields::{FieldGroup, FieldKind, TrackField, field_groups};
use hikari_matroska::mux::{
    LEGACY_FONT_TYPES_MIN_VERSION, MuxAttachmentPlan, MuxPlan, MuxTrackPlan,
    STOP_AFTER_VIDEO_MIN_VERSION, TrackFlags, TrackType,
};
use hikari_shell::controls::{
    Button, ComboBox, ScrollBar, Segment, SegmentedButtons, Tab, TabBar, TextField,
};
use hikari_shell::{
    FileDialogRole, FileFilter, OpenFileRequest, active_theme, dialog_text_size,
    framed_dialog_size, program_direction, video_filters,
};

use super::languages::language_box_with_recent;
use super::text;
use super::window::{MuxWindow, dialogs};
use crate::lifecycle::dialog_window::{
    check_box, icon, icon_text_button, palette, row, scroll_list, section_label, tr, tr_args,
};

const TREE_WIDTH: f32 = 360.0;
const ROW_HEIGHT: f32 = 26.0;
const LABEL_WIDTH: f32 = 150.0;
const FIELD_WIDTH: f32 = 230.0;
const TABS_HEIGHT: f32 = 220.0;
const LEAST_WIDTH: f32 = 1240.0;
const LEAST_HEIGHT: f32 = 780.0;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum View {
    #[default]
    Simple,
    Advanced,
}

#[derive(Clone, Copy, Default)]
struct LastView(View);

impl Global for LastView {}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Page {
    #[default]
    Output,
    Attachments,
    Chapters,
}

struct FieldBox<F> {
    field: F,
    input: Entity<InputState>,
    is_read: bool,
    _changed: Subscription,
}

fn unread_text<F: PartialEq>(boxes: &[FieldBox<F>], field: &F, cx: &App) -> Option<String> {
    let mut boxes = boxes.iter();
    let unread = boxes.find(|shown| shown.field == *field && !shown.is_read)?;
    Some(unread.input.read(cx).value().to_string())
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum OutputField {
    Split,
    GlobalTags,
    SegmentInfo,
    SegmentUid,
    PreviousUid,
    NextUid,
    Options,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum AttachmentField {
    Name,
    Mime,
    Description,
}

const SPLIT_NAMES: [&str; SPLIT_MODES.len()] = [
    "matroska-mux-split-size",
    "matroska-mux-split-duration",
    "matroska-mux-split-timestamps",
    "matroska-mux-split-parts",
    "matroska-mux-split-parts-frames",
    "matroska-mux-split-frames",
    "matroska-mux-split-chapters",
];

const ATTACHMENT_FIELDS: [(AttachmentField, &str, f32); 3] = [
    (AttachmentField::Name, "matroska-mux-field-name", 260.0),
    (AttachmentField::Mime, "matroska-mux-field-mime", 220.0),
    (
        AttachmentField::Description,
        "matroska-mux-field-description",
        260.0,
    ),
];

impl AttachmentField {
    fn text(self, attachment: &MuxAttachmentPlan) -> String {
        match self {
            Self::Name => attachment.name.clone(),
            Self::Mime => attachment.mime_type.clone(),
            Self::Description => attachment.description.clone().unwrap_or_default(),
        }
    }

    fn set(self, attachment: &mut MuxAttachmentPlan, text: &str) {
        let text = text.trim().to_owned();
        match self {
            Self::Name => attachment.name = text,
            Self::Mime => attachment.mime_type = text,
            Self::Description => {
                attachment.description = Some(text).filter(|text| !text.is_empty());
            }
        }
    }
}

struct AttachmentBox {
    path: PathBuf,
    inputs: Vec<(Entity<InputState>, Subscription)>,
}

pub(super) struct Advanced {
    pub view: View,
    page: Page,
    track: Option<usize>,
    fields: Vec<FieldBox<TrackField>>,
    outputs: Vec<FieldBox<OutputField>>,
    split_mode: Option<usize>,
    attachments: Vec<AttachmentBox>,
    tree_focus: FocusHandle,
    tree_scroll: ScrollHandle,
}

#[derive(Clone)]
struct DraggedTrack {
    index: usize,
    name: SharedString,
}

impl Render for DraggedTrack {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        div()
            .px(px(8.0))
            .py(px(4.0))
            .bg(p.raised)
            .text_color(p.text)
            .child(self.name.clone())
    }
}

impl Advanced {
    pub(super) fn new(cx: &mut App) -> Self {
        Self {
            view: cx.default_global::<LastView>().0,
            page: Page::default(),
            track: None,
            fields: Vec::new(),
            outputs: Vec::new(),
            split_mode: None,
            attachments: Vec::new(),
            tree_focus: cx.focus_handle().tab_stop(true),
            tree_scroll: ScrollHandle::new(),
        }
    }

    pub(super) fn is_read(&self, plan: &MuxPlan) -> bool {
        let is_filled =
            |added: &MuxAttachmentPlan| !added.name.is_empty() && !added.mime_type.is_empty();
        plan.attachments.iter().all(is_filled)
            && self.fields.iter().all(|field| field.is_read)
            && self.outputs.iter().all(|output| output.is_read)
    }
}

fn group_name(group: FieldGroup) -> &'static str {
    match group {
        FieldGroup::General => "matroska-mux-group-general",
        FieldGroup::Timing => "matroska-mux-group-timing",
        FieldGroup::Video => "matroska-mux-type-video",
        FieldGroup::Colour => "matroska-mux-group-colour",
        FieldGroup::Projection => "matroska-mux-group-projection",
        FieldGroup::Audio => "matroska-mux-type-audio",
        FieldGroup::Subtitles => "matroska-mux-type-subtitles",
        FieldGroup::Miscellaneous => "matroska-mux-group-miscellaneous",
    }
}

fn field_name(field: TrackField) -> &'static str {
    let TrackField::Property(name) = field else {
        return match field {
            TrackField::Compression => "matroska-mux-field-compression",
            TrackField::Tags => "matroska-mux-field-tags",
            TrackField::Delay => "matroska-mux-field-delay",
            TrackField::Stretch => "matroska-mux-field-stretch",
            TrackField::DefaultDuration => "matroska-mux-field-default-duration",
            TrackField::Timestamps => "matroska-mux-field-timestamps",
            TrackField::CharacterSet => "matroska-mux-field-character-set",
            TrackField::Cues => "matroska-mux-field-cues",
            TrackField::Options | TrackField::Property(_) => "matroska-mux-field-options",
        };
    };
    match name {
        "display-dimensions" => "matroska-mux-field-display-size",
        "aspect-ratio" => "matroska-mux-field-aspect-ratio",
        "aspect-ratio-factor" => "matroska-mux-field-aspect-factor",
        "cropping" => "matroska-mux-field-cropping",
        "field-order" => "matroska-mux-field-field-order",
        "stereo-mode" => "matroska-mux-field-stereo-mode",
        "fix-bitstream-timing-information" => "matroska-mux-field-fix-timing",
        "colour-matrix-coefficients" => "matroska-mux-field-colour-matrix",
        "colour-bits-per-channel" => "matroska-mux-field-colour-bits",
        "chroma-subsample" => "matroska-mux-field-chroma-subsampling",
        "cb-subsample" => "matroska-mux-field-cb-subsampling",
        "chroma-siting" => "matroska-mux-field-chroma-siting",
        "colour-range" => "matroska-mux-field-colour-range",
        "colour-transfer-characteristics" => "matroska-mux-field-colour-transfer",
        "colour-primaries" => "matroska-mux-field-colour-primaries",
        "max-content-light" => "matroska-mux-field-max-content-light",
        "max-frame-light" => "matroska-mux-field-max-frame-light",
        "chromaticity-coordinates" => "matroska-mux-field-chromaticity",
        "white-colour-coordinates" => "matroska-mux-field-white-point",
        "max-luminance" => "matroska-mux-field-max-luminance",
        "min-luminance" => "matroska-mux-field-min-luminance",
        "projection-type" => "matroska-mux-field-projection-type",
        "projection-private" => "matroska-mux-field-projection-data",
        "projection-pose-yaw" => "matroska-mux-field-projection-yaw",
        "projection-pose-pitch" => "matroska-mux-field-projection-pitch",
        "projection-pose-roll" => "matroska-mux-field-projection-roll",
        "aac-is-sbr" => "matroska-mux-field-aac-sbr",
        "reduce-to-core" => "matroska-mux-field-reduce-to-core",
        _ => "matroska-mux-field-remove-dialogue-gain",
    }
}

fn choice_name(field: TrackField, value: &str) -> &'static str {
    match (field, value) {
        (TrackField::Cues, "iframes") => "matroska-mux-cues-iframes",
        (TrackField::Cues, "all") => "matroska-mux-cues-all",
        (TrackField::Property("colour-range"), "0") => "matroska-mux-range-unspecified",
        (TrackField::Property("colour-range"), "1") => "matroska-mux-range-broadcast",
        (TrackField::Property("colour-range"), "2") => "matroska-mux-range-full",
        (TrackField::Property("colour-range"), _) => "matroska-mux-range-by-matrix",
        (TrackField::Property("projection-type"), "0") => "matroska-mux-projection-rectangular",
        (TrackField::Property("projection-type"), "1") => "matroska-mux-projection-equirectangular",
        (TrackField::Property("projection-type"), "2") => "matroska-mux-projection-cubemap",
        (TrackField::Property("projection-type"), _) => "matroska-mux-projection-mesh",
        (_, "zlib") => "matroska-mux-compression-zlib",
        (_, "1") => "matroska-mux-yes",
        (_, "0") => "matroska-mux-no",
        _ => "matroska-mux-chapters-none",
    }
}

type Flag = fn(&mut TrackFlags) -> &mut Option<bool>;

const FLAGS: [(&str, Flag); 8] = [
    ("matroska-mux-flag-default", |flags| &mut flags.default),
    ("matroska-mux-flag-enabled", |flags| &mut flags.enabled),
    ("matroska-mux-flag-forced", |flags| &mut flags.forced),
    ("matroska-mux-flag-original", |flags| &mut flags.original),
    ("matroska-mux-flag-hearing-impaired", |flags| {
        &mut flags.hearing_impaired
    }),
    ("matroska-mux-flag-visual-impaired", |flags| {
        &mut flags.visual_impaired
    }),
    ("matroska-mux-flag-text-descriptions", |flags| {
        &mut flags.text_descriptions
    }),
    ("matroska-mux-flag-commentary", |flags| {
        &mut flags.commentary
    }),
];

fn is_on(track: &MuxTrackPlan, flag: Flag, name: &str) -> bool {
    let mut flags = track.flags;
    flag(&mut flags).unwrap_or(name == "matroska-mux-flag-enabled")
}

const WEBM: &str = "--webm";
const STOP_AFTER_VIDEO: &str = "--stop-after-video-ends";
const SEGMENT_UID: &str = "--segment-uid";
const LINK_TO_PREVIOUS: &str = "--link-to-previous";
const LINK_TO_NEXT: &str = "--link-to-next";

fn option_value(options: &[String], flag: &str) -> String {
    let mut iter = options.iter();
    while let Some(arg) = iter.next() {
        if arg == flag {
            return iter.next().cloned().unwrap_or_default();
        }
        if let Some(value) = arg
            .strip_prefix(flag)
            .and_then(|rest| rest.strip_prefix('='))
        {
            return value.to_owned();
        }
    }
    String::new()
}

fn set_option_value(options: &mut Vec<String>, flag: &str, value: &str) {
    let mut cleaned = Vec::with_capacity(options.len() + 2);
    let mut iter = std::mem::take(options).into_iter();
    while let Some(arg) = iter.next() {
        if arg == flag {
            let _ = iter.next();
            continue;
        }
        if arg
            .strip_prefix(flag)
            .is_some_and(|rest| rest.starts_with('='))
        {
            continue;
        }
        cleaned.push(arg);
    }
    let value = value.trim();
    if !value.is_empty() {
        cleaned.push(flag.to_owned());
        cleaned.push(value.to_owned());
    }
    *options = cleaned;
}

fn type_icon(kind: TrackType) -> &'static str {
    match kind {
        TrackType::Video => "file-video",
        TrackType::Audio => "file-audio",
        TrackType::Subtitles => "file-subtitles",
        TrackType::Buttons => "file-other",
    }
}

fn name_of(file: &Path) -> String {
    let name = file.file_name().unwrap_or_default();
    name.to_string_lossy().into_owned()
}

impl MuxWindow {
    pub(super) fn view_switch(&self, cx: &mut Context<Self>) -> Div {
        let segments = ["matroska-mux-view-simple", "matroska-mux-view-advanced"];
        let segments = segments.map(|id| Segment::new(tr(cx, id))).to_vec();
        let weak = cx.entity().downgrade();
        let current = usize::from(self.advanced.view == View::Advanced);
        let switch = SegmentedButtons::new("mux-view", segments, current)
            .aria_label(tr(cx, "matroska-mux-view"))
            .on_activate(move |index, window, cx| {
                let view = if index == 0 {
                    View::Simple
                } else {
                    View::Advanced
                };
                let _ = weak.update(cx, |this, cx| {
                    this.advanced.view = view;
                    this.make_room(window, cx);
                    this.show_plan_in_fields(window, cx);
                    cx.set_global(LastView(view));
                    cx.notify();
                });
            });
        div().flex_none().child(switch)
    }

    pub(super) fn make_room(&self, window: &mut Window, cx: &App) {
        let now = window.bounds().size;
        let least = framed_dialog_size(size(px(LEAST_WIDTH), px(LEAST_HEIGHT)), window, cx);
        let screen = window.display(cx);
        let screen = screen.map_or(least, |display| display.visible_bounds().size);
        let wanted = size(
            now.width.max(least.width.min(screen.width)),
            now.height.max(least.height.min(screen.height)),
        );
        if self.advanced.view == View::Advanced && now != wanted {
            hikari_dock::resize_on_screen(window, wanted, cx);
        }
    }

    pub(super) fn show_plan_in_fields(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let track = self.advanced.track.unwrap_or(0);
        let track = (track < self.plan.tracks.len()).then_some(track);
        self.select_track(
            track.or((!self.plan.tracks.is_empty()).then_some(0)),
            window,
            cx,
        );
        self.show_attachments_in_fields(window, cx);
        let file = |file: &Option<PathBuf>| {
            let file = file.as_deref().unwrap_or(Path::new(""));
            file.to_string_lossy().into_owned()
        };
        let split = self.plan.split.as_deref().and_then(split_parts);
        let mode_of = |mode: &str| SPLIT_MODES.iter().position(|(known, _)| *known == mode);
        self.advanced.split_mode = split.and_then(|(mode, _)| mode_of(mode));
        let places = split.map_or_else(String::new, |(_, places)| places.to_owned());
        let texts = [
            (OutputField::Split, places),
            (OutputField::GlobalTags, file(&self.plan.global_tags_file)),
            (OutputField::SegmentInfo, file(&self.plan.segment_info_file)),
            (
                OutputField::SegmentUid,
                option_value(&self.plan.additional_options, SEGMENT_UID),
            ),
            (
                OutputField::PreviousUid,
                option_value(&self.plan.additional_options, LINK_TO_PREVIOUS),
            ),
            (
                OutputField::NextUid,
                option_value(&self.plan.additional_options, LINK_TO_NEXT),
            ),
            (OutputField::Options, self.plan.additional_options_text()),
        ];
        self.advanced.outputs = texts
            .into_iter()
            .map(|(field, text)| {
                let unread = unread_text(&self.advanced.outputs, &field, cx);
                let is_read = unread.is_none();
                let text = unread.unwrap_or(text);
                let input = cx.new(|cx| InputState::new(window, cx).default_value(text));
                let changed =
                    cx.subscribe_in(&input, window, move |this, input, event, window, cx| {
                        if matches!(event, InputEvent::Change) {
                            let text = input.read(cx).value().to_string();
                            this.change_output(field, &text, window, cx);
                            cx.notify();
                        }
                    });
                FieldBox {
                    field,
                    input,
                    is_read,
                    _changed: changed,
                }
            })
            .collect();
    }

    fn show_attachments_in_fields(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let added = self.plan.attachments.iter().filter(|added| !added.is_font);
        self.advanced.attachments = added
            .map(|added| {
                let inputs = ATTACHMENT_FIELDS.map(|(field, label, _)| {
                    let text = field.text(added);
                    let hint = tr(cx, label);
                    let input = cx.new(|cx| {
                        InputState::new(window, cx)
                            .default_value(text)
                            .placeholder(hint)
                    });
                    let path = added.path.clone();
                    let changed = cx.subscribe(&input, move |this, input, event, cx| {
                        if matches!(event, InputEvent::Change) {
                            let text = input.read(cx).value().to_string();
                            let mut added = this.plan.attachments.iter_mut();
                            if let Some(added) = added.find(|added| added.path == path) {
                                field.set(added, &text);
                            }
                            cx.notify();
                        }
                    });
                    (input, changed)
                });
                AttachmentBox {
                    path: added.path.clone(),
                    inputs: inputs.into(),
                }
            })
            .collect();
    }

    fn named_file(&self, text: &str) -> Option<PathBuf> {
        let video = self.video.as_ref()?;
        let file = self.script.output_folder(&video.file).join(text.trim());
        file.is_file().then_some(file)
    }

    fn stop_attaching(&mut self, path: &Path) {
        let attachments = &mut self.plan.attachments;
        let removed = attachments.extract_if(.., |added| added.path == path);
        let mut names: Vec<String> = removed.map(|added| added.name).collect();
        names.push(name_of(path));
        for replaced in &mut self.plan.source_attachments {
            replaced.keep |= names.contains(&replaced.name);
        }
    }

    fn sync_output_box(
        &mut self,
        field: OutputField,
        text: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(output) = self
            .advanced
            .outputs
            .iter_mut()
            .find(|output| output.field == field)
        else {
            return;
        };
        output.is_read = true;
        let input = output.input.clone();
        if &*input.read(cx).value() != text.as_str() {
            input.update(cx, |input, cx| input.set_value(text, window, cx));
        }
    }

    fn change_output(
        &mut self,
        field: OutputField,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let file = self.named_file(text);
        let is_file_read = text.trim().is_empty() || file.is_some();
        let is_read = match field {
            OutputField::GlobalTags => {
                self.plan.global_tags_file = file;
                is_file_read
            }
            OutputField::SegmentInfo => {
                self.plan.segment_info_file = file;
                is_file_read
            }
            OutputField::SegmentUid | OutputField::PreviousUid | OutputField::NextUid => {
                let trimmed = text.trim();
                if matches!(trimmed, "-r" | "--redirect-output") {
                    false
                } else {
                    let flag = match field {
                        OutputField::SegmentUid => SEGMENT_UID,
                        OutputField::PreviousUid => LINK_TO_PREVIOUS,
                        _ => LINK_TO_NEXT,
                    };
                    set_option_value(&mut self.plan.additional_options, flag, trimmed);
                    self.sync_output_box(
                        OutputField::Options,
                        self.plan.additional_options_text(),
                        window,
                        cx,
                    );
                    true
                }
            }
            OutputField::Options => {
                let ok = self.plan.set_additional_options(text);
                if ok {
                    for (uid_field, flag) in [
                        (OutputField::SegmentUid, SEGMENT_UID),
                        (OutputField::PreviousUid, LINK_TO_PREVIOUS),
                        (OutputField::NextUid, LINK_TO_NEXT),
                    ] {
                        let value = option_value(&self.plan.additional_options, flag);
                        self.sync_output_box(uid_field, value, window, cx);
                    }
                }
                ok
            }
            OutputField::Split => {
                let mode = self.advanced.split_mode.map(|mode| SPLIT_MODES[mode].0);
                let split = mode.map(|mode| format!("{mode}:{}", text.trim()));
                self.plan.split = split.filter(|split| split_parts(split).is_some());
                self.plan.split.is_some() == mode.is_some()
            }
        };
        let mut outputs = self.advanced.outputs.iter_mut();
        if let Some(output) = outputs.find(|output| output.field == field) {
            output.is_read = is_read;
        }
    }

    pub(super) fn select_track(
        &mut self,
        track: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let is_same = mem::replace(&mut self.advanced.track, track) == track;
        let planned = track.and_then(|at| self.plan.tracks.get(at));
        let Some(planned) = planned else {
            self.advanced.fields = Vec::new();
            return;
        };
        let fields: Vec<(TrackField, String)> = field_groups(planned.track_type)
            .into_iter()
            .flat_map(|(_, fields)| fields.iter().copied())
            .filter(|field| matches!(field.kind(), FieldKind::Text | FieldKind::File))
            .map(|field| (field, field.text(planned)))
            .collect();
        self.advanced.fields = fields
            .into_iter()
            .map(|(field, text)| {
                let unread = unread_text(&self.advanced.fields, &field, cx);
                let unread = unread.filter(|_| is_same);
                let is_read = unread.is_none();
                let text = unread.unwrap_or(text);
                let input = cx.new(|cx| InputState::new(window, cx).default_value(text));
                let changed = cx.subscribe(&input, move |this, input, event, cx| {
                    if matches!(event, InputEvent::Change) {
                        let text = input.read(cx).value().to_string();
                        this.change_field(field, &text);
                        cx.notify();
                    }
                });
                FieldBox {
                    field,
                    input,
                    is_read,
                    _changed: changed,
                }
            })
            .collect();
        cx.notify();
    }

    // MUST KILL: another track can't be selected while a field of this one isn't valid
    fn are_fields_read(&self) -> bool {
        self.advanced.fields.iter().all(|field| field.is_read)
    }

    fn change_field(&mut self, field: TrackField, text: &str) {
        let is_file = field.kind() == FieldKind::File && !text.trim().is_empty();
        let text = match self.named_file(text) {
            Some(file) if is_file => Some(file.to_string_lossy().into_owned()),
            _ if is_file => None,
            _ => Some(text.to_owned()),
        };
        let track = self.advanced.track;
        let track = track.and_then(|at| self.plan.tracks.get_mut(at));
        let is_read = track
            .zip(text)
            .is_some_and(|(track, text)| field.set(track, &text));
        let mut fields = self.advanced.fields.iter_mut();
        if let Some(shown) = fields.find(|shown| shown.field == field) {
            shown.is_read = is_read;
        }
    }

    fn move_track(&mut self, from: usize, to: usize, window: &mut Window, cx: &mut Context<Self>) {
        let is_there = from.max(to) < self.plan.tracks.len();
        if from == to || !is_there || !self.are_fields_read() {
            return;
        }
        let track = self.plan.tracks.remove(from);
        self.plan.tracks.insert(to, track);
        let fields = self.fields.remove(from);
        self.fields.insert(to, fields);
        self.select_track(Some(to), window, cx);
    }

    pub(super) fn toggle_track(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(track) = self.plan.tracks.get_mut(index) else {
            return;
        };
        track.keep = !track.keep;
        if track.track_type == TrackType::Subtitles {
            self.check_the_fonts(cx);
        }
        cx.notify();
    }

    fn tree_order(&self) -> Vec<(PathBuf, Vec<usize>)> {
        let mut files: Vec<(PathBuf, Vec<usize>)> = Vec::new();
        let video = self.video.iter().map(|video| video.file.clone());
        let added = self.video.iter().flat_map(|video| &video.added);
        let added = added.map(|added| added.muxed.clone());
        for file in video.chain([self.script.ass.clone()]).chain(added) {
            files.push((file, Vec::new()));
        }
        for (index, track) in self.plan.tracks.iter().enumerate() {
            let mut files = files.iter_mut();
            if let Some((_, tracks)) = files.find(|(file, _)| *file == track.source_file) {
                tracks.push(index);
            }
        }
        files
    }

    fn on_tree_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let order: Vec<usize> = self
            .tree_order()
            .into_iter()
            .flat_map(|(_, tracks)| tracks)
            .collect();
        let Some(track) = self.advanced.track else {
            return;
        };
        let at = order.iter().position(|index| *index == track).unwrap_or(0);
        let (key, alt) = (event.keystroke.key.as_str(), event.keystroke.modifiers.alt);
        let to = match key {
            "up" if alt => return self.move_track(track, track.saturating_sub(1), window, cx),
            "down" if alt => return self.move_track(track, track + 1, window, cx),
            "space" => return self.toggle_track(track, cx),
            "up" => at.saturating_sub(1),
            "down" => at + 1,
            "home" => 0,
            "end" => order.len().saturating_sub(1),
            _ => return,
        };
        if let Some(index) = order.get(to).filter(|_| self.are_fields_read()) {
            self.select_track(Some(*index), window, cx);
        }
        cx.stop_propagation();
    }

    fn shown_file(&self, file: &Path) -> String {
        if file == self.script.ass {
            return self.script.title.clone();
        }
        let added = self.video.iter().flat_map(|video| &video.added);
        let mut added = added.filter(|added| added.muxed == file);
        name_of(added.next().map_or(file, |added| &added.file))
    }

    pub(super) fn track_label(&self, track: &MuxTrackPlan, cx: &App) -> SharedString {
        let what = if track.from_source || track.source_file == self.script.ass {
            tr(cx, text::track_type(track.track_type)).to_string()
        } else {
            self.shown_file(&track.source_file)
        };
        format!("{what} · {}", track.codec).into()
    }

    fn tree_track(
        &self,
        index: usize,
        plan: &MuxPlan,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = palette(cx);
        let muted = active_theme(cx).roles.muted();
        let track = &plan.tracks[index];
        let name = track.name.clone().filter(|name| !name.is_empty());
        let label = match name {
            Some(name) => format!("{name} · {}", track.codec),
            None => track.codec.clone(),
        };
        let label = SharedString::from(label);
        let number = plan.tracks[..index].iter().filter(|track| track.keep);
        let number = track.keep.then(|| (number.count() + 1).to_string());
        let marks = [
            (track.flags.default, "matroska-mux-flag-default"),
            (track.flags.forced, "matroska-mux-flag-forced"),
        ];
        let marks: Vec<SharedString> = marks
            .into_iter()
            .filter(|(flag, _)| *flag == Some(true) && track.keep)
            .map(|(_, id)| tr(cx, id))
            .collect();
        let language = track.language.clone().unwrap_or_default();
        let is_selected = self.advanced.track == Some(index);
        let chosen = active_theme(cx).roles.select().to_hsla();
        let weak = cx.entity().downgrade();
        let keep = check_box(
            ("mux-tree-keep", index),
            track.keep,
            SharedString::default(),
            move |_, cx| {
                let _ = weak.update(cx, |this, cx| this.toggle_track(index, cx));
            },
        );
        let glyph = icon(
            type_icon(track.track_type),
            14.0,
            muted,
            p.raw_accent,
            window,
            cx,
        );
        let small = dialog_text_size(11.0, cx);
        row(cx)
            .id(("mux-tree-track", index))
            .role(accesskit::Role::TreeItem)
            .aria_label(label.clone())
            .aria_level(2)
            .aria_selected(is_selected)
            .when(
                is_selected && self.advanced.tree_focus.is_focused(window),
                |line| line.aria_active_descendant(),
            )
            .when(is_selected, |line| line.bg(chosen))
            .when(!is_selected, |line| {
                line.hover(move |line| line.bg(p.hover))
            })
            .items_center()
            .gap(px(6.0))
            .w_full()
            .h(px(ROW_HEIGHT))
            .px(px(8.0))
            .child(
                div()
                    .w(px(18.0))
                    .flex_none()
                    .text_size(small)
                    .text_color(p.muted)
                    .children(number),
            )
            .child(div().flex_none().w(px(18.0)).child(keep))
            .children(glyph)
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .when(!track.keep, |label| label.text_color(p.muted))
                    .child(label.clone()),
            )
            .children(marks.into_iter().map(|mark| {
                div()
                    .flex_none()
                    .px(px(4.0))
                    .rounded(px(3.0))
                    .border_1()
                    .border_color(p.line)
                    .text_size(small)
                    .text_color(p.muted)
                    .child(mark)
            }))
            .child(div().flex_1())
            .child(
                div()
                    .flex_none()
                    .text_size(small)
                    .text_color(p.muted)
                    .child(language),
            )
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                window.focus(&this.advanced.tree_focus, cx);
                if this.are_fields_read() {
                    this.select_track(Some(index), window, cx);
                }
            }))
            .drag_over::<DraggedTrack>(move |line, _, _, _| line.bg(p.hover))
            .on_drop(
                cx.listener(move |this, dragged: &DraggedTrack, window, cx| {
                    this.move_track(dragged.index, index, window, cx);
                }),
            )
            .on_drag(DraggedTrack { index, name: label }, |dragged, _, _, cx| {
                let dragged = dragged.clone();
                cx.new(|_| dragged)
            })
            .into_any_element()
    }

    fn appended_rows(
        &self,
        plan: &MuxPlan,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let p = palette(cx);
        let muted = active_theme(cx).roles.muted();
        let rows = plan.appended.iter().enumerate().map(|(at, file)| {
            let weak = cx.entity().downgrade();
            let removed = file.clone();
            let label = tr(cx, "matroska-mux-remove-file");
            let remove =
                Button::new(("mux-remove-appended", at), label).on_click(move |_, _, cx| {
                    let _ = weak.update(cx, |this, cx| this.remove_appended(&removed, cx));
                });
            let name = tr_args(cx, "matroska-mux-appended", &[("file", name_of(file))]);
            row(cx)
                .items_center()
                .gap(px(6.0))
                .w_full()
                .h(px(ROW_HEIGHT))
                .px(px(8.0))
                .children(icon("file-video", 14.0, muted, p.raw_accent, window, cx))
                .child(div().flex_1().min_w_0().truncate().child(name))
                .child(remove)
                .into_any_element()
        });
        rows.collect()
    }

    fn tree(&self, plan: &MuxPlan, window: &Window, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let muted = active_theme(cx).roles.muted();
        let mut rows = Vec::new();
        for (at, (file, tracks)) in self.tree_order().into_iter().enumerate() {
            let role = if at == 0 { "file-video" } else { "file-other" };
            let weak = cx.entity().downgrade();
            let removed = file.clone();
            let remove = self.may_remove(&file).then(|| {
                Button::new(("mux-remove-file", at), tr(cx, "matroska-mux-remove-file")).on_click(
                    move |_, window, cx| {
                        let _ = weak.update(cx, |this, cx| this.remove_file(&removed, window, cx));
                    },
                )
            });
            rows.push(
                row(cx)
                    .items_center()
                    .gap(px(6.0))
                    .w_full()
                    .h(px(ROW_HEIGHT))
                    .px(px(8.0))
                    .children(icon(role, 14.0, muted, p.raw_accent, window, cx))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child(self.shown_file(&file)),
                    )
                    .children(remove)
                    .into_any_element(),
            );
            for index in tracks {
                rows.push(self.tree_track(index, plan, window, cx));
            }
            if at == 0 {
                rows.extend(self.appended_rows(plan, window, cx));
            }
        }
        let scroll = &self.advanced.tree_scroll;
        let bar = ScrollBar::vertical("mux-tree-bar", scroll);
        let list = scroll_list(
            div().relative().size_full(),
            "mux-tree-list",
            scroll,
            bar,
            0.0,
            rows,
        );
        let weak = cx.entity().downgrade();
        let add = icon_text_button(
            "mux-add-files",
            "add",
            tr(cx, "matroska-mux-add-files"),
            self.is_read(),
            window,
            cx,
            move |_, window, cx| {
                let _ = weak.update(cx, |this, cx| this.browse_files(window, cx));
            },
        );
        let weak = cx.entity().downgrade();
        let append = icon_text_button(
            "mux-append-files",
            "add",
            tr(cx, "matroska-mux-append-files"),
            self.is_read(),
            window,
            cx,
            move |_, window, cx| {
                let _ = weak.update(cx, |this, cx| this.browse_appended(window, cx));
            },
        );
        div()
            .w(px(TREE_WIDTH))
            .flex_none()
            .flex()
            .flex_col()
            .map(|tree| match program_direction(cx).is_rtl() {
                true => tree.border_l_1(),
                false => tree.border_r_1(),
            })
            .border_color(p.line)
            .child(
                row(cx)
                    .flex_none()
                    .items_center()
                    .justify_between()
                    .px(px(8.0))
                    .py(px(6.0))
                    .flex_wrap()
                    .gap(px(6.0))
                    .child(section_label(tr(cx, "matroska-mux-tracks"), cx))
                    .child(row(cx).flex_wrap().gap(px(6.0)).child(add).child(append)),
            )
            .child(
                div()
                    .id("mux-tree")
                    .role(accesskit::Role::Tree)
                    .aria_label(tr(cx, "matroska-mux-tracks"))
                    .track_focus(&self.advanced.tree_focus)
                    .on_key_down(cx.listener(Self::on_tree_key))
                    .flex_1()
                    .min_h_0()
                    .child(list),
            )
    }

    fn labelled(id: &str, cx: &App) -> Div {
        let label = div()
            .w(px(LABEL_WIDTH))
            .flex_none()
            .text_color(palette(cx).muted)
            .child(tr(cx, id));
        row(cx).items_center().gap(px(8.0)).child(label)
    }

    fn browse_button(
        id: &'static str,
        cx: &mut Context<Self>,
        put: impl Fn(&mut Self, String, &mut Window, &mut Context<Self>) + Clone + 'static,
    ) -> Button {
        let weak = cx.entity().downgrade();
        Button::new(id, tr(cx, "matroska-mux-browse")).on_click(move |_, window, cx| {
            let put = put.clone();
            let _ = weak.update(cx, |this, cx| {
                let any = vec![FileFilter::new("matroska-mux-all-files", ["*"])];
                this.browse(false, any, window, cx, move |this, files, window, cx| {
                    if let Some(file) = files.first() {
                        put(this, file.to_string_lossy().into_owned(), window, cx);
                    }
                });
            });
        })
    }

    fn field_row(&self, field: TrackField, track: &MuxTrackPlan, cx: &mut Context<Self>) -> Div {
        let label = field_name(field);
        let id = ElementId::Name(format!("mux-{label}").into());
        let enabled = track.keep;
        let weak = cx.entity().downgrade();
        let put = move |text: &str, cx: &mut App| {
            let _ = weak.update(cx, |this, cx| {
                this.change_field(field, text);
                cx.notify();
            });
        };
        match field.kind() {
            FieldKind::Switch => {
                let is_on = !matches!(field.text(track).as_str(), "" | "no");
                let tick = check_box(id, is_on, tr(cx, label), move |_, cx| {
                    put(if is_on { "" } else { "yes" }, cx);
                });
                row(cx).child(tick.disabled(!enabled))
            }
            FieldKind::Choice(values) => {
                let mut names = vec![tr(cx, "matroska-mux-by-mkvmerge")];
                names.extend(values.iter().map(|value| tr(cx, choice_name(field, value))));
                let now = field.text(track);
                let current = match values.iter().position(|value| *value == now) {
                    Some(at) => Some(at + 1),
                    None => now.is_empty().then_some(0),
                };
                let mut picker = ComboBox::new(id, names, current)
                    .aria_label(tr(cx, label))
                    .min_width(FIELD_WIDTH)
                    .disabled(!enabled)
                    .on_select(move |index, _, cx| {
                        let value = index.checked_sub(1).map_or("", |at| values[at]);
                        put(value, cx);
                    });
                if current.is_none() {
                    picker = picker.display_text(now);
                }
                Self::labelled(label, cx).child(picker)
            }
            FieldKind::Text | FieldKind::File => {
                let mut fields = self.advanced.fields.iter();
                let Some(shown) = fields.find(|shown| shown.field == field) else {
                    return row(cx);
                };
                let input = TextField::new(id, &shown.input)
                    .aria_label(tr(cx, label))
                    .disabled(!enabled)
                    .error(!shown.is_read);
                let browse = (field.kind() == FieldKind::File && enabled).then(|| {
                    let input = shown.input.clone();
                    Self::browse_button(label, cx, move |this, file, window, cx| {
                        this.change_field(field, &file);
                        input.update(cx, |input, cx| input.set_value(file, window, cx));
                    })
                });
                Self::labelled(label, cx).child(
                    row(cx)
                        .w(px(FIELD_WIDTH))
                        .child(div().flex_1().min_w_0().child(input))
                        .children(browse),
                )
            }
        }
    }

    fn flags(&self, index: usize, track: &MuxTrackPlan, cx: &mut Context<Self>) -> Div {
        let mut flags = row(cx).flex_wrap().gap_y(px(4.0));
        for (at, (name, flag)) in FLAGS.into_iter().enumerate() {
            let weak = cx.entity().downgrade();
            let on = is_on(track, flag, name);
            let tick = check_box(("mux-flag", at), on, tr(cx, name), move |_, cx| {
                let _ = weak.update(cx, |this, cx| {
                    if let Some(track) = this.plan.tracks.get_mut(index) {
                        *flag(&mut track.flags) = Some(!on);
                    }
                    this.flag_was_clicked(index, flag);
                    cx.notify();
                });
            });
            flags = flags.child(div().w(px(190.0)).child(tick.disabled(!track.keep)));
        }
        flags
    }

    fn properties(&self, plan: &MuxPlan, cx: &mut Context<Self>) -> AnyElement {
        let track = self.advanced.track;
        let track = track.and_then(|at| Some((at, plan.tracks.get(at)?)));
        let Some((index, track)) = track else {
            return div()
                .flex_1()
                .p(px(16.0))
                .text_color(palette(cx).muted)
                .child(tr(cx, "matroska-mux-select-track"))
                .into_any_element();
        };
        let mut groups: Vec<Div> = Vec::new();
        for (group, fields) in field_groups(track.track_type) {
            let mut section = div()
                .flex()
                .flex_col()
                .gap(px(6.0))
                .child(section_label(tr(cx, group_name(group)), cx));
            if let Some(shown) = self
                .fields
                .get(index)
                .filter(|_| group == FieldGroup::General)
            {
                let name = "matroska-mux-field-name";
                let language = "matroska-mux-field-language";
                let name_field = TextField::new("mux-track-name", &shown.name)
                    .aria_label(tr(cx, name))
                    .disabled(!track.keep);
                let recent = self.project_languages();
                let picker =
                    language_box_with_recent("mux-track-language", &shown.language, &recent, cx);
                section = section
                    .child(
                        Self::labelled(name, cx).child(div().w(px(FIELD_WIDTH)).child(name_field)),
                    )
                    .child(
                        Self::labelled(language, cx)
                            .child(div().w(px(FIELD_WIDTH)).child(picker.disabled(!track.keep))),
                    );
            }
            for field in fields {
                section = section.child(self.field_row(*field, track, cx));
            }
            if group == FieldGroup::General {
                section = section.child(self.flags(index, track, cx));
            }
            groups.push(section);
        }
        let column = || {
            div()
                .flex_1()
                .min_w(px(400.0))
                .flex()
                .flex_col()
                .gap(px(16.0))
        };
        let is_second = |index: &usize| matches!(index, 1) || *index >= 3;
        let (mut first, mut second) = (column(), column());
        for (index, group) in groups.into_iter().enumerate() {
            if is_second(&index) {
                second = second.child(group);
            } else {
                first = first.child(group);
            }
        }
        row(cx)
            .id("mux-properties")
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_y_scroll()
            .items_start()
            .gap(px(16.0))
            .p(px(12.0))
            .child(first)
            .child(second)
            .into_any_element()
    }

    fn option_box(
        &self,
        id: &'static str,
        option: &'static str,
        is_known: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let is_on = self.plan.additional_options.iter().any(|on| on == option);
        let weak = cx.entity().downgrade();
        let tick = check_box(id, is_on, tr(cx, id), move |window, cx| {
            let _ = weak.update(cx, |this, cx| {
                let options = &mut this.plan.additional_options;
                if is_on {
                    options.retain(|on| on != option);
                } else {
                    options.push(option.to_owned());
                }
                let text = this.plan.additional_options_text();
                let mut outputs = this.advanced.outputs.iter_mut();
                let shown = outputs.find(|output| output.field == OutputField::Options);
                if let Some(output) = shown {
                    output.is_read = true;
                    let input = output.input.clone();
                    input.update(cx, |input, cx| input.set_value(text, window, cx));
                }
                cx.notify();
            });
        });
        tick.disabled(!is_known)
    }

    fn split_row(&self, output: &FieldBox<OutputField>, cx: &mut Context<Self>) -> Div {
        const LABEL: &str = "matroska-mux-field-split";
        let mut names = vec![tr(cx, "matroska-mux-split-none")];
        names.extend(SPLIT_NAMES.map(|name| tr(cx, name)));
        let mode = self.advanced.split_mode;
        let weak = cx.entity().downgrade();
        let input = output.input.clone();
        let picker = ComboBox::new("mux-split", names, Some(mode.map_or(0, |mode| mode + 1)))
            .aria_label(tr(cx, LABEL))
            .min_width(FIELD_WIDTH)
            .on_select(move |index, window, cx| {
                let mode = index.checked_sub(1);
                let places = mode.map_or("", |mode| SPLIT_MODES[mode].1);
                let _ = weak.update(cx, |this, cx| {
                    this.advanced.split_mode = mode;
                    this.change_output(OutputField::Split, places, window, cx);
                    cx.notify();
                });
                input.update(cx, |input, cx| input.set_value(places, window, cx));
            });
        let places = TextField::new("mux-split-places", &output.input)
            .aria_label(tr(cx, "matroska-mux-field-split-places"))
            .disabled(mode.is_none())
            .error(!output.is_read);
        Self::labelled(LABEL, cx)
            .child(picker)
            .child(div().flex_1().min_w_0().child(places))
    }

    fn output_page(&self, plan: &MuxPlan, cx: &mut Context<Self>) -> Div {
        let column = || div().flex_1().min_w_0().flex().flex_col().gap(px(8.0));
        let mut more = column();
        for output in &self.advanced.outputs {
            let (label, id) = match output.field {
                OutputField::Split => {
                    more = more.child(self.split_row(output, cx));
                    continue;
                }
                OutputField::GlobalTags => ("matroska-mux-field-global-tags", "mux-global-tags"),
                OutputField::SegmentInfo => ("matroska-mux-field-segment-info", "mux-segment-info"),
                OutputField::SegmentUid => ("matroska-mux-field-segment-uid", "mux-segment-uid"),
                OutputField::PreviousUid => ("matroska-mux-field-previous-uid", "mux-previous-uid"),
                OutputField::NextUid => ("matroska-mux-field-next-uid", "mux-next-uid"),
                OutputField::Options => ("matroska-mux-field-options", "mux-options"),
            };
            let input = TextField::new(id, &output.input)
                .aria_label(tr(cx, label))
                .error(!output.is_read);
            let field = output.field;
            let shown = output.input.clone();
            let has_browse = matches!(field, OutputField::GlobalTags | OutputField::SegmentInfo);
            let browse = has_browse.then(|| {
                Self::browse_button(label, cx, move |this, file, window, cx| {
                    this.change_output(field, &file, window, cx);
                    shown.update(cx, |input, cx| input.set_value(file, window, cx));
                })
            });
            more = more.child(
                Self::labelled(label, cx)
                    .child(div().flex_1().min_w_0().child(input))
                    .children(browse),
            );
        }
        let version = self.tools.as_ref().map(|tools| tools.version);
        let stops = version.is_some_and(|version| version >= STOP_AFTER_VIDEO_MIN_VERSION);
        let more = more.child(
            row(cx)
                .gap(px(24.0))
                .child(self.option_box("matroska-mux-webm", WEBM, true, cx))
                .child(self.option_box(
                    "matroska-mux-stop-after-video",
                    STOP_AFTER_VIDEO,
                    stops,
                    cx,
                )),
        );
        row(cx)
            .items_start()
            .gap(px(24.0))
            .child(
                column()
                    .child(self.output_step(cx))
                    .child(self.in_place_row(plan, cx)),
            )
            .child(more)
    }

    fn pages(&self, plan: &MuxPlan, window: &Window, cx: &mut Context<Self>) -> Div {
        let pages = [
            (Page::Output, "matroska-mux-tab-output"),
            (Page::Attachments, "matroska-mux-tab-attachments"),
            (Page::Chapters, "matroska-mux-tab-chapters"),
        ];
        let attachments = plan.source_attachments.iter().filter(|a| a.keep).count()
            + plan.attachments.iter().filter(|a| a.keep).count();
        let tabs = pages.map(|(page, id)| {
            let name = tr(cx, id);
            match page {
                Page::Attachments => Tab::new(format!("{name} · {attachments}")),
                _ => Tab::new(name),
            }
        });
        let current = pages
            .iter()
            .position(|(page, _)| *page == self.advanced.page);
        let weak = cx.entity().downgrade();
        let bar = TabBar::new("mux-pages", tabs.to_vec(), current.unwrap_or(0))
            .aria_label(tr(cx, "matroska-mux-window-title"))
            .on_select(move |index, _, cx| {
                let _ = weak.update(cx, |this, cx| {
                    this.advanced.page = pages[index].0;
                    cx.notify();
                });
            });
        let page = match self.advanced.page {
            Page::Output => self.output_page(plan, cx),
            Page::Attachments => self.attachments_page(plan, window, cx),
            Page::Chapters => self.chapters_step(plan, cx),
        };
        div()
            .flex_none()
            .h(px(TABS_HEIGHT))
            .flex()
            .flex_col()
            .border_t_1()
            .border_color(palette(cx).line)
            .child(div().flex_none().w(px(420.0)).child(bar))
            .child(
                div()
                    .id("mux-page")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .p(px(12.0))
                    .child(page),
            )
    }

    fn legacy_types_box(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let is_on = self.plan.legacy_font_types;
        let weak = cx.entity().downgrade();
        let version = self.tools.as_ref().map(|tools| tools.version);
        let is_known = version.is_some_and(|version| version >= LEGACY_FONT_TYPES_MIN_VERSION);
        let name = if is_known {
            tr(cx, "matroska-mux-legacy-font-types")
        } else {
            let needed = LEGACY_FONT_TYPES_MIN_VERSION.to_string();
            let args = [("version", needed)];
            tr_args(cx, "matroska-mux-legacy-font-types-need", &args)
        };
        let tick = check_box("mux-legacy-font-types", is_on, name, move |_, cx| {
            let _ = weak.update(cx, |this, cx| {
                this.plan.legacy_font_types = !is_on;
                cx.notify();
            });
        });
        tick.disabled(!is_known)
    }

    fn subset_box(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let is_on = self.plan.subset_fonts;
        let weak = cx.entity().downgrade();
        let name = tr(cx, "matroska-mux-subset-fonts");
        check_box("mux-subset-fonts", is_on, name, move |_, cx| {
            let _ = weak.update(cx, |this, cx| {
                this.plan.subset_fonts = !is_on;
                cx.notify();
            });
        })
    }

    fn attachments_page(&self, plan: &MuxPlan, window: &Window, cx: &mut Context<Self>) -> Div {
        let muted = palette(cx).muted;
        let shown_as_fonts = self.attachments_in_font_check();
        let mut rows = div()
            .flex()
            .flex_col()
            .gap(px(4.0))
            .child(self.font_line(window, cx))
            .child(self.font_rows(cx))
            .child(self.legacy_types_box(cx))
            .child(self.subset_box(cx));
        for (at, added) in self.advanced.attachments.iter().enumerate() {
            let mut line = row(cx).items_center().gap(px(8.0));
            for ((input, _), (_, label, width)) in added.inputs.iter().zip(ATTACHMENT_FIELDS) {
                let id = ElementId::Name(format!("mux-attached-{label}-{at}").into());
                let field = TextField::new(id, input).aria_label(tr(cx, label));
                let is_empty = input.read(cx).value().trim().is_empty();
                let is_needed = label != "matroska-mux-field-description";
                line = line.child(div().w(px(width)).child(field.error(is_empty && is_needed)));
            }
            let weak = cx.entity().downgrade();
            let path = added.path.clone();
            let remove = tr(cx, "matroska-mux-remove-file");
            let remove = Button::new(("mux-remove-attachment", at), remove).on_click(
                move |_, window, cx| {
                    let _ = weak.update(cx, |this, cx| {
                        this.stop_attaching(&path);
                        this.show_attachments_in_fields(window, cx);
                        cx.notify();
                    });
                },
            );
            rows = rows.child(line.child(remove));
        }
        for (index, attachment) in plan.source_attachments.iter().enumerate() {
            if shown_as_fonts.contains(&index) {
                continue;
            }
            let weak = cx.entity().downgrade();
            let keep = attachment.keep;
            let name = SharedString::from(attachment.name.clone());
            let tick = check_box(("mux-attachment", index), keep, name, move |_, cx| {
                let _ = weak.update(cx, |this, cx| {
                    if let Some(attachment) = this.plan.source_attachments.get_mut(index) {
                        attachment.keep = !keep;
                    }
                    cx.notify();
                });
            });
            let args = [("file", self.shown_file(&attachment.source_file))];
            let from = tr_args(cx, "matroska-mux-attachment-from", &args);
            rows = rows.child(
                row(cx)
                    .items_center()
                    .gap(px(10.0))
                    .child(div().w(px(300.0)).min_w_0().child(tick))
                    .child(div().text_color(muted).child(from)),
            );
        }
        let weak = cx.entity().downgrade();
        let add = icon_text_button(
            "mux-add-attachment",
            "add",
            tr(cx, "matroska-mux-add-attachment"),
            self.is_read(),
            window,
            cx,
            move |_, window, cx| {
                let _ = weak.update(cx, |this, cx| {
                    let any = vec![FileFilter::new("matroska-mux-all-files", ["*"])];
                    this.browse(true, any, window, cx, |this, files, window, cx| {
                        this.attach_files(files, window, cx);
                    });
                });
            },
        );
        rows.child(row(cx).child(add))
    }

    pub(super) fn advanced_view(
        &self,
        plan: &MuxPlan,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = palette(cx);
        let line = p.line;
        let problems = self.problems(plan, cx).into_iter();
        let problems = problems.map(|problem| {
            row(cx)
                .flex_none()
                .items_center()
                .gap(px(6.0))
                .px(px(12.0))
                .py(px(6.0))
                .text_color(p.raw_danger.to_hsla())
                .children(icon(
                    "notice-warning",
                    14.0,
                    p.raw_danger,
                    p.raw_danger,
                    window,
                    cx,
                ))
                .child(div().flex_1().min_w_0().child(problem))
        });
        let problems: Vec<Div> = problems.collect();
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .border_1()
            .border_color(line)
            .rounded(px(5.0))
            .children(problems)
            .child(
                row(cx)
                    .flex_1()
                    .min_h_0()
                    .child(self.tree(plan, window, cx))
                    .child(self.properties(plan, cx)),
            )
            .child(self.pages(plan, window, cx))
    }

    fn browse(
        &mut self,
        multiple: bool,
        filters: Vec<FileFilter>,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, Vec<PathBuf>, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let request = OpenFileRequest {
            role: FileDialogRole::Custom("muxFiles"),
            prompt_ftl: Cow::Borrowed("matroska-mux-choose-files"),
            filters,
            multiple,
            initial_dir: None,
        };
        let video = self.video.as_ref().map(|video| video.file.as_path());
        let start = video.and_then(Path::parent);
        let start = start.map(Path::to_path_buf).unwrap_or_default();
        let prompt = tr(cx, &request.prompt_ftl);
        let done = self.on_all_picked(window, cx, then);
        if let Some(dialogs) = dialogs(cx) {
            dialogs.open_files(request, start, prompt, cx, done);
        }
    }

    fn browse_appended(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.browse(true, video_filters(), window, cx, |this, files, _, cx| {
            this.append_files(files, cx);
        });
    }

    pub(super) fn browse_files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let endings = [
            "hss", "ass", "ssa", "srt", "vtt", "sup", "sub", "idx", "mkv", "mka", "mks", "mp4",
            "m4a", "aac", "ac3", "eac3", "dts", "flac", "opus", "ogg", "wav", "mp3", "thd",
        ];
        let filters = vec![
            FileFilter::new("matroska-mux-track-files", endings),
            FileFilter::new("matroska-mux-all-files", ["*"]),
        ];
        self.browse(true, filters, window, cx, |this, files, window, cx| {
            this.add_files(files, window, cx);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn segment_uid_options_round_trip_without_touching_other_options() {
        let mut options = vec!["--webm".to_owned(), "--segment-uid=0x01".to_owned()];
        assert_eq!(option_value(&options, SEGMENT_UID), "0x01");
        assert_eq!(option_value(&options, LINK_TO_PREVIOUS), "");

        set_option_value(&mut options, SEGMENT_UID, "0x02,0x03");
        set_option_value(&mut options, LINK_TO_PREVIOUS, "0x10");
        set_option_value(&mut options, LINK_TO_NEXT, "0x20");
        assert_eq!(
            options,
            [
                "--webm",
                "--segment-uid",
                "0x02,0x03",
                "--link-to-previous",
                "0x10",
                "--link-to-next",
                "0x20",
            ]
        );
        assert_eq!(option_value(&options, SEGMENT_UID), "0x02,0x03");
        assert_eq!(option_value(&options, LINK_TO_PREVIOUS), "0x10");
        assert_eq!(option_value(&options, LINK_TO_NEXT), "0x20");

        set_option_value(&mut options, LINK_TO_PREVIOUS, "  ");
        assert_eq!(option_value(&options, LINK_TO_PREVIOUS), "");
        assert_eq!(
            options,
            [
                "--webm",
                "--segment-uid",
                "0x02,0x03",
                "--link-to-next",
                "0x20",
            ]
        );
    }
}
