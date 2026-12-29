pub use hikari_document::SubtitleDocument;
use hikari_document::matrix_conversion::{
    MatrixConversion, convert_colours, names_convertible_matrix,
};
use hikari_document::{Command, CommandRefusal, DocumentSession};
use hikari_subtitle::{LineId, SubtitleFormat};
use std::collections::BTreeSet;

pub mod ffms_colour {
    pub const RGB: i32 = 0;
    pub const BT709: i32 = 1;
    pub const UNSPECIFIED: i32 = 2;
    pub const FCC: i32 = 4;
    pub const BT470BG: i32 = 5;
    pub const SMPTE170M: i32 = 6;
    pub const SMPTE240M: i32 = 7;

    pub const RANGE_UNSPECIFIED: i32 = 0;
    pub const RANGE_MPEG: i32 = 1;
    pub const RANGE_JPEG: i32 = 2;

    pub const PRIMARIES_BT709: i32 = 1;
    pub const PRIMARIES_BT2020: i32 = 9;
    pub const PRIMARIES_DCI_P3: i32 = 11;
    pub const PRIMARIES_DISPLAY_P3: i32 = 12;

    pub const TRANSFER_BT709: i32 = 1;
    pub const TRANSFER_PQ: i32 = 16;
    pub const TRANSFER_HLG: i32 = 18;
}

pub const MATRIX_STEP: &str = "Setting the YCbCr Matrix";
pub const MATRIX_CONVERSION_STEP: &str = "Converting colours to the YCbCr Matrix";
pub const LAYOUT_RESOLUTION_STEP: &str = "Setting the layout resolution";

pub fn colour_matrix_name(color_space: i32, color_range: i32) -> String {
    let range = if color_range == ffms_colour::RANGE_JPEG {
        "PC"
    } else {
        "TV"
    };
    match color_space {
        ffms_colour::BT709 => format!("{range}.709"),
        ffms_colour::FCC => format!("{range}.FCC"),
        ffms_colour::BT470BG | ffms_colour::SMPTE170M => format!("{range}.601"),
        ffms_colour::SMPTE240M => format!("{range}.240M"),
        _ => "None".to_owned(),
    }
}

pub fn document_video_matrix(
    ass: bool,
    script_info_value: Option<&str>,
    as_loaded: bool,
) -> String {
    if !ass {
        return String::new();
    }
    if as_loaded
        && match script_info_value {
            None => true,
            Some(v) => v.is_empty() || v == "None",
        }
    {
        return "TV.601".to_owned();
    }
    script_info_value.unwrap_or("").to_owned()
}

