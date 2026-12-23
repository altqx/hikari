#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct NumberSpec {
    pub min: i64,
    pub max: i64,
    pub unit: Option<ChoiceLabel>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ChoiceLabel {
    Ftl(&'static str),
    Literal(&'static str),
}

const NUMBERS: &[(&str, NumberSpec)] = &[
    (
        "program.tabTextMaxChars",
        NumberSpec {
            min: 20,
            max: 150,
            unit: Some(ChoiceLabel::Ftl("options-characters")),
        },
    ),
    (
        "autosave.maxFiles",
        NumberSpec {
            min: 2,
            max: 1000000,
            unit: None,
        },
    ),
    (
        "autosave.intervalSeconds",
        NumberSpec {
            min: 5,
            max: 3600,
            unit: Some(ChoiceLabel::Ftl("options-seconds")),
        },
    ),
    (
        "autosave.savedCopies",
        NumberSpec {
            min: 0,
            max: 100,
            unit: None,
        },
    ),
    (
        "grid.cpsWarning",
        NumberSpec {
            min: 1,
            max: 100,
            unit: Some(ChoiceLabel::Ftl("options-cps")),
        },
    ),
    (
        "grid.cpsError",
        NumberSpec {
            min: 1,
            max: 100,
            unit: Some(ChoiceLabel::Ftl("options-cps")),
        },
    ),
    (
        "grid.lineLength",
        NumberSpec {
            min: 1,
            max: 1000,
            unit: None,
        },
    ),
    (
        "grid.maxLines",
        NumberSpec {
            min: 1,
            max: 20,
            unit: None,
        },
    ),
    (
        "grid.insertStartOffset",
        NumberSpec {
            min: -100000,
            max: 100000,
            unit: Some(ChoiceLabel::Ftl("options-ms")),
        },
    ),
    (
        "grid.insertEndOffset",
        NumberSpec {
            min: -100000,
            max: 100000,
            unit: Some(ChoiceLabel::Ftl("options-ms")),
        },
    ),
    (
        "video.handleSize",
        NumberSpec {
            min: 50,
            max: 400,
            unit: Some(ChoiceLabel::Literal("%")),
        },
    ),
    (
        "video.vectorClipSmoothing",
        NumberSpec {
            min: 0,
            max: 100,
            unit: None,
        },
    ),
    (
        "video.drawingSmoothing",
        NumberSpec {
            min: 0,
            max: 100,
            unit: None,
        },
    ),
    (
        "audio.delay",
        NumberSpec {
            min: -50000000,
            max: 50000000,
            unit: Some(ChoiceLabel::Ftl("options-ms")),
        },
    ),
    (
        "audio.markPlayTime",
        NumberSpec {
            min: 400,
            max: 5000,
            unit: Some(ChoiceLabel::Ftl("options-ms")),
        },
    ),
    (
        "audio.leadInValue",
        NumberSpec {
            min: 0,
            max: 10000,
            unit: Some(ChoiceLabel::Ftl("options-ms")),
        },
    ),
    (
        "audio.leadOutValue",
        NumberSpec {
            min: 0,
            max: 10000,
            unit: Some(ChoiceLabel::Ftl("options-ms")),
        },
    ),
    (
        "audio.defaultDuration",
        NumberSpec {
            min: 100,
            max: 60000,
            unit: Some(ChoiceLabel::Ftl("options-ms")),
        },
    ),
    (
        "audio.lineBoundariesThickness",
        NumberSpec {
            min: 1,
            max: 5,
            unit: None,
        },
    ),
    (
        "audio.karaokeKfThreshold",
        NumberSpec {
            min: 10,
            max: 10000,
            unit: Some(ChoiceLabel::Ftl("options-cs")),
        },
    ),
    (
        "audio.cacheFilesLimit",
        NumberSpec {
            min: 0,
            max: 10000,
            unit: Some(ChoiceLabel::Ftl("options-files-3835c767")),
        },
    ),
    (
        "convert.timePerCharacter",
        NumberSpec {
            min: 30,
            max: 1000,
            unit: Some(ChoiceLabel::Ftl("options-ms")),
        },
    ),
    (
        "mux.jobsAtOnce",
        NumberSpec {
            min: 1,
            max: 4,
            unit: None,
        },
    ),
    (
        "convert.resolutionWidth",
        NumberSpec {
            min: 1,
            max: 3000,
            unit: None,
        },
    ),
    (
        "convert.resolutionHeight",
        NumberSpec {
            min: 1,
            max: 3000,
            unit: None,
        },
    ),
    (
        "automation.traceLevel",
        NumberSpec {
            min: 0,
            max: 5,
            unit: None,
        },
    ),
];

const CHOICES: &[(&str, &[ChoiceLabel])] = &[
    (
        "documents.newFormat",
        &[
            ChoiceLabel::Ftl("options-hikarisub-source-hss"),
            ChoiceLabel::Ftl("options-ass-subtitles-ass"),
        ],
    ),
    (
        "documents.generatedLines",
        &[
            ChoiceLabel::Ftl("options-use-the-finished-lines-again"),
            ChoiceLabel::Ftl("options-always-make-them-again"),
        ],
    ),
    (
        "grammar.language",
        &[
            ChoiceLabel::Ftl("options-off"),
            ChoiceLabel::Ftl("options-english-us"),
            ChoiceLabel::Ftl("options-english-uk"),
            ChoiceLabel::Ftl("options-english-canada"),
            ChoiceLabel::Ftl("options-english-australia"),
        ],
    ),
    (
        "grid.tagsMode",
        &[
            ChoiceLabel::Ftl("options-show"),
            ChoiceLabel::Ftl("options-replace-with-symbol"),
            ChoiceLabel::Ftl("options-hide"),
        ],
    ),
    (
        "video.fullscreenBarPosition",
        &[
            ChoiceLabel::Ftl("options-below-the-picture-letterbox"),
            ChoiceLabel::Ftl("options-over-the-picture"),
        ],
    ),
    (
        "video.fullscreenBar",
        &[
            ChoiceLabel::Ftl("options-auto-hide"),
            ChoiceLabel::Ftl("options-always"),
            ChoiceLabel::Ftl("options-never"),
        ],
    ),
    (
        "video.fullscreenOpensIn",
        &[
            ChoiceLabel::Ftl("options-simple"),
            ChoiceLabel::Ftl("options-typesetting"),
        ],
    ),
    (
        "video.playbackPlayer",
        &[
            ChoiceLabel::Ftl("options-built-in-7aca0fbd"),
            ChoiceLabel::Literal("DirectShow"),
        ],
    ),
    (
        "video.previewSubtitlesAt",
        &[
            ChoiceLabel::Ftl("options-video-resolution-as-encoded"),
            ChoiceLabel::Ftl("options-screen-size-sharp"),
        ],
    ),
    (
        "video.zoomModel",
        &[
            ChoiceLabel::Ftl("options-as-in-aegisub-3-5"),
            ChoiceLabel::Ftl("options-as-in-hikarisub-legacy"),
        ],
    ),
    (
        "audio.timingKeysEverywhere",
        &[
            ChoiceLabel::Ftl("options-never"),
            ChoiceLabel::Ftl("options-in-the-timing-layout"),
            ChoiceLabel::Ftl("options-always"),
        ],
    ),
    (
        "audio.inactiveLinesDisplayMode",
        &[
            ChoiceLabel::Ftl("options-none"),
            ChoiceLabel::Ftl("options-before-and-after-the-active"),
            ChoiceLabel::Ftl("options-all-visible"),
        ],
    ),
    (
        "audio.spectrumCurve",
        &[
            ChoiceLabel::Ftl("options-linear"),
            ChoiceLabel::Ftl("options-speech"),
            ChoiceLabel::Ftl("options-logarithmic"),
        ],
    ),
    (
        "grid.scrollBar",
        &[
            ChoiceLabel::Ftl("options-minimap"),
            ChoiceLabel::Ftl("options-scroll-bar"),
        ],
    ),
    (
        "video.scrollAction",
        &[
            ChoiceLabel::Ftl("options-zooms-the-video"),
            ChoiceLabel::Ftl("options-zooms-the-video-reversed"),
            ChoiceLabel::Ftl("options-pans-the-video"),
            ChoiceLabel::Ftl("options-pans-the-video-x-and"),
            ChoiceLabel::Ftl("options-does-nothing"),
        ],
    ),
    (
        "video.ctrlScrollAction",
        &[
            ChoiceLabel::Ftl("options-zooms-the-video"),
            ChoiceLabel::Ftl("options-zooms-the-video-reversed"),
            ChoiceLabel::Ftl("options-pans-the-video"),
            ChoiceLabel::Ftl("options-pans-the-video-x-and"),
            ChoiceLabel::Ftl("options-does-nothing"),
        ],
    ),
    (
        "video.shiftScrollAction",
        &[
            ChoiceLabel::Ftl("options-zooms-the-video"),
            ChoiceLabel::Ftl("options-zooms-the-video-reversed"),
            ChoiceLabel::Ftl("options-pans-the-video"),
            ChoiceLabel::Ftl("options-pans-the-video-x-and"),
            ChoiceLabel::Ftl("options-does-nothing"),
        ],
    ),
    (
        "video.moveToActiveLine",
        &[
            ChoiceLabel::Ftl("video-double-clicking-a-line-always"),
            ChoiceLabel::Ftl("video-every-line-change"),
            ChoiceLabel::Ftl("video-clicking-a-line-or-editing-ff0577c0"),
            ChoiceLabel::Ftl("video-clicking-a-line-or-editing-e7496163"),
            ChoiceLabel::Ftl("video-editing-line-when-paused"),
            ChoiceLabel::Ftl("video-editing"),
        ],
    ),
    (
        "video.playAfterSelection",
        &[
            ChoiceLabel::Ftl("video-nothing"),
            ChoiceLabel::Ftl("video-audio-to-the-line-end"),
            ChoiceLabel::Ftl("video-video-and-audio-to-the-a2e07c81"),
            ChoiceLabel::Ftl("video-video-and-audio-to-the-b85d6599"),
        ],
    ),
    (
        "video.missingMatrix",
        &[
            ChoiceLabel::Ftl("options-leave-it-unset"),
            ChoiceLabel::Ftl("options-ask"),
            ChoiceLabel::Ftl("options-set-it-to-the-video"),
        ],
    ),
    (
        "video.matrixMismatch",
        &[
            ChoiceLabel::Ftl("options-keep-the-subtitles"),
            ChoiceLabel::Ftl("options-ask"),
            ChoiceLabel::Ftl("options-set-it-to-the-video"),
            ChoiceLabel::Ftl("options-convert-the-colours-and-set"),
        ],
    ),
    (
        "video.missingLayoutRes",
        &[
            ChoiceLabel::Ftl("options-leave-it-unset"),
            ChoiceLabel::Ftl("options-ask"),
            ChoiceLabel::Ftl("options-set-it-to-the-video"),
            ChoiceLabel::Ftl("options-set-it-to-the-script"),
        ],
    ),
    (
        "video.layoutResMismatch",
        &[
            ChoiceLabel::Ftl("options-never-ask"),
            ChoiceLabel::Ftl("options-ask-when-the-aspect-ratio"),
            ChoiceLabel::Ftl("options-always-ask"),
        ],
    ),
];

pub(crate) fn number_spec(setting: &str) -> Option<NumberSpec> {
    NUMBERS
        .iter()
        .find(|(id, _)| *id == setting)
        .map(|(_, spec)| *spec)
}

pub(crate) fn choice_labels(setting: &str) -> Option<&'static [ChoiceLabel]> {
    CHOICES
        .iter()
        .find(|(id, _)| *id == setting)
        .map(|(_, labels)| *labels)
}
