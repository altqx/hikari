use crate::diagnostics::{HssDiagnostic, ReadOnlyReason};
use crate::generated_change::ChangeBlock;
use crate::graph_scope::is_same_style;
use crate::id::HssId;
use crate::time::format_hss_number;
use hikari_ass::{extradata_line, parse_extradata_line};
use hikari_subtitle::{
    DocumentParts, DocumentTime, Extradata, ExtradataEntry, FormatRecord, IntField, Line, LineId,
    LineVisibility, PropertyRecord, Record, Section, SectionKind, Sections, SourceSpan,
    StyleRecord, SubtitleFormat, TextEncoding, TimeField,
};
use std::collections::HashMap;
use std::sync::Arc;

pub const CURRENT_VERSION: u32 = 1;
pub const CURRENT_ENGINE: u32 = 1;

/// An arbitrary `x-*`, plugin, or unknown field or flag kept verbatim on round-trip.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExtraItem {
    Field {
        key: String,
        value: Option<String>,
        body: Vec<String>,
        comments: Vec<String>,
    },
    Flag {
        key: String,
        comments: Vec<String>,
    },
}

impl ExtraItem {
    pub fn key(&self) -> &str {
        match self {
            Self::Field { key, .. } | Self::Flag { key, .. } => key,
        }
    }
}

/// Source tracking, attached comments, and extension items shared by every `.hss` block.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BlockMeta {
    pub span: SourceSpan,
    pub edited: bool,
    pub leading_comments: Vec<String>,
    pub field_comments: Vec<(String, Vec<String>)>,
    pub trailing_comments: Vec<String>,
    pub x_items: Vec<ExtraItem>,
    pub unknown_items: Vec<ExtraItem>,
}

impl BlockMeta {
    pub fn edited_default() -> Self {
        Self {
            edited: true,
            ..Self::default()
        }
    }

    /// The comments above the `nth` field with a key that may repeat, counted from 0.
    pub fn comments_at(&self, key: &str, nth: usize) -> &[String] {
        self.field_comments
            .iter()
            .filter(|(k, _)| k == key)
            .nth(nth)
            .map_or(&[], |(_, c)| c.as_slice())
    }

    pub fn comments_for(&self, key: &str) -> &[String] {
        self.field_comments
            .iter()
            .find(|(k, _)| k == key)
            .map_or(&[], |(_, c)| c.as_slice())
    }
}

/// An external font or graphic asset referenced by relative path and SHA-256 hex digest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HashedFile {
    pub path: String,
    pub sha256: String,
}

/// An `include: path [offset]` header directive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IncludeSpec {
    pub path: String,
    pub offset: DocumentTime,
}