pub fn session_video_matrix(session: &DocumentSession) -> String {
    let current = session.document().script_info(b"YCbCr Matrix");
    let mut as_loaded = true;
    for step in 0..session.history_cursor() {
        if let Some(doc) = session.step_document(step)
            && doc.script_info(b"YCbCr Matrix") != current
        {
            as_loaded = false;
            break;
        }
    }
    let text = current.map(|b| String::from_utf8_lossy(b));
    document_video_matrix(
        session.document().parts().format == SubtitleFormat::Ass,
        text.as_deref(),
        as_loaded,
    )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MatrixInput {
    pub color_space: i32,
    pub color_range: i32,
}

#[derive(Clone, Debug)]
pub struct LegacyColourMatrix {
    color_space: i32,
    color_range: i32,
    applied: String,
    source: String,
}

impl Default for LegacyColourMatrix {
    fn default() -> Self {
        Self {
            color_space: ffms_colour::UNSPECIFIED,
            color_range: ffms_colour::RANGE_UNSPECIFIED,
            applied: String::new(),
            source: String::new(),
        }
    }
}

impl LegacyColourMatrix {
    pub fn open(
        &mut self,
        color_space: i32,
        color_range: i32,
        width: i32,
        height: i32,
        matrix: &str,
    ) -> Option<MatrixInput> {
        self.color_space = color_space;
        self.color_range = color_range;
        let untagged = self.color_space == ffms_colour::UNSPECIFIED;
        if untagged {
            self.color_space = if width > 1024 || height >= 600 {
                ffms_colour::BT709
            } else {
                ffms_colour::BT470BG
            };
        }
        self.source = colour_matrix_name(self.color_space, self.color_range);
        self.applied = self.source.clone();
        let mut input = None;
        if untagged || (self.color_space == ffms_colour::BT709 && matrix == "TV.709") {
            input = Some(MatrixInput {
                color_space: self.color_space,
                color_range: self.color_range,
            });
        }
        if matrix == "TV.601" {
            self.applied = colour_matrix_name(ffms_colour::BT470BG, self.color_range);
            input = Some(MatrixInput {
                color_space: ffms_colour::BT470BG,
                color_range: self.color_range,
            });
        } else if matrix == "TV.709" {
            self.applied = colour_matrix_name(ffms_colour::BT709, self.color_range);
        }
        input
    }

    pub fn set(&mut self, matrix: &str) -> Option<MatrixInput> {
        if matrix == self.applied {
            return None;
        }
        let input = if matrix == self.source || (matrix != "TV.601" && matrix != "TV.709") {
            MatrixInput {
                color_space: self.color_space,
                color_range: self.color_range,
            }
        } else if matrix == "TV.601" {
            MatrixInput {
                color_space: ffms_colour::BT470BG,
                color_range: self.color_range,
            }
        } else {
            return None;
        };
        self.applied = matrix.to_owned();
        Some(input)
    }

    pub fn applied(&self) -> &str {
        &self.applied
    }

    pub fn source(&self) -> &str {
        &self.source
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VideoPropertyAction {
    Ignore = 0,
    Ask = 1,
    Set = 2,
    SetToPlayResOrConvert = 3,
}

impl VideoPropertyAction {
    pub const fn from_setting(value: i64) -> Self {
        match value {
            0 => Self::Ignore,
            2 => Self::Set,
            3 => Self::SetToPlayResOrConvert,
            _ => Self::Ask,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LayoutResMismatch {
    Never = 0,
    OnAspectChange = 1,
    Always = 2,
}

impl LayoutResMismatch {
    pub const fn from_setting(value: i64) -> Self {
        match value {
            0 => Self::Never,
            2 => Self::Always,
            _ => Self::OnAspectChange,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Resolution {
    pub width: i32,
    pub height: i32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VideoColour {
    pub color_space: i32,
    pub color_range: i32,
    pub primaries: i32,
    pub transfer: i32,
}

impl Default for VideoColour {
    fn default() -> Self {
        Self {
            color_space: ffms_colour::UNSPECIFIED,
            color_range: ffms_colour::RANGE_UNSPECIFIED,
            primaries: 2,
            transfer: 2,
        }
    }
}

pub fn recommended_matrix(colour: VideoColour, width: i32, height: i32) -> String {
    let space = if colour.color_space == ffms_colour::UNSPECIFIED {
        if width > 1024 || height >= 600 {
            ffms_colour::BT709
        } else {
            ffms_colour::BT470BG
        }
    } else {
        colour.color_space
    };
    let range = if colour.color_range == ffms_colour::RANGE_UNSPECIFIED {
        ffms_colour::RANGE_MPEG
    } else {
        colour.color_range
    };
    if !matches!(
        space,
        ffms_colour::BT709 | ffms_colour::SMPTE170M | ffms_colour::BT470BG
    ) {
        return "None".to_owned();
    }
    colour_matrix_name(space, range)
}

pub const fn untagged_matrix(colour: VideoColour) -> bool {
    colour.color_space == ffms_colour::UNSPECIFIED
}

pub const fn hdr_or_wide_gamut(colour: VideoColour) -> bool {
    matches!(
        colour.transfer,
        ffms_colour::TRANSFER_PQ | ffms_colour::TRANSFER_HLG
    ) || matches!(
        colour.primaries,
        ffms_colour::PRIMARIES_BT2020
            | ffms_colour::PRIMARIES_DCI_P3
            | ffms_colour::PRIMARIES_DISPLAY_P3
    )
}

pub fn aspect_ratio_changed(script: Resolution, video: Resolution) -> bool {
    if script.height == 0 || video.height == 0 {
        return (script.height == 0) != (video.height == 0);
    }
    let script_aspect = f64::from(script.width) / f64::from(script.height);
    let video_aspect = f64::from(video.width) / f64::from(video.height);
    ((script_aspect - video_aspect).abs() / video_aspect) > 0.01
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MatrixQuestion {
    None,
    Missing,
    Mismatch,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MatrixCheck {
    pub question: MatrixQuestion,
    pub script: String,
    pub recommended: String,
    pub convertible: bool,
}

fn names_matrix(name: &str) -> bool {
    name == "None" || names_convertible_matrix(name)
}

pub fn check_matrix(document: &SubtitleDocument, recommended: &str) -> MatrixCheck {
    let mut check = MatrixCheck {
        question: MatrixQuestion::None,
        script: String::new(),
        recommended: recommended.to_owned(),
        convertible: false,
    };
    if document.parts().format != SubtitleFormat::Ass {
        return check;
    }
    let written = document.script_info(b"YCbCr Matrix");
    if let Some(bytes) = written {
        check.script = String::from_utf8_lossy(bytes).into_owned();
    }
    if written.is_none() || !names_matrix(&check.script) {
        check.question = MatrixQuestion::Missing;
    } else if check.script != "None" && check.script != recommended {
        check.question = MatrixQuestion::Mismatch;
        check.convertible = MatrixConversion::between(&check.script, recommended).is_some();
    }
    check
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LayoutQuestion {
    #[default]
    None,
    Missing,
    Mismatch,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LayoutCheck {
    pub question: LayoutQuestion,
    pub layout: Resolution,
    pub play: Resolution,
    pub aspect_changed: bool,
}

fn script_info_i32(document: &SubtitleDocument, key: &[u8]) -> i32 {
    document
        .script_info(key)
        .and_then(|b| std::str::from_utf8(b).ok())
        .and_then(|s| s.trim().parse::<i32>().ok())
        .unwrap_or(0)
}

pub fn check_layout_resolution(
    document: &SubtitleDocument,
    video: Resolution,
    condition: LayoutResMismatch,
) -> LayoutCheck {
    let mut check = LayoutCheck::default();
    if document.parts().format != SubtitleFormat::Ass {
        return check;
    }
    check.layout = Resolution {
        width: script_info_i32(document, b"LayoutResX"),
        height: script_info_i32(document, b"LayoutResY"),
    };
    check.play = Resolution {
        width: script_info_i32(document, b"PlayResX"),
        height: script_info_i32(document, b"PlayResY"),
    };
    if check.layout.width <= 0 || check.layout.height <= 0 {
        check.question = LayoutQuestion::Missing;
        return check;
    }
    if check.layout == video {
        return check;
    }
    check.aspect_changed = aspect_ratio_changed(check.layout, video);
    if condition == LayoutResMismatch::Always
        || (condition == LayoutResMismatch::OnAspectChange && check.aspect_changed)
    {
        check.question = LayoutQuestion::Mismatch;
    }
    check
}

pub fn set_matrix(session: &mut DocumentSession, matrix: &str) -> Result<(), CommandRefusal> {
    if session.document().parts().format != SubtitleFormat::Ass {
        return Err(CommandRefusal::Invalid);
    }
    let value = matrix.as_bytes().to_vec();
    if session.document().script_info(b"YCbCr Matrix") == Some(value.as_slice()) {
        return Ok(());
    }
    let rev = session.revision();
    session.run(Command::new(
        MATRIX_STEP.as_bytes(),
        rev,
        BTreeSet::new(),
        true,
        move |doc| doc.set_script_info(b"YCbCr Matrix", value),
    ))
}

pub fn convert_matrix(session: &mut DocumentSession, matrix: &str) -> Result<(), CommandRefusal> {
    if session.document().parts().format != SubtitleFormat::Ass {
        return Err(CommandRefusal::Invalid);
    }
    let written = session
        .document()
        .script_info(b"YCbCr Matrix")
        .map(|b| String::from_utf8_lossy(b).into_owned())
        .ok_or(CommandRefusal::Invalid)?;
    let conversion = MatrixConversion::between(&written, matrix).ok_or(CommandRefusal::Invalid)?;
    let touches: BTreeSet<LineId> = session.document().lines().map(|l| l.id).collect();
    let rev = session.revision();
    let value = matrix.as_bytes().to_vec();
    session.run(Command::new(
        MATRIX_CONVERSION_STEP.as_bytes(),
        rev,
        touches,
        true,
        move |doc| {
            convert_colours(doc, &conversion);
            doc.set_script_info(b"YCbCr Matrix", value)
        },
    ))
}

pub fn set_layout_resolution(
    session: &mut DocumentSession,
    layout: Resolution,
) -> Result<(), CommandRefusal> {
    if session.document().parts().format != SubtitleFormat::Ass
        || layout.width < 1
        || layout.height < 1
    {
        return Err(CommandRefusal::Invalid);
    }
    let x = layout.width.to_string().into_bytes();
    let y = layout.height.to_string().into_bytes();
    if session.document().script_info(b"LayoutResX") == Some(x.as_slice())
        && session.document().script_info(b"LayoutResY") == Some(y.as_slice())
    {
        return Ok(());
    }
    let rev = session.revision();
    session.run(Command::new(
        LAYOUT_RESOLUTION_STEP.as_bytes(),
        rev,
        BTreeSet::new(),
        true,
        move |doc| doc.set_script_info(b"LayoutResX", x) && doc.set_script_info(b"LayoutResY", y),
    ))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VideoOpenPolicy {
    pub dont_ask_for_bad_resolution: bool,
    pub untagged_matrix_warning: bool,
    pub hdr_warning: bool,
    pub missing_matrix: VideoPropertyAction,
    pub matrix_mismatch: VideoPropertyAction,
    pub missing_layout_res: VideoPropertyAction,
    pub layout_res_mismatch: LayoutResMismatch,
}

impl Default for VideoOpenPolicy {
    fn default() -> Self {
        Self {
            dont_ask_for_bad_resolution: false,
            untagged_matrix_warning: true,
            hdr_warning: true,
            missing_matrix: VideoPropertyAction::Ask,
            matrix_mismatch: VideoPropertyAction::Ask,
            missing_layout_res: VideoPropertyAction::Ask,
            layout_res_mismatch: LayoutResMismatch::OnAspectChange,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VideoOpenAutoAction {
    SetMatrix(String),
    ConvertMatrix(String),
    SetLayoutResolution(Resolution),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VideoOpenPrompt {
    MissingMatrix {
        recommended: String,
    },
    MatrixMismatch {
        script: String,
        recommended: String,
        convertible: bool,
    },
    MissingLayoutResolution {
        video: Resolution,
        play: Resolution,
    },
    LayoutResolutionMismatch {
        layout: Resolution,
        video: Resolution,
        aspect_changed: bool,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VideoOpenWarning {
    UntaggedMatrix { assumed: String },
    HdrOrWideGamut,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct VideoOpenPlan {
    pub auto_actions: Vec<VideoOpenAutoAction>,
    pub prompts: Vec<VideoOpenPrompt>,
    pub warnings: Vec<VideoOpenWarning>,
}

pub fn evaluate_video_open_checks(
    document: &SubtitleDocument,
    video: Resolution,
    colour: VideoColour,
    policy: VideoOpenPolicy,
) -> VideoOpenPlan {
    let mut plan = VideoOpenPlan::default();
    if document.parts().format != SubtitleFormat::Ass || video.width <= 0 || video.height <= 0 {
        return plan;
    }

    let recommended = recommended_matrix(colour, video.width, video.height);
    if policy.untagged_matrix_warning && untagged_matrix(colour) {
        plan.warnings.push(VideoOpenWarning::UntaggedMatrix {
            assumed: recommended.clone(),
        });
    }
    if policy.hdr_warning && hdr_or_wide_gamut(colour) {
        plan.warnings.push(VideoOpenWarning::HdrOrWideGamut);
    }

    let matrix = check_matrix(document, &recommended);
    match (
        matrix.question,
        policy.missing_matrix,
        policy.matrix_mismatch,
    ) {
        (MatrixQuestion::None, _, _) => {}
        (MatrixQuestion::Missing, VideoPropertyAction::Ask, _) => {
            plan.prompts
                .push(VideoOpenPrompt::MissingMatrix { recommended });
        }
        (MatrixQuestion::Mismatch, _, VideoPropertyAction::Ask) => {
            plan.prompts.push(VideoOpenPrompt::MatrixMismatch {
                script: matrix.script,
                recommended,
                convertible: matrix.convertible,
            });
        }
        (MatrixQuestion::Mismatch, _, VideoPropertyAction::SetToPlayResOrConvert)
            if matrix.convertible =>
        {
            plan.auto_actions
                .push(VideoOpenAutoAction::ConvertMatrix(recommended));
        }
        (MatrixQuestion::Missing, VideoPropertyAction::Set, _)
        | (
            MatrixQuestion::Mismatch,
            _,
            VideoPropertyAction::Set | VideoPropertyAction::SetToPlayResOrConvert,
        ) => {
            plan.auto_actions
                .push(VideoOpenAutoAction::SetMatrix(recommended));
        }
        _ => {}
    }

    let layout = check_layout_resolution(document, video, policy.layout_res_mismatch);
    match layout.question {
        LayoutQuestion::None => {}
        LayoutQuestion::Missing => match policy.missing_layout_res {
            VideoPropertyAction::Ignore => {}
            VideoPropertyAction::Ask => {
                plan.prompts.push(VideoOpenPrompt::MissingLayoutResolution {
                    video,
                    play: layout.play,
                });
            }
            VideoPropertyAction::Set => plan
                .auto_actions
                .push(VideoOpenAutoAction::SetLayoutResolution(video)),
            VideoPropertyAction::SetToPlayResOrConvert => {
                plan.auto_actions
                    .push(VideoOpenAutoAction::SetLayoutResolution(layout.play));
            }
        },
        LayoutQuestion::Mismatch => plan
            .prompts
            .push(VideoOpenPrompt::LayoutResolutionMismatch {
                layout: layout.layout,
                video,
                aspect_changed: layout.aspect_changed,
            }),
    }

    plan
}

pub fn apply_video_open_auto_actions(
    session: &mut DocumentSession,
    actions: &[VideoOpenAutoAction],
) -> Result<usize, CommandRefusal> {
    let mut applied = 0;
    for action in actions {
        match action {
            VideoOpenAutoAction::SetMatrix(matrix) => set_matrix(session, matrix)?,
            VideoOpenAutoAction::ConvertMatrix(matrix) => convert_matrix(session, matrix)?,
            VideoOpenAutoAction::SetLayoutResolution(res) => set_layout_resolution(session, *res)?,
        }
        applied += 1;
    }
    Ok(applied)
}

#[cfg(test)]
mod open_policy_tests {
    use super::*;
    use hikari_subtitle::decode_styles;

    fn ass_doc(script_info: &str) -> SubtitleDocument {
        let raw = format!(
            "[Script Info]\nScriptType: v4.00+\n{script_info}\n[V4+ Styles]\n\
             Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n\
             Style: Default,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1\n\
             [Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
             Dialogue: 0,0:00:00.00,0:00:05.00,Default,,0,0,0,,Hello\n"
        );
        let loaded = hikari_ass::load_ass(raw.as_bytes());
        SubtitleDocument::new(loaded.document)
    }

    #[test]
    fn video_open_checks_ask_or_act_as_the_policy_says() {
        let doc = ass_doc("PlayResX: 1280\nPlayResY: 720\n");
        let hd_untagged_hdr = VideoColour {
            color_space: ffms_colour::UNSPECIFIED,
            color_range: ffms_colour::RANGE_MPEG,
            primaries: ffms_colour::PRIMARIES_BT2020,
            transfer: ffms_colour::TRANSFER_PQ,
        };
        let video = Resolution {
            width: 1920,
            height: 1080,
        };

        let ask_plan =
            evaluate_video_open_checks(&doc, video, hd_untagged_hdr, VideoOpenPolicy::default());
        assert_eq!(
            ask_plan.warnings,
            vec![
                VideoOpenWarning::UntaggedMatrix {
                    assumed: "TV.709".to_owned(),
                },
                VideoOpenWarning::HdrOrWideGamut,
            ]
        );
        assert_eq!(
            ask_plan.prompts,
            vec![
                VideoOpenPrompt::MissingMatrix {
                    recommended: "TV.709".to_owned(),
                },
                VideoOpenPrompt::MissingLayoutResolution {
                    video,
                    play: Resolution {
                        width: 1280,
                        height: 720,
                    },
                },
            ]
        );
        assert!(ask_plan.auto_actions.is_empty());

        let auto_policy = VideoOpenPolicy {
            dont_ask_for_bad_resolution: true,
            untagged_matrix_warning: false,
            hdr_warning: false,
            missing_matrix: VideoPropertyAction::Set,
            matrix_mismatch: VideoPropertyAction::SetToPlayResOrConvert,
            missing_layout_res: VideoPropertyAction::SetToPlayResOrConvert,
            layout_res_mismatch: LayoutResMismatch::Never,
        };
        let auto_plan = evaluate_video_open_checks(&doc, video, hd_untagged_hdr, auto_policy);
        assert!(auto_plan.warnings.is_empty());
        assert!(auto_plan.prompts.is_empty());
        assert_eq!(
            auto_plan.auto_actions,
            vec![
                VideoOpenAutoAction::SetMatrix("TV.709".to_owned()),
                VideoOpenAutoAction::SetLayoutResolution(Resolution {
                    width: 1280,
                    height: 720,
                }),
            ]
        );

        let mut session = DocumentSession::new(doc, false);
        assert_eq!(
            apply_video_open_auto_actions(&mut session, &auto_plan.auto_actions),
            Ok(2)
        );
        assert_eq!(
            session.document().script_info(b"YCbCr Matrix"),
            Some(b"TV.709".as_slice())
        );
        assert_eq!(
            session.document().script_info(b"LayoutResX"),
            Some(b"1280".as_slice())
        );
    }

    #[test]
    fn matrix_mismatch_and_layout_mismatch_modes_follow_policy() {
        let doc = ass_doc(
            "PlayResX: 1920\nPlayResY: 1080\nLayoutResX: 1280\nLayoutResY: 720\nYCbCr Matrix: TV.601\n",
        );
        let bt709 = VideoColour {
            color_space: ffms_colour::BT709,
            color_range: ffms_colour::RANGE_MPEG,
            primaries: ffms_colour::PRIMARIES_BT709,
            transfer: ffms_colour::TRANSFER_BT709,
        };
        let video = Resolution {
            width: 1920,
            height: 1080,
        };

        let on_aspect = evaluate_video_open_checks(
            &doc,
            video,
            bt709,
            VideoOpenPolicy {
                matrix_mismatch: VideoPropertyAction::SetToPlayResOrConvert,
                layout_res_mismatch: LayoutResMismatch::OnAspectChange,
                ..VideoOpenPolicy::default()
            },
        );
        assert_eq!(
            on_aspect.auto_actions,
            vec![VideoOpenAutoAction::ConvertMatrix("TV.709".to_owned())]
        );
        assert!(on_aspect.prompts.is_empty());

        let always = evaluate_video_open_checks(
            &doc,
            video,
            bt709,
            VideoOpenPolicy {
                matrix_mismatch: VideoPropertyAction::Ignore,
                layout_res_mismatch: LayoutResMismatch::Always,
                ..VideoOpenPolicy::default()
            },
        );
        assert!(always.auto_actions.is_empty());

        let bt2020 = VideoColour {
            color_space: 9,
            ..bt709
        };
        let no_matrix = evaluate_video_open_checks(&doc, video, bt2020, VideoOpenPolicy::default());
        assert_eq!(
            no_matrix.prompts,
            vec![VideoOpenPrompt::MatrixMismatch {
                script: "TV.601".to_owned(),
                recommended: "None".to_owned(),
                convertible: false,
            }]
        );
        assert_eq!(
            always.prompts,
            vec![VideoOpenPrompt::LayoutResolutionMismatch {
                layout: Resolution {
                    width: 1280,
                    height: 720,
                },
                video,
                aspect_changed: false,
            }]
        );
    }

    #[test]
    fn convert_matrix_writes_single_space_after_style_prefix() {
        let raw = concat!(
            "[Script Info]\nScriptType: v4.00+\nYCbCr Matrix: TV.601\n\n",
            "[V4+ Styles]\n",
            "Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n",
            "Style: Default,Arial,48,&H008040C0,&H00FFFFFF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1\n",
            "Style: Plain,Arial,48,&H00FFFFFF,&H00FFFFFF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1\n\n",
            "[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n",
            "Dialogue: 0,0:00:00.00,0:00:05.00,Default,,0,0,0,,Hello\n",
        );
        let mut session = DocumentSession::from_loaded(hikari_ass::load_ass(raw.as_bytes()));
        convert_matrix(&mut session, "TV.709").expect("convert to TV.709");

        let saved = String::from_utf8(hikari_ass::encode_ass(
            session.document().parts(),
            hikari_ass::SaveOptions::default(),
        ))
        .expect("utf-8");
        assert!(saved.contains("Style: Default,Arial,48,"), "{saved}");
        assert!(
            saved.contains("Style: Plain,Arial,48,&H00FFFFFF,"),
            "{saved}"
        );
        assert!(!saved.contains("Style:  "), "{saved}");
        assert!(!saved.contains("&H008040C0"), "{saved}");

        let styles = decode_styles(session.document());
        assert_eq!(styles[0].name, b"Default");
        assert_eq!(styles[1].name, b"Plain");

        let mut reloaded = DocumentSession::from_loaded(hikari_ass::load_ass(saved.as_bytes()));
        convert_matrix(&mut reloaded, "TV.601").expect("convert back to TV.601");
        let saved_back = String::from_utf8(hikari_ass::encode_ass(
            reloaded.document().parts(),
            hikari_ass::SaveOptions::default(),
        ))
        .expect("utf-8");
        assert!(
            saved_back.contains("Style: Default,Arial,48,"),
            "{saved_back}"
        );
        assert!(!saved_back.contains("Style:  "), "{saved_back}");
        assert_eq!(decode_styles(reloaded.document())[0].name, b"Default");
    }
}