/// A `video-check: <frames> <fps> <duration>` header entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VideoCheck {
    pub frames: u64,
    pub fps: String,
    pub duration: DocumentTime,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Collisions {
    #[default]
    Normal,
    Reverse,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct HssHeader {
    pub requires: Vec<String>,
    pub seed: Option<HssId>,
    pub engine: u32,
    pub title: Option<String>,
    pub original_script: Option<String>,
    pub original_translation: Option<String>,
    pub original_editing: Option<String>,
    pub original_timing: Option<String>,
    pub synch_point: Option<String>,
    pub updated_by: Option<String>,
    pub update_details: Option<String>,
    pub episode: Option<String>,
    pub language: Option<String>,
    pub source_language: Option<String>,
    pub playres: Option<(u32, u32)>,
    pub layoutres: Option<(u32, u32)>,
    pub wrap: u8,
    pub scaled_border: bool,
    pub ycbcr: Option<String>,
    pub collisions: Collisions,
    pub kerning: Option<bool>,
    pub timer: Option<f64>,
    pub cps: Option<(u32, u32)>,
    pub line_length: Option<u32>,
    pub max_lines: Option<u32>,
    pub video: Option<String>,
    pub audio: Option<String>,
    pub keyframes: Option<String>,
    pub timecodes: Option<String>,
    pub video_check: Option<VideoCheck>,
    pub video_aspect: Option<f64>,
    pub honya: Option<String>,
    pub automation: Vec<String>,
    pub export_steps: Vec<String>,
    pub font_files: Vec<HashedFile>,
    pub graphic_files: Vec<HashedFile>,
    pub includes: Vec<IncludeSpec>,
    pub meta: BlockMeta,
}

impl HssHeader {
    pub fn with_defaults() -> Self {
        Self {
            engine: CURRENT_ENGINE,
            scaled_border: true,
            ..Self::default()
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum TextDirection {
    #[default]
    Auto,
    Ltr,
    Rtl,
}

#[derive(Debug, Clone, PartialEq)]
pub struct StyleBlock {
    pub name: String,
    pub font_size: f64,
    pub font_name: String,
    pub primary_colour: String,
    pub secondary_colour: String,
    pub outline_colour: String,
    pub back_colour: String,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strikeout: bool,
    pub weight: Option<i32>,
    pub scale_x: f64,
    pub scale_y: f64,
    pub spacing: f64,
    pub angle: f64,
    pub border_style: i32,
    pub outline: f64,
    pub shadow: f64,
    pub align: u8,
    pub margin_left: i64,
    pub margin_right: i64,
    pub margin_vertical: i64,
    pub encoding: i32,
    pub srv3: Option<String>,
    pub direction: TextDirection,
    pub vertical: bool,
    pub meta: BlockMeta,
}

impl StyleBlock {
    pub const DEFAULT_PRIMARY: &'static str = "&H00FFFFFF";
    pub const DEFAULT_SECONDARY: &'static str = "&H000000FF";
    pub const DEFAULT_OUTLINE: &'static str = "&H00000000";
    pub const DEFAULT_BACK: &'static str = "&H00000000";

    pub fn new(name: String, font_size: f64, font_name: String) -> Self {
        Self {
            name,
            font_size,
            font_name,
            primary_colour: Self::DEFAULT_PRIMARY.to_owned(),
            secondary_colour: Self::DEFAULT_SECONDARY.to_owned(),
            outline_colour: Self::DEFAULT_OUTLINE.to_owned(),
            back_colour: Self::DEFAULT_BACK.to_owned(),
            bold: false,
            italic: false,
            underline: false,
            strikeout: false,
            weight: None,
            scale_x: 100.0,
            scale_y: 100.0,
            spacing: 0.0,
            angle: 0.0,
            border_style: 1,
            outline: 2.0,
            shadow: 2.0,
            align: 2,
            margin_left: 10,
            margin_right: 10,
            margin_vertical: 10,
            encoding: 1,
            srv3: None,
            direction: TextDirection::Auto,
            vertical: false,
            meta: BlockMeta::default(),
        }
    }

    /// Projects this style onto a [`hikari_subtitle::StyleRecord`] in standard V4+ column order.
    pub fn to_ass_style_record(&self) -> StyleRecord {
        let font = if self.vertical && !self.font_name.starts_with('@') {
            format!("@{}", self.font_name)
        } else {
            self.font_name.clone()
        };
        let bold_val = match self.weight {
            Some(w) => w.to_string(),
            None if self.bold => "-1".to_owned(),
            None => "0".to_owned(),
        };
        let flag = |b: bool| if b { "-1" } else { "0" }.as_bytes().to_vec();
        let name_escaped = self.name.replace(',', ";");
        let fields = vec![
            name_escaped.as_bytes().to_vec(),
            font.into_bytes(),
            format_hss_number(self.font_size).into_bytes(),
            self.primary_colour.as_bytes().to_vec(),
            self.secondary_colour.as_bytes().to_vec(),
            self.outline_colour.as_bytes().to_vec(),
            self.back_colour.as_bytes().to_vec(),
            bold_val.into_bytes(),
            flag(self.italic),
            flag(self.underline),
            flag(self.strikeout),
            format_hss_number(self.scale_x).into_bytes(),
            format_hss_number(self.scale_y).into_bytes(),
            format_hss_number(self.spacing).into_bytes(),
            format_hss_number(self.angle).into_bytes(),
            self.border_style.to_string().into_bytes(),
            format_hss_number(self.outline).into_bytes(),
            format_hss_number(self.shadow).into_bytes(),
            self.align.to_string().into_bytes(),
            self.margin_left.to_string().into_bytes(),
            self.margin_right.to_string().into_bytes(),
            self.margin_vertical.to_string().into_bytes(),
            self.encoding.to_string().into_bytes(),
        ];
        StyleRecord {
            name: name_escaped.into_bytes(),
            fields,
            span: SourceSpan::default(),
            inserted: true,
            edited: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupBlock {
    pub id: HssId,
    pub name: String,
    pub parent: Option<HssId>,
    pub meta: BlockMeta,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineStatus {
    Draft,
    Translated,
    Edited,
    Checked,
    Final,
}

impl LineStatus {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "draft" => Some(Self::Draft),
            "translated" => Some(Self::Translated),
            "edited" => Some(Self::Edited),
            "checked" => Some(Self::Checked),
            "final" => Some(Self::Final),
            _ => None,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Draft => "draft",
            Self::Translated => "translated",
            Self::Edited => "edited",
            Self::Checked => "checked",
            Self::Final => "final",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineOrigin {
    AiTranscribed,
    AiTranslated,
    Imported,
}

impl LineOrigin {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "ai-transcribed" => Some(Self::AiTranscribed),
            "ai-translated" => Some(Self::AiTranslated),
            "imported" => Some(Self::Imported),
            _ => None,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::AiTranscribed => "ai-transcribed",
            Self::AiTranslated => "ai-translated",
            Self::Imported => "imported",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineBlock {
    pub id: HssId,
    pub start: DocumentTime,
    pub end: DocumentTime,
    pub style: String,
    pub layer: i64,
    pub actor: String,
    pub speaker: Option<String>,
    pub effect: String,
    pub margin_left: i64,
    pub margin_right: i64,
    pub margin_vertical: i64,
    pub group: Option<HssId>,
    pub comment: bool,
    pub bookmark: bool,
    pub hidden: bool,
    pub forced: bool,
    pub sound: bool,
    pub status: Option<LineStatus>,
    pub origin: Option<LineOrigin>,
    pub source: Option<String>,
    pub run_order: Option<String>,
    pub plane: Option<String>,
    pub motion_set: Option<String>,
    pub motion_original: Option<String>,
    pub text_format: Option<String>,
    pub text: String,
    pub meta: BlockMeta,
}

pub(crate) const RUN_ORDER_VERSION: &str = "1;";

impl LineBlock {
    /// Projects this `.hss` Line onto a [`hikari_subtitle::Line`], whose `text` is the original when it has a translation.
    pub fn to_subtitle_line(&self, line_id: LineId) -> Line {
        let (text, translation) = match &self.source {
            Some(source) => (source.as_str(), self.text.as_str()),
            None => (self.text.as_str(), ""),
        };
        let mut extra = Vec::new();
        if let Some(order) = &self.run_order {
            extra.push(Extradata {
                key: b"_hikari_tm_order".to_vec(),
                value: format!("{RUN_ORDER_VERSION}{order}").into_bytes(),
            });
        }
        if let Some(plane) = &self.plane {
            extra.push(Extradata {
                key: b"_aegi_perspective_ambient_plane".to_vec(),
                value: plane.as_bytes().to_vec(),
            });
        }
        Line {
            id: line_id,
            comment: self.comment,
            layer: IntField {
                lexeme: self.layer.to_string().into_bytes(),
                value: self.layer,
            },
            start: TimeField {
                lexeme: Vec::new(),
                value: self.start,
            },
            end: TimeField {
                lexeme: Vec::new(),
                value: self.end,
            },
            style: self.style.as_bytes().to_vec(),
            actor: self.actor.as_bytes().to_vec(),
            bookmark: self.bookmark,
            visibility: if self.hidden {
                LineVisibility::Hidden
            } else {
                LineVisibility::Visible
            },
            margin_left: IntField {
                lexeme: self.margin_left.to_string().into_bytes(),
                value: self.margin_left,
            },
            margin_right: IntField {
                lexeme: self.margin_right.to_string().into_bytes(),
                value: self.margin_right,
            },
            margin_vertical: IntField {
                lexeme: self.margin_vertical.to_string().into_bytes(),
                value: self.margin_vertical,
            },
            effect: self.effect.as_bytes().to_vec(),
            text: text.as_bytes().to_vec(),
            span: self.meta.span,
            edited: true,
            inserted: true,
            translation: translation.as_bytes().to_vec(),
            extra,
            ..Line::default()
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum KaraokeTag {
    #[default]
    K,
    Kf,
    Ko,
}

impl KaraokeTag {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "k" => Some(Self::K),
            "kf" | "K" => Some(Self::Kf),
            "ko" => Some(Self::Ko),
            _ => None,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::K => "k",
            Self::Kf => "kf",
            Self::Ko => "ko",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KaraokeHighlight {
    pub offset_cs: u64,
    pub reading: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KaraokeSyllable {
    pub offset_cs: u64,
    pub text: String,
    pub highlights: Vec<KaraokeHighlight>,
    pub fx: Option<String>,
    pub word_break_after: bool,
    pub extra_fields: Vec<(String, String)>,
    pub leading_comments: Vec<String>,
    pub word_break_comments: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KanjiGroup {
    pub syllable_count: u32,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KaraokeBlock {
    pub id: HssId,
    pub start: DocumentTime,
    pub end: DocumentTime,
    pub style: String,
    pub layer: i64,
    pub actor: String,
    pub effect: String,
    pub margin_left: i64,
    pub margin_right: i64,
    pub margin_vertical: i64,
    pub group: Option<HssId>,
    pub comment: bool,
    pub tag: KaraokeTag,
    pub syllables: Vec<KaraokeSyllable>,
    pub kanji_style: Option<String>,
    pub kanji: Vec<KanjiGroup>,
    pub kanji_skip: bool,
    pub translation_style: Option<String>,
    pub translation: Option<String>,
    pub meta: BlockMeta,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum NoteKind {
    #[default]
    Note,
    Qc,
    Review,
}

impl NoteKind {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "note" => Some(Self::Note),
            "qc" => Some(Self::Qc),
            "review" => Some(Self::Review),
            _ => None,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Note => "note",
            Self::Qc => "qc",
            Self::Review => "review",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NoteBlock {
    pub id: HssId,
    pub time: Option<DocumentTime>,
    pub line: Option<HssId>,
    pub kind: NoteKind,
    pub section: Option<String>,
    pub author: Option<String>,
    pub done: bool,
    pub text_lines: Vec<String>,
    pub meta: BlockMeta,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditionBlock {
    pub id: HssId,
    pub name: Option<String>,
    pub localized_names: Vec<(String, String)>,
    pub default: bool,
    pub hidden: bool,
    pub ordered: bool,
    pub meta: BlockMeta,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChapterBlock {
    pub id: HssId,
    pub start: DocumentTime,
    pub name: Option<String>,
    pub localized_names: Vec<(String, String)>,
    pub end: Option<DocumentTime>,
    pub parent: Option<HssId>,
    pub hidden: bool,
    pub disabled: bool,
    pub meta: BlockMeta,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum TemplateKind {
    #[default]
    Template,
    Code,
    Mixin,
}

impl TemplateKind {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "template" => Some(Self::Template),
            "code" => Some(Self::Code),
            "mixin" => Some(Self::Mixin),
            _ => None,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Template => "template",
            Self::Code => "code",
            Self::Mixin => "mixin",
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum TemplateClass {
    Once,
    PreLine,
    Line,
    #[default]
    Syl,
    Furi,
    Char,
    Word,
    LWord,
    LSyl,
    LChar,
    FuriChar,
}

impl TemplateClass {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "once" => Some(Self::Once),
            "pre-line" => Some(Self::PreLine),
            "line" => Some(Self::Line),
            "syl" => Some(Self::Syl),
            "furi" => Some(Self::Furi),
            "char" => Some(Self::Char),
            "word" => Some(Self::Word),
            "lword" => Some(Self::LWord),
            "lsyl" => Some(Self::LSyl),
            "lchar" => Some(Self::LChar),
            "furichar" => Some(Self::FuriChar),
            _ => None,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Once => "once",
            Self::PreLine => "pre-line",
            Self::Line => "line",
            Self::Syl => "syl",
            Self::Furi => "furi",
            Self::Char => "char",
            Self::Word => "word",
            Self::LWord => "lword",
            Self::LSyl => "lsyl",
            Self::LChar => "lchar",
            Self::FuriChar => "furichar",
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum TemplaterKind {
    #[default]
    Aegisub,
    Karaok,
    Ox539,
    Hikari,
}

impl TemplaterKind {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "aegisub" => Some(Self::Aegisub),
            "karaok" => Some(Self::Karaok),
            "0x539" => Some(Self::Ox539),
            "hikari" => Some(Self::Hikari),
            _ => None,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Aegisub => "aegisub",
            Self::Karaok => "karaok",
            Self::Ox539 => "0x539",
            Self::Hikari => "hikari",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TemplateLoop {
    pub name: Option<String>,
    pub count: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TemplateBlock {
    pub id: HssId,
    pub kind: TemplateKind,
    pub class: TemplateClass,
    pub name: Option<String>,
    pub templater: TemplaterKind,
    pub styles: Vec<String>,
    pub all: bool,
    pub actors: Vec<String>,
    pub fx: Option<String>,
    pub fxgroup: Option<String>,
    pub if_cond: Option<String>,
    pub unless_cond: Option<String>,
    pub keeptags: bool,
    pub notext: bool,
    pub noblank: bool,
    pub multi: bool,
    pub char_flag: bool,
    pub nok0: bool,
    pub keepspace: bool,
    pub nomerge: bool,
    pub prefix: bool,
    pub loops: Vec<TemplateLoop>,
    pub layer: i64,
    pub seed: Option<HssId>,
    pub extra: Option<String>,
    pub body: Vec<String>,
    pub meta: BlockMeta,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GraphBlock {
    pub id: HssId,
    pub name: String,
    pub style: Option<String>,
    pub seed: Option<HssId>,
    pub body: Vec<String>,
    pub meta: BlockMeta,
}

impl TemplateBlock {
    /// Whether the Lines it makes stand in place of the karaoke Lines of `style`.
    pub fn replaces(&self, style: &str) -> bool {
        self.kind == TemplateKind::Template
            && self.class != TemplateClass::Once
            && self.selects(style)
    }

    /// Whether it runs on the karaoke of `style`.
    pub fn selects(&self, style: &str) -> bool {
        self.all || self.styles.is_empty() || self.styles.iter().any(|name| name == style)
    }
}

impl GraphBlock {
    /// Whether it runs on the karaoke of `style`.
    pub fn selects(&self, style: &str) -> bool {
        self.style
            .as_ref()
            .is_none_or(|name| is_same_style(name, style))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EffectKind {
    Gradient,
    Layers,
    Frames,
    Other(String),
}

impl EffectKind {
    pub fn parse(s: &str) -> Self {
        match s {
            "gradient" => Self::Gradient,
            "layers" => Self::Layers,
            "frames" => Self::Frames,
            other => Self::Other(other.to_owned()),
        }
    }

    pub fn as_str(&self) -> &str {
        match self {
            Self::Gradient => "gradient",
            Self::Layers => "layers",
            Self::Frames => "frames",
            Self::Other(s) => s,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EffectBlock {
    pub id: HssId,
    pub kind: EffectKind,
    pub sources: Vec<HssId>,
    pub seed: Option<HssId>,
    pub items: Vec<ExtraItem>,
    pub meta: BlockMeta,
}

#[derive(Debug, Clone, PartialEq)]
pub struct MotionFrame {
    pub x: f64,
    pub y: f64,
    pub scale_x: f64,
    pub scale_y: f64,
    pub rotation: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct MotionBlock {
    pub id: HssId,
    pub sources: Vec<HssId>,
    pub fps: Option<f64>,
    pub size: Option<(u32, u32)>,
    pub frames: Option<(i64, i64)>,
    pub reference: i64,
    pub frame_times: Option<String>,
    pub playres: Option<(u32, u32)>,
    pub follow: Option<Vec<String>>,
    pub absolute: bool,
    pub origin: bool,
    pub clips_only: bool,
    pub linear: bool,
    pub keep_transforms: bool,
    pub scale_tags: Option<Vec<String>>,
    pub blur_scale: Option<f64>,
    pub clip_follow: Option<Vec<String>>,
    pub generator: Option<u32>,
    pub track: Vec<MotionFrame>,
    pub clip_track: Vec<MotionFrame>,
    /// How much later than its own file says an `include:` shows its Lines. Not written.
    pub include_offset: DocumentTime,
    pub meta: BlockMeta,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MuxChaptersSource {
    Hss,
    Video,
    None,
}

impl MuxChaptersSource {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "hss" => Some(Self::Hss),
            "video" => Some(Self::Video),
            "none" => Some(Self::None),
            _ => None,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Hss => "hss",
            Self::Video => "video",
            Self::None => "none",
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MuxBlock {
    pub source: Option<String>,
    /// `append:`, repeated.
    pub append: Vec<String>,
    pub output: Option<String>,
    pub title: Option<String>,
    pub chapters: Option<MuxChaptersSource>,
    pub legacy_font_types: bool,
    pub subset_fonts: bool,
    pub global_tags: Option<String>,
    pub segment_info: Option<String>,
    pub split: Option<String>,
    pub options: Option<String>,
    pub meta: BlockMeta,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MuxTrackBlock {
    pub key: String,
    pub drop: bool,
    pub name: Option<String>,
    pub language: Option<String>,
    pub default: Option<bool>,
    pub forced: Option<bool>,
    pub enabled: Option<bool>,
    pub hearing_impaired: Option<bool>,
    pub visual_impaired: Option<bool>,
    pub text_descriptions: Option<bool>,
    pub original: Option<bool>,
    pub commentary: Option<bool>,
    pub delay: Option<DocumentTime>,
    pub stretch: Option<String>,
    pub default_duration: Option<String>,
    pub timestamps: Option<String>,
    pub character_set: Option<String>,
    pub cues: Option<String>,
    pub compression: Option<String>,
    pub tags: Option<String>,
    pub options: Option<String>,
    pub extra_properties: Vec<ExtraItem>,
    pub meta: BlockMeta,
}

impl MuxTrackBlock {
    /// Whether the key is another file's path, not `this` or a track of the source video.
    pub fn names_a_file(&self) -> bool {
        self.key != "this" && !self.key.starts_with("source ")
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MuxAttachmentBlock {
    pub name: String,
    pub file: Option<HashedFile>,
    pub mime: Option<String>,
    pub description: Option<String>,
    pub drop: bool,
    pub meta: BlockMeta,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginBlock {
    pub plugin_id: String,
    pub items: Vec<ExtraItem>,
    pub meta: BlockMeta,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssExtraDataEntry {
    pub line_id: HssId,
    /// Escaped as `[Aegisub Extradata]` escapes a key, with spaces as `#20`.
    pub key: String,
    /// `e` and the escaped value, or `u` and the uuencoded one, as `[Aegisub Extradata]` writes it.
    pub encoded_value: String,
}

impl AssExtraDataEntry {
    pub fn encode(line_id: HssId, data: &Extradata) -> Self {
        let written = extradata_line(&ExtradataEntry {
            id: 0,
            data: Extradata {
                key: data.key.clone(),
                value: Vec::new(),
            },
        });
        let key = &written[ENTRY_PREFIX.len()..written.len() - ",e".len()];
        let value = extradata_line(&ExtradataEntry {
            id: 0,
            data: Extradata {
                key: Vec::new(),
                value: data.value.clone(),
            },
        })
        .split_off(ENTRY_PREFIX.len() + 1);
        let value = match String::from_utf8(value) {
            Ok(value) => match value.strip_suffix(' ') {
                Some(rest) => format!("{rest}#20"),
                None => value,
            },
            Err(_) => format!("e{}", escape_bytes(&data.value)),
        };
        Self {
            line_id,
            key: match std::str::from_utf8(key) {
                Ok(key) => key.replace(' ', "#20"),
                Err(_) => escape_bytes(&data.key),
            },
            encoded_value: value,
        }
    }

    /// The key and value a Line carries; none when the entry isn't written as Aegisub writes one.
    pub fn decode(&self) -> Option<Extradata> {
        if !self.encoded_value.starts_with(['e', 'u']) {
            return None;
        }
        let line = [
            ENTRY_PREFIX,
            self.key.as_bytes(),
            b",",
            self.encoded_value.as_bytes(),
        ]
        .concat();
        parse_extradata_line(&line).map(|entry| entry.data)
    }
}

const ENTRY_PREFIX: &[u8] = b"Data: 0,";

fn escape_bytes(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("#{byte:02X}")).collect()
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AssBlock {
    pub info: Vec<String>,
    pub data: Vec<AssExtraDataEntry>,
    pub sections: Vec<Vec<String>>,
    pub meta: BlockMeta,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnknownBlock {
    pub kind: String,
    pub label: Option<String>,
    pub title: Option<String>,
    pub items: Vec<ExtraItem>,
    pub raw_lines: Vec<String>,
    pub meta: BlockMeta,
}

/// Standalone `#` comment block separated by a blank line; stays in place among blocks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StandaloneComment {
    pub lines: Vec<String>,
    pub span: SourceSpan,
    pub edited: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum HssBlock {
    Style(StyleBlock),
    Group(GroupBlock),
    Line(LineBlock),
    Karaoke(KaraokeBlock),
    Note(NoteBlock),
    Edition(EditionBlock),
    Chapter(ChapterBlock),
    Template(TemplateBlock),
    Graph(GraphBlock),
    Effect(EffectBlock),
    Motion(MotionBlock),
    Change(ChangeBlock),
    Mux(MuxBlock),
    MuxTrack(MuxTrackBlock),
    MuxAttachment(MuxAttachmentBlock),
    Plugin(PluginBlock),
    Ass(AssBlock),
    Unknown(UnknownBlock),
    Comment(StandaloneComment),
}

impl HssBlock {
    pub fn id(&self) -> Option<&HssId> {
        match self {
            Self::Group(b) => Some(&b.id),
            Self::Line(b) => Some(&b.id),
            Self::Karaoke(b) => Some(&b.id),
            Self::Note(b) => Some(&b.id),
            Self::Edition(b) => Some(&b.id),
            Self::Chapter(b) => Some(&b.id),
            Self::Template(b) => Some(&b.id),
            Self::Graph(b) => Some(&b.id),
            Self::Effect(b) => Some(&b.id),
            Self::Motion(b) => Some(&b.id),
            Self::Change(b) => Some(&b.id),
            Self::Style(_)
            | Self::Mux(_)
            | Self::MuxTrack(_)
            | Self::MuxAttachment(_)
            | Self::Plugin(_)
            | Self::Ass(_)
            | Self::Unknown(_)
            | Self::Comment(_) => None,
        }
    }

    pub fn meta(&self) -> Option<&BlockMeta> {
        match self {
            Self::Style(b) => Some(&b.meta),
            Self::Group(b) => Some(&b.meta),
            Self::Line(b) => Some(&b.meta),
            Self::Karaoke(b) => Some(&b.meta),
            Self::Note(b) => Some(&b.meta),
            Self::Edition(b) => Some(&b.meta),
            Self::Chapter(b) => Some(&b.meta),
            Self::Template(b) => Some(&b.meta),
            Self::Graph(b) => Some(&b.meta),
            Self::Effect(b) => Some(&b.meta),
            Self::Motion(b) => Some(&b.meta),
            Self::Change(b) => Some(&b.meta),
            Self::Mux(b) => Some(&b.meta),
            Self::MuxTrack(b) => Some(&b.meta),
            Self::MuxAttachment(b) => Some(&b.meta),
            Self::Plugin(b) => Some(&b.meta),
            Self::Ass(b) => Some(&b.meta),
            Self::Unknown(b) => Some(&b.meta),
            Self::Comment(_) => None,
        }
    }

    pub fn meta_mut(&mut self) -> Option<&mut BlockMeta> {
        match self {
            Self::Style(b) => Some(&mut b.meta),
            Self::Group(b) => Some(&mut b.meta),
            Self::Line(b) => Some(&mut b.meta),
            Self::Karaoke(b) => Some(&mut b.meta),
            Self::Note(b) => Some(&mut b.meta),
            Self::Edition(b) => Some(&mut b.meta),
            Self::Chapter(b) => Some(&mut b.meta),
            Self::Template(b) => Some(&mut b.meta),
            Self::Graph(b) => Some(&mut b.meta),
            Self::Effect(b) => Some(&mut b.meta),
            Self::Motion(b) => Some(&mut b.meta),
            Self::Change(b) => Some(&mut b.meta),
            Self::Mux(b) => Some(&mut b.meta),
            Self::MuxTrack(b) => Some(&mut b.meta),
            Self::MuxAttachment(b) => Some(&mut b.meta),
            Self::Plugin(b) => Some(&mut b.meta),
            Self::Ass(b) => Some(&mut b.meta),
            Self::Unknown(b) => Some(&mut b.meta),
            Self::Comment(_) => None,
        }
    }

    pub const MUX_ORDER: u8 = 12;
    pub const MUX_ATTACHMENT_ORDER: u8 = 14;

    /// Canonical sort rank per `docs/formats/hss.md#blocks`.
    pub const fn canonical_order(&self) -> u8 {
        match self {
            Self::Style(_) => 1,
            Self::Group(_) => 2,
            Self::Line(_) | Self::Karaoke(_) => 3,
            Self::Note(_) => 4,
            Self::Edition(_) => 5,
            Self::Chapter(_) => 6,
            Self::Template(_) => 7,
            Self::Graph(_) => 8,
            Self::Effect(_) => 9,
            Self::Motion(_) => 10,
            Self::Change(_) => 11,
            Self::Mux(_) => Self::MUX_ORDER,
            Self::MuxTrack(_) => 13,
            Self::MuxAttachment(_) => Self::MUX_ATTACHMENT_ORDER,
            Self::Plugin(_) => 15,
            Self::Ass(_) => 16,
            Self::Unknown(_) | Self::Comment(_) => 17,
        }
    }
}

/// A parsed or constructed `.hss` document.
#[derive(Debug, Clone, PartialEq)]
pub struct HssDocument {
    pub source: Arc<[u8]>,
    pub encoding: TextEncoding,
    pub version: u32,
    pub read_only: Vec<ReadOnlyReason>,
    pub header: HssHeader,
    pub blocks: Vec<HssBlock>,
}

impl HssDocument {
    pub fn new(seed: HssId) -> Self {
        let mut header = HssHeader::with_defaults();
        header.seed = Some(seed);
        header.meta.edited = true;
        Self {
            source: Arc::from([] as [u8; 0]),
            encoding: TextEncoding::Utf8,
            version: CURRENT_VERSION,
            read_only: Vec::new(),
            header,
            blocks: Vec::new(),
        }
    }

    pub fn is_read_only(&self) -> bool {
        !self.read_only.is_empty()
    }

    pub fn can_compile(&self) -> bool {
        self.read_only.is_empty()
    }

    pub fn block_by_id(&self, id: &HssId) -> Option<&HssBlock> {
        self.blocks.iter().find(|b| b.id() == Some(id))
    }

    pub fn lines_with_ids(&self) -> impl Iterator<Item = (&HssId, &LineBlock)> {
        self.blocks.iter().filter_map(|b| match b {
            HssBlock::Line(line) => Some((&line.id, line)),
            _ => None,
        })
    }

    pub fn mark_block_edited(&mut self, index: usize) {
        if let Some(block) = self.blocks.get_mut(index) {
            if let Some(meta) = block.meta_mut() {
                meta.edited = true;
            } else if let HssBlock::Comment(c) = block {
                c.edited = true;
            }
        }
    }

    /// Builds a `HashMap` from `HssId` to block index for O(1) lookup (used by VCS diff/merge).
    pub fn id_index(&self) -> HashMap<HssId, usize> {
        let mut map = HashMap::new();
        for (idx, block) in self.blocks.iter().enumerate() {
            if let Some(id) = block.id() {
                map.entry(id.clone()).or_insert(idx);
            }
        }
        map
    }

    /// The `[Script Info]` properties this header compiles to, in compile order.
    pub fn script_info_records(&self) -> Vec<Record<Line>> {
        let mut info_records = Vec::new();
        let push_prop = |recs: &mut Vec<Record<Line>>, k: &str, v: String| {
            recs.push(Record::Property(Box::new(PropertyRecord {
                key: k.as_bytes().to_vec(),
                value: v.into_bytes(),
                span: SourceSpan::default(),
                edited: true,
                inserted: true,
            })));
        };
        push_prop(&mut info_records, "ScriptType", "v4.00+".to_owned());
        if let Some(title) = &self.header.title {
            push_prop(&mut info_records, "Title", title.clone());
        }
        if let Some(v) = &self.header.original_script {
            push_prop(&mut info_records, "Original Script", v.clone());
        }
        if let Some(v) = &self.header.original_translation {
            push_prop(&mut info_records, "Original Translation", v.clone());
        }
        if let Some(v) = &self.header.original_editing {
            push_prop(&mut info_records, "Original Editing", v.clone());
        }
        if let Some(v) = &self.header.original_timing {
            push_prop(&mut info_records, "Original Timing", v.clone());
        }
        if let Some(v) = &self.header.synch_point {
            push_prop(&mut info_records, "Synch Point", v.clone());
        }
        if let Some(v) = &self.header.updated_by {
            push_prop(&mut info_records, "Script Updated By", v.clone());
        }
        if let Some(v) = &self.header.update_details {
            push_prop(&mut info_records, "Update Details", v.clone());
        }
        if let Some((w, h)) = self.header.playres {
            push_prop(&mut info_records, "PlayResX", w.to_string());
            push_prop(&mut info_records, "PlayResY", h.to_string());
        }
        if let Some((w, h)) = self.header.layoutres {
            push_prop(&mut info_records, "LayoutResX", w.to_string());
            push_prop(&mut info_records, "LayoutResY", h.to_string());
        }
        push_prop(&mut info_records, "WrapStyle", self.header.wrap.to_string());
        push_prop(
            &mut info_records,
            "ScaledBorderAndShadow",
            if self.header.scaled_border {
                "yes"
            } else {
                "no"
            }
            .to_owned(),
        );
        if let Some(ycbcr) = &self.header.ycbcr {
            push_prop(&mut info_records, "YCbCr Matrix", ycbcr.clone());
        }
        if self.header.collisions == Collisions::Reverse {
            push_prop(&mut info_records, "Collisions", "Reverse".to_owned());
        }
        if let Some(k) = self.header.kerning {
            push_prop(
                &mut info_records,
                "Kerning",
                if k { "yes" } else { "no" }.to_owned(),
            );
        }
        if let Some(timer) = self.header.timer {
            push_prop(&mut info_records, "Timer", format_hss_number(timer));
        }
        if let Some((warning, error)) = self.header.cps {
            push_prop(&mut info_records, "Hikari CPS Warning", warning.to_string());
            push_prop(&mut info_records, "Hikari CPS Error", error.to_string());
        }
        if let Some(length) = self.header.line_length {
            push_prop(&mut info_records, "Hikari Line Length", length.to_string());
        }
        if let Some(lines) = self.header.max_lines {
            push_prop(&mut info_records, "Hikari Max Lines", lines.to_string());
        }
        if let Some(honya) = &self.header.honya {
            push_prop(&mut info_records, "Honya Project", honya.clone());
        }
        info_records
    }

    /// Projects this `.hss` document's Script Info, Styles, and Lines onto
    /// [`hikari_subtitle::DocumentParts<Line>`] alongside the `(LineId, HssId)` bijection.
    pub fn to_subtitle_parts(&self) -> (DocumentParts<Line>, Vec<(LineId, HssId)>) {
        let mut sections_vec = Vec::with_capacity(3);
        let info_records = self.script_info_records();
        sections_vec.push(Section {
            kind: SectionKind::ScriptInfo,
            header: b"[Script Info]".to_vec(),
            header_span: None,
            records: info_records.into_iter().collect(),
        });

        let mut style_records = vec![Record::Format(Box::new(FormatRecord {
            fields: [
                "Name",
                "Fontname",
                "Fontsize",
                "PrimaryColour",
                "SecondaryColour",
                "OutlineColour",
                "BackColour",
                "Bold",
                "Italic",
                "Underline",
                "StrikeOut",
                "ScaleX",
                "ScaleY",
                "Spacing",
                "Angle",
                "BorderStyle",
                "Outline",
                "Shadow",
                "Alignment",
                "MarginL",
                "MarginR",
                "MarginV",
                "Encoding",
            ]
            .into_iter()
            .map(|f| f.as_bytes().to_vec())
            .collect(),
            span: SourceSpan::default(),
        }))];
        for block in &self.blocks {
            if let HssBlock::Style(s) = block {
                style_records.push(Record::Style(Box::new(s.to_ass_style_record())));
            }
        }
        sections_vec.push(Section {
            kind: SectionKind::Styles,
            header: b"[V4+ Styles]".to_vec(),
            header_span: None,
            records: style_records.into_iter().collect(),
        });

        let mut event_records = vec![Record::Format(Box::new(FormatRecord {
            fields: [
                "Layer", "Start", "End", "Style", "Name", "MarginL", "MarginR", "MarginV",
                "Effect", "Text",
            ]
            .into_iter()
            .map(|f| f.as_bytes().to_vec())
            .collect(),
            span: SourceSpan::default(),
        }))];
        let mut line_ids = Vec::new();
        let mut next_id: u64 = 1;
        for block in &self.blocks {
            if let HssBlock::Line(line) = block {
                let lid = LineId(next_id);
                next_id += 1;
                line_ids.push((lid, line.id.clone()));
                event_records.push(Record::Line(line.to_subtitle_line(lid)));
            }
        }
        sections_vec.push(Section {
            kind: SectionKind::Events,
            header: b"[Events]".to_vec(),
            header_span: None,
            records: event_records.into_iter().collect(),
        });

        let parts = DocumentParts {
            source: Arc::clone(&self.source),
            encoding: self.encoding,
            format: SubtitleFormat::Ass,
            sections: Sections::from(sections_vec),
            extradata: Vec::new(),
            next_line_id: next_id,
            frame_rate: None,
            native: None,
        };
        (parts, line_ids)
    }
}

/// Result of parsing a `.hss` file.
#[derive(Debug, Clone, PartialEq)]
pub struct ParsedHss {
    pub document: HssDocument,
    pub diagnostics: Vec<HssDiagnostic>,
}
