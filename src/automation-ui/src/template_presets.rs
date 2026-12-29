use std::collections::BTreeMap;
use std::fs;
use std::io::Read;
use std::path::PathBuf;

use hikari_automation::karaoke_templates::{Mode, karaok_effect, stock_effect};
use hikari_automation::{KaraokePreset, read_karaoke_preset};
use hikari_i18n::{FluentArgs, I18n};

pub(crate) const VALUE_SEPARATOR: char = '\x1e';
const MAX_PRESET_FILE_BYTES: u64 = 4 * 1024 * 1024;

#[derive(Debug, Clone, Copy)]
pub struct BuiltinPresetSpec {
    pub file: &'static str,
    pub title_id: &'static str,
    pub description_id: &'static str,
    pub kara_ok: bool,
    pub bytes: &'static [u8],
}

pub const BUILTIN_PRESETS: &[BuiltinPresetSpec] = &[
    BuiltinPresetSpec {
        file: "01-classic-fill.ass",
        title_id: "template-editor-classic-fill",
        description_id: "template-editor-the-karaoke-fills-from-left",
        kara_ok: false,
        bytes: include_bytes!("../../../assets/karaoke-presets/01-classic-fill.ass"),
    },
    BuiltinPresetSpec {
        file: "02-staggered-fade.ass",
        title_id: "template-editor-staggered-fade",
        description_id: "template-editor-syllables-fade-in-one-after",
        kara_ok: false,
        bytes: include_bytes!("../../../assets/karaoke-presets/02-staggered-fade.ass"),
    },
    BuiltinPresetSpec {
        file: "03-colour-sweep.ass",
        title_id: "template-editor-colour-sweep",
        description_id: "template-editor-a-second-colour-wipes-across",
        kara_ok: false,
        bytes: include_bytes!("../../../assets/karaoke-presets/03-colour-sweep.ass"),
    },
    BuiltinPresetSpec {
        file: "04-scale-pop.ass",
        title_id: "template-editor-scale-pop",
        description_id: "template-editor-each-syllable-swells-as-it",
        kara_ok: false,
        bytes: include_bytes!("../../../assets/karaoke-presets/04-scale-pop.ass"),
    },
    BuiltinPresetSpec {
        file: "05-bounce.ass",
        title_id: "template-editor-bounce",
        description_id: "template-editor-each-syllable-hops-up-and",
        kara_ok: false,
        bytes: include_bytes!("../../../assets/karaoke-presets/05-bounce.ass"),
    },
    BuiltinPresetSpec {
        file: "06-glow.ass",
        title_id: "template-editor-glow",
        description_id: "template-editor-a-soft-halo-flares-behind",
        kara_ok: false,
        bytes: include_bytes!("../../../assets/karaoke-presets/06-glow.ass"),
    },
    BuiltinPresetSpec {
        file: "07-sparkles.ass",
        title_id: "template-editor-sparkles",
        description_id: "template-editor-small-sparks-scatter-from-each",
        kara_ok: false,
        bytes: include_bytes!("../../../assets/karaoke-presets/07-sparkles.ass"),
    },
    BuiltinPresetSpec {
        file: "08-echo.ass",
        title_id: "template-editor-echo",
        description_id: "template-editor-a-copy-of-each-syllable",
        kara_ok: false,
        bytes: include_bytes!("../../../assets/karaoke-presets/08-echo.ass"),
    },
    BuiltinPresetSpec {
        file: "09-falling-letters.ass",
        title_id: "template-editor-falling-letters",
        description_id: "template-editor-letters-drop-into-place-one",
        kara_ok: false,
        bytes: include_bytes!("../../../assets/karaoke-presets/09-falling-letters.ass"),
    },
    BuiltinPresetSpec {
        file: "10-palette.ass",
        title_id: "template-editor-colour-per-line",
        description_id: "template-editor-lines-take-turns-through-a",
        kara_ok: false,
        bytes: include_bytes!("../../../assets/karaoke-presets/10-palette.ass"),
    },
    BuiltinPresetSpec {
        file: "11-word-pop.ass",
        title_id: "template-editor-word-pop",
        description_id: "template-editor-each-word-swells-as-it",
        kara_ok: true,
        bytes: include_bytes!("../../../assets/karaoke-presets/11-word-pop.ass"),
    },
    BuiltinPresetSpec {
        file: "12-word-wipe.ass",
        title_id: "template-editor-word-wipe",
        description_id: "template-editor-the-line-shows-whole-and",
        kara_ok: true,
        bytes: include_bytes!("../../../assets/karaoke-presets/12-word-wipe.ass"),
    },
    BuiltinPresetSpec {
        file: "13-letter-cascade.ass",
        title_id: "template-editor-letter-cascade",
        description_id: "template-editor-letters-appear-one-after-another",
        kara_ok: true,
        bytes: include_bytes!("../../../assets/karaoke-presets/13-letter-cascade.ass"),
    },
    BuiltinPresetSpec {
        file: "14-letter-shimmer.ass",
        title_id: "template-editor-letter-shimmer",
        description_id: "template-editor-each-letter-tilts-and-brightens",
        kara_ok: true,
        bytes: include_bytes!("../../../assets/karaoke-presets/14-letter-shimmer.ass"),
    },
    BuiltinPresetSpec {
        file: "15-furigana-rise.ass",
        title_id: "template-editor-furigana-rise",
        description_id: "template-editor-furigana-rises-into-place-over",
        kara_ok: true,
        bytes: include_bytes!("../../../assets/karaoke-presets/15-furigana-rise.ass"),
    },
    BuiltinPresetSpec {
        file: "16-early-lead-in.ass",
        title_id: "template-editor-early-lead-in",
        description_id: "template-editor-each-syllable-lights-up-a",
        kara_ok: true,
        bytes: include_bytes!("../../../assets/karaoke-presets/16-early-lead-in.ass"),
    },
    BuiltinPresetSpec {
        file: "17-wave-bounce.ass",
        title_id: "template-editor-wave-bounce",
        description_id: "template-editor-each-syllable-bobs-up-and",
        kara_ok: true,
        bytes: include_bytes!("../../../assets/karaoke-presets/17-wave-bounce.ass"),
    },
    BuiltinPresetSpec {
        file: "18-shape-burst.ass",
        title_id: "template-editor-shape-burst",
        description_id: "template-editor-six-stars-burst-out-of",
        kara_ok: true,
        bytes: include_bytes!("../../../assets/karaoke-presets/18-shape-burst.ass"),
    },
    BuiltinPresetSpec {
        file: "19-line-gradient.ass",
        title_id: "template-editor-line-gradient",
        description_id: "template-editor-the-line-s-letters-run",
        kara_ok: true,
        bytes: include_bytes!("../../../assets/karaoke-presets/19-line-gradient.ass"),
    },
    BuiltinPresetSpec {
        file: "20-thai-fade.ass",
        title_id: "template-editor-thai-fade",
        description_id: "template-editor-each-character-cluster-fades-in",
        kara_ok: true,
        bytes: include_bytes!("../../../assets/karaoke-presets/20-thai-fade.ass"),
    },
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginKaraokePreset {
    pub plugin_name: String,
    pub file: PathBuf,
    pub bytes: Option<Vec<u8>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PresetListItem {
    pub title: String,
    pub description: String,
    pub kara_ok: bool,
    pub file: Option<String>,
    pub plugin: Option<String>,
}

pub fn load_preset_at(index: usize, plugins: &[PluginKaraokePreset]) -> Option<KaraokePreset> {
    if let Some(spec) = BUILTIN_PRESETS.get(index) {
        return read_karaoke_preset(spec.bytes);
    }
    let plugin = plugins.get(index.checked_sub(BUILTIN_PRESETS.len())?)?;
    if let Some(bytes) = &plugin.bytes {
        read_karaoke_preset(bytes)
    } else {
        let meta = fs::symlink_metadata(&plugin.file).ok()?;
        let ft = meta.file_type();
        if !ft.is_file() || ft.is_symlink() {
            return None;
        }
        let file = fs::File::open(&plugin.file).ok()?;
        let mut bytes = Vec::new();
        file.take(MAX_PRESET_FILE_BYTES + 1)
            .read_to_end(&mut bytes)
            .ok()?;
        if (bytes.len() as u64) > MAX_PRESET_FILE_BYTES {
            return None;
        }
        read_karaoke_preset(&bytes)
    }
}

pub fn list_presets(i18n: &I18n, plugins: &[PluginKaraokePreset]) -> Vec<PresetListItem> {
    let mut out = Vec::with_capacity(BUILTIN_PRESETS.len() + plugins.len());
    for spec in BUILTIN_PRESETS {
        out.push(PresetListItem {
            title: i18n.get(spec.title_id).into_owned(),
            description: i18n.get(spec.description_id).into_owned(),
            kara_ok: spec.kara_ok,
            file: Some(spec.file.to_owned()),
            plugin: None,
        });
    }
    for (offset, plugin) in plugins.iter().enumerate() {
        let preset = load_preset_at(BUILTIN_PRESETS.len() + offset, plugins);
        let fallback_name = plugin
            .file
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default()
            .to_owned();
        let raw_title = preset
            .as_ref()
            .map(|p| p.title.clone())
            .unwrap_or(fallback_name);
        let mut args = FluentArgs::new();
        args.set("arg1", raw_title);
        args.set("arg2", plugin.plugin_name.as_str());
        let title = i18n.format("template-editor-text-ff6a670c", &args);
        out.push(PresetListItem {
            title,
            description: preset
                .as_ref()
                .map(|p| p.description.clone())
                .unwrap_or_default(),
            kara_ok: preset.as_ref().is_some_and(|p| p.kara_ok),
            file: None,
            plugin: Some(plugin.plugin_name.clone()),
        });
    }
    out
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct VariableEntry {
    pub name: &'static str,
    pub help_id: &'static str,
}

pub(crate) const TEMPLATE_VARIABLES: &[VariableEntry] = &[
    VariableEntry {
        name: "sstart",
        help_id: "template-editor-syllable-start-from-the-line",
    },
    VariableEntry {
        name: "send",
        help_id: "template-editor-syllable-end-from-the-line",
    },
    VariableEntry {
        name: "smid",
        help_id: "template-editor-middle-of-the-syllable-from",
    },
    VariableEntry {
        name: "sdur",
        help_id: "template-editor-syllable-duration-ms",
    },
    VariableEntry {
        name: "skdur",
        help_id: "template-editor-syllable-duration-in-centiseconds",
    },
    VariableEntry {
        name: "si",
        help_id: "template-editor-number-of-the-syllable-in",
    },
    VariableEntry {
        name: "sleft",
        help_id: "template-editor-x-of-the-syllable-s-a4e9491a",
    },
    VariableEntry {
        name: "scenter",
        help_id: "template-editor-x-of-the-syllable-s-18d7f58a",
    },
    VariableEntry {
        name: "sright",
        help_id: "template-editor-x-of-the-syllable-s-9e853d22",
    },
    VariableEntry {
        name: "swidth",
        help_id: "template-editor-width-of-the-syllable-px",
    },
    VariableEntry {
        name: "stop",
        help_id: "template-editor-y-of-the-syllable-s-aa9af98c",
    },
    VariableEntry {
        name: "smiddle",
        help_id: "template-editor-y-of-the-syllable-s-35aeb1c4",
    },
    VariableEntry {
        name: "sbottom",
        help_id: "template-editor-y-of-the-syllable-s-88535f24",
    },
    VariableEntry {
        name: "sheight",
        help_id: "template-editor-height-of-the-syllable-px",
    },
    VariableEntry {
        name: "sx",
        help_id: "template-editor-syllable-position-for-pos-by",
    },
    VariableEntry {
        name: "sy",
        help_id: "template-editor-syllable-position-for-pos-by",
    },
    VariableEntry {
        name: "layer",
        help_id: "template-editor-the-line-s-layer",
    },
    VariableEntry {
        name: "lstart",
        help_id: "template-editor-line-start-from-the-video",
    },
    VariableEntry {
        name: "lend",
        help_id: "template-editor-line-end-from-the-video",
    },
    VariableEntry {
        name: "ldur",
        help_id: "template-editor-line-duration-ms",
    },
    VariableEntry {
        name: "lmid",
        help_id: "template-editor-middle-of-the-line-from",
    },
    VariableEntry {
        name: "style",
        help_id: "template-editor-the-line-s-style",
    },
    VariableEntry {
        name: "actor",
        help_id: "template-editor-the-line-s-actor",
    },
    VariableEntry {
        name: "margin_l",
        help_id: "template-editor-left-margin",
    },
    VariableEntry {
        name: "margin_r",
        help_id: "template-editor-right-margin",
    },
    VariableEntry {
        name: "margin_v",
        help_id: "template-editor-vertical-margin",
    },
    VariableEntry {
        name: "margin_t",
        help_id: "template-editor-top-margin",
    },
    VariableEntry {
        name: "margin_b",
        help_id: "template-editor-bottom-margin",
    },
    VariableEntry {
        name: "syln",
        help_id: "template-editor-number-of-syllables-in-the",
    },
    VariableEntry {
        name: "li",
        help_id: "template-editor-index-of-the-line-in",
    },
    VariableEntry {
        name: "lleft",
        help_id: "template-editor-x-of-the-line-s-f443a2eb",
    },
    VariableEntry {
        name: "lcenter",
        help_id: "template-editor-x-of-the-line-s-f59bd641",
    },
    VariableEntry {
        name: "lright",
        help_id: "template-editor-x-of-the-line-s-007b8aff",
    },
    VariableEntry {
        name: "lwidth",
        help_id: "template-editor-width-of-the-line-px",
    },
    VariableEntry {
        name: "ltop",
        help_id: "template-editor-y-of-the-line-s-0ad5f982",
    },
    VariableEntry {
        name: "lmiddle",
        help_id: "template-editor-y-of-the-line-s-efa9ac1c",
    },
    VariableEntry {
        name: "lbottom",
        help_id: "template-editor-y-of-the-line-s-3fc78a24",
    },
    VariableEntry {
        name: "lheight",
        help_id: "template-editor-height-of-the-line-px",
    },
    VariableEntry {
        name: "lx",
        help_id: "template-editor-line-position-for-pos-by",
    },
    VariableEntry {
        name: "ly",
        help_id: "template-editor-line-position-for-pos-by",
    },
    VariableEntry {
        name: "start",
        help_id: "template-editor-sstart-lstart-in-a-pre",
    },
    VariableEntry {
        name: "end",
        help_id: "template-editor-send-lend-in-a-pre",
    },
    VariableEntry {
        name: "dur",
        help_id: "template-editor-sdur-ldur-in-a-pre",
    },
    VariableEntry {
        name: "kdur",
        help_id: "template-editor-skdur-the-line-s-duration",
    },
    VariableEntry {
        name: "mid",
        help_id: "template-editor-smid-from-the-line-s",
    },
    VariableEntry {
        name: "i",
        help_id: "template-editor-si-li-in-a-pre",
    },
    VariableEntry {
        name: "left",
        help_id: "template-editor-sleft-lleft-in-a-pre",
    },
    VariableEntry {
        name: "center",
        help_id: "template-editor-scenter-lcenter-in-a-pre",
    },
    VariableEntry {
        name: "right",
        help_id: "template-editor-sright-lright-in-a-pre",
    },
    VariableEntry {
        name: "width",
        help_id: "template-editor-swidth-lwidth-in-a-pre",
    },
    VariableEntry {
        name: "top",
        help_id: "template-editor-stop-ltop-in-a-pre",
    },
    VariableEntry {
        name: "middle",
        help_id: "template-editor-smiddle-lmiddle-in-a-pre",
    },
    VariableEntry {
        name: "bottom",
        help_id: "template-editor-sbottom-lbottom-in-a-pre",
    },
    VariableEntry {
        name: "height",
        help_id: "template-editor-sheight-lheight-in-a-pre",
    },
    VariableEntry {
        name: "x",
        help_id: "template-editor-sx-lx-in-a-pre",
    },
    VariableEntry {
        name: "y",
        help_id: "template-editor-sy-ly-in-a-pre",
    },
];

struct FunctionEntry {
    name: &'static str,
    insert: &'static str,
    help_id: &'static str,
}

const TEMPLATE_FUNCTIONS: &[FunctionEntry] = &[
    FunctionEntry {
        name: "retime",
        insert: "retime(\"syl\", 0, 0)",
        help_id: "template-editor-sets-the-generated-line-s-d90394db",
    },
    FunctionEntry {
        name: "relayer",
        insert: "relayer(1)",
        help_id: "template-editor-sets-the-generated-line-s-86620c25",
    },
    FunctionEntry {
        name: "restyle",
        insert: "restyle(\"\")",
        help_id: "template-editor-sets-the-generated-line-s-601924ce",
    },
    FunctionEntry {
        name: "maxloop",
        insert: "maxloop(2)",
        help_id: "template-editor-runs-the-template-this-many",
    },
    FunctionEntry {
        name: "loopctl",
        insert: "loopctl(1, 2)",
        help_id: "template-editor-sets-the-loop-s-counter",
    },
    FunctionEntry {
        name: "remember",
        insert: "remember(\"name\", 0)",
        help_id: "template-editor-keeps-a-value-for-recall",
    },
    FunctionEntry {
        name: "remember_if",
        insert: "remember_if(\"name\", 0, true)",
        help_id: "template-editor-keeps-a-value-when-the",
    },
    FunctionEntry {
        name: "recall",
        insert: "recall.name",
        help_id: "template-editor-a-value-kept-by-remember",
    },
    FunctionEntry {
        name: "j",
        insert: "j",
        help_id: "template-editor-the-loop-s-counter-from",
    },
    FunctionEntry {
        name: "maxj",
        insert: "maxj",
        help_id: "template-editor-the-loop-s-count",
    },
    FunctionEntry {
        name: "line",
        insert: "line.",
        help_id: "template-editor-the-line-being-generated",
    },
    FunctionEntry {
        name: "orgline",
        insert: "orgline.",
        help_id: "template-editor-the-karaoke-line",
    },
    FunctionEntry {
        name: "syl",
        insert: "syl.",
        help_id: "template-editor-the-syllable",
    },
    FunctionEntry {
        name: "basesyl",
        insert: "basesyl.",
        help_id: "template-editor-the-syllable-a-furigana-part",
    },
    FunctionEntry {
        name: "meta",
        insert: "meta.",
        help_id: "template-editor-the-script-s-resolution-and",
    },
    FunctionEntry {
        name: "math",
        insert: "math.",
        help_id: "template-editor-lua-s-math-library",
    },
    FunctionEntry {
        name: "string",
        insert: "string.",
        help_id: "template-editor-lua-s-string-library",
    },
    FunctionEntry {
        name: "_G",
        insert: "_G.",
        help_id: "template-editor-every-global-karaskel-s-included",
    },
];

struct LnMemberEntry {
    parent: &'static str,
    name: &'static str,
    insert: &'static str,
    help_id: &'static str,
}

const LN_MEMBERS: &[LnMemberEntry] = &[
    LnMemberEntry {
        parent: "ln",
        name: "init",
        insert: "init(tenv)",
        help_id: "template-editor-binds-ln-kara-to-the",
    },
    LnMemberEntry {
        parent: "ln",
        name: "syltime",
        insert: "syltime(0.5)",
        help_id: "template-editor-the-unit-s-start-plus",
    },
    LnMemberEntry {
        parent: "ln",
        name: "syldur",
        insert: "syldur(0.5)",
        help_id: "template-editor-this-share-of-the-unit",
    },
    LnMemberEntry {
        parent: "ln",
        name: "randomize",
        insert: "randomize(\"name\", 0, 10)",
        help_id: "template-editor-sets-a-template-variable-to",
    },
    LnMemberEntry {
        parent: "ln",
        name: "line",
        insert: "line.",
        help_id: "template-editor-tags-and-sizes-of-the-939b118b",
    },
    LnMemberEntry {
        parent: "ln",
        name: "syl",
        insert: "syl.",
        help_id: "template-editor-tags-and-sizes-of-the-509d0ab0",
    },
    LnMemberEntry {
        parent: "ln",
        name: "tag",
        insert: "tag.",
        help_id: "template-editor-builds-pos-move-and-t",
    },
    LnMemberEntry {
        parent: "ln",
        name: "wave",
        insert: "wave.",
        help_id: "template-editor-periodic-animation-as-t-steps",
    },
    LnMemberEntry {
        parent: "ln",
        name: "color",
        insert: "color.",
        help_id: "template-editor-colours-from-rgb-or-hsl",
    },
    LnMemberEntry {
        parent: "ln",
        name: "math",
        insert: "math.",
        help_id: "template-editor-rounding-ranges-and-interpolation",
    },
    LnMemberEntry {
        parent: "ln",
        name: "shapes",
        insert: "shapes.",
        help_id: "template-editor-drawings-for-p1",
    },
    LnMemberEntry {
        parent: "ln",
        name: "debug",
        insert: "debug.",
        help_id: "template-editor-the-progress-bar",
    },
    LnMemberEntry {
        parent: "ln.line",
        name: "tag",
        insert: "tag(\"blur\")",
        help_id: "template-editor-the-first-of-each-named-c6c9ee3b",
    },
    LnMemberEntry {
        parent: "ln.line",
        name: "tags",
        insert: "tags(\"t\")",
        help_id: "template-editor-every-one-of-each-named-695d9445",
    },
    LnMemberEntry {
        parent: "ln.line",
        name: "c",
        insert: "c(1)",
        help_id: "template-editor-the-karaoke-line-s-colour",
    },
    LnMemberEntry {
        parent: "ln.line",
        name: "a",
        insert: "a(1)",
        help_id: "template-editor-the-karaoke-line-s-alpha",
    },
    LnMemberEntry {
        parent: "ln.line",
        name: "style_c",
        insert: "style_c(1)",
        help_id: "template-editor-the-style-s-colour-n",
    },
    LnMemberEntry {
        parent: "ln.line",
        name: "style_a",
        insert: "style_a(1)",
        help_id: "template-editor-the-style-s-alpha-n",
    },
    LnMemberEntry {
        parent: "ln.line",
        name: "buffers",
        insert: "buffers(300, 300)",
        help_id: "template-editor-lead-in-and-lead-out",
    },
    LnMemberEntry {
        parent: "ln.line",
        name: "len_stripped",
        insert: "len_stripped()",
        help_id: "template-editor-characters-in-the-karaoke-line-acae9030",
    },
    LnMemberEntry {
        parent: "ln.line",
        name: "len",
        insert: "len()",
        help_id: "template-editor-characters-in-the-karaoke-line-730714aa",
    },
    LnMemberEntry {
        parent: "ln.line",
        name: "len_raw",
        insert: "len_raw()",
        help_id: "template-editor-characters-in-the-karaoke-line-c3f827cb",
    },
    LnMemberEntry {
        parent: "ln.syl",
        name: "tag",
        insert: "tag(\"blur\")",
        help_id: "template-editor-the-first-of-each-named-f8218a89",
    },
    LnMemberEntry {
        parent: "ln.syl",
        name: "tags",
        insert: "tags(\"t\")",
        help_id: "template-editor-every-one-of-each-named-cc2e791b",
    },
    LnMemberEntry {
        parent: "ln.syl",
        name: "c",
        insert: "c(1)",
        help_id: "template-editor-the-unit-s-colour-n",
    },
    LnMemberEntry {
        parent: "ln.syl",
        name: "a",
        insert: "a(1)",
        help_id: "template-editor-the-unit-s-alpha-n",
    },
    LnMemberEntry {
        parent: "ln.syl",
        name: "len_stripped",
        insert: "len_stripped()",
        help_id: "template-editor-characters-in-the-unit-without",
    },
    LnMemberEntry {
        parent: "ln.syl",
        name: "len",
        insert: "len()",
        help_id: "template-editor-characters-in-the-unit-s",
    },
    LnMemberEntry {
        parent: "ln.tag",
        name: "pos",
        insert: "pos(5)",
        help_id: "template-editor-an-and-pos-at-the",
    },
    LnMemberEntry {
        parent: "ln.tag",
        name: "move",
        insert: "move(0, 0, 0, 0)",
        help_id: "template-editor-an-and-move-from-offsets",
    },
    LnMemberEntry {
        parent: "ln.tag",
        name: "kanjipos",
        insert: "kanjipos()",
        help_id: "template-editor-vertical-placement-for-kanji-in",
    },
    LnMemberEntry {
        parent: "ln.tag",
        name: "t",
        insert: "t(0, 100, \"\")",
        help_id: "template-editor-t-with-whole-millisecond-times",
    },
    LnMemberEntry {
        parent: "ln.tag",
        name: "parse_transform",
        insert: "parse_transform(\"\")",
        help_id: "template-editor-reads-a-t-into-a",
    },
    LnMemberEntry {
        parent: "ln.tag",
        name: "mod_transform",
        insert: "mod_transform(\"\", \"+0\")",
        help_id: "template-editor-changes-a-t-s-times",
    },
    LnMemberEntry {
        parent: "ln.tag",
        name: "parse_move",
        insert: "parse_move(\"\")",
        help_id: "template-editor-reads-a-move-into-a",
    },
    LnMemberEntry {
        parent: "ln.wave",
        name: "new",
        insert: "new(\"sine\", 1000, 10)",
        help_id: "template-editor-a-wave-sine-square-triangle",
    },
    LnMemberEntry {
        parent: "ln.wave",
        name: "transform",
        insert: "transform(w, \"frz\")",
        help_id: "template-editor-t-steps-that-follow-a",
    },
    LnMemberEntry {
        parent: "ln.color",
        name: "byRGB",
        insert: "byRGB(255, 255, 255)",
        help_id: "template-editor-a-colour-from-red-green",
    },
    LnMemberEntry {
        parent: "ln.color",
        name: "byHSL",
        insert: "byHSL(0, 255, 128)",
        help_id: "template-editor-a-colour-from-hue-saturation-4d6a7e23",
    },
    LnMemberEntry {
        parent: "ln.color",
        name: "lumaHSL",
        insert: "lumaHSL(0, 255, 128)",
        help_id: "template-editor-a-colour-from-hue-saturation-35e601dd",
    },
    LnMemberEntry {
        parent: "ln.color",
        name: "rgb",
        insert: "rgb.",
        help_id: "template-editor-reads-or-adds-to-a-b573b3bd",
    },
    LnMemberEntry {
        parent: "ln.color",
        name: "hsl",
        insert: "hsl.",
        help_id: "template-editor-reads-or-adds-to-a-9d4bc40f",
    },
    LnMemberEntry {
        parent: "ln.math",
        name: "clamp",
        insert: "clamp(n, 0, 1)",
        help_id: "template-editor-n-kept-between-min-and",
    },
    LnMemberEntry {
        parent: "ln.math",
        name: "modloop",
        insert: "modloop(n, 0, 360)",
        help_id: "template-editor-n-wrapped-into-a-range",
    },
    LnMemberEntry {
        parent: "ln.math",
        name: "modbounce",
        insert: "modbounce(n, 0, 1)",
        help_id: "template-editor-n-bounced-back-and-forth",
    },
    LnMemberEntry {
        parent: "ln.math",
        name: "log",
        insert: "log(10, n)",
        help_id: "template-editor-the-logarithm-of-n-to",
    },
    LnMemberEntry {
        parent: "ln.math",
        name: "sgn",
        insert: "sgn(n)",
        help_id: "template-editor-1-for-a-negative-n",
    },
    LnMemberEntry {
        parent: "ln.math",
        name: "round",
        insert: "round(n, 2)",
        help_id: "template-editor-n-rounded-to-this-many",
    },
    LnMemberEntry {
        parent: "ln.math",
        name: "round_fast",
        insert: "round_fast(n)",
        help_id: "template-editor-n-rounded-to-a-whole",
    },
    LnMemberEntry {
        parent: "ln.math",
        name: "random",
        insert: "random(0, 1)",
        help_id: "template-editor-a-random-number-to-4",
    },
    LnMemberEntry {
        parent: "ln.math",
        name: "lerp",
        insert: "lerp(0.5, 0, 1)",
        help_id: "template-editor-between-two-numbers-colours-or",
    },
    LnMemberEntry {
        parent: "ln.math",
        name: "xerp",
        insert: "xerp(0.5, 0, 1, 2)",
        help_id: "template-editor-between-two-values-with-acceleration",
    },
    LnMemberEntry {
        parent: "ln.shapes",
        name: "shift",
        insert: "shift(\"\", 0, 0)",
        help_id: "template-editor-a-drawing-moved-by-x",
    },
    LnMemberEntry {
        parent: "ln.shapes",
        name: "rectangle",
        insert: "rectangle(20, 10)",
        help_id: "template-editor-a-rectangle-drawing",
    },
    LnMemberEntry {
        parent: "ln.shapes",
        name: "roundedRectangle",
        insert: "roundedRectangle(20, 10, 3)",
        help_id: "template-editor-a-rectangle-drawing-with-round",
    },
    LnMemberEntry {
        parent: "ln.shapes",
        name: "circle",
        insert: "circle(10)",
        help_id: "template-editor-a-circle-drawing",
    },
    LnMemberEntry {
        parent: "ln.shapes",
        name: "triangle",
        insert: "triangle(10)",
        help_id: "template-editor-an-equilateral-triangle-drawing",
    },
    LnMemberEntry {
        parent: "ln.shapes",
        name: "polygon",
        insert: "polygon(6, 10)",
        help_id: "template-editor-a-regular-polygon-drawing",
    },
    LnMemberEntry {
        parent: "ln.shapes",
        name: "gear",
        insert: "gear(10, 15, 20, 8, 0.5, 0.5, 0.5)",
        help_id: "template-editor-a-gear-drawing",
    },
    LnMemberEntry {
        parent: "ln.shapes",
        name: "star",
        insert: "star",
        help_id: "template-editor-a-ready-made-drawing",
    },
    LnMemberEntry {
        parent: "ln.shapes",
        name: "heart",
        insert: "heart",
        help_id: "template-editor-a-ready-made-drawing",
    },
    LnMemberEntry {
        parent: "ln.shapes",
        name: "twinkle1",
        insert: "twinkle1",
        help_id: "template-editor-a-ready-made-drawing",
    },
    LnMemberEntry {
        parent: "ln.shapes",
        name: "twinkle2",
        insert: "twinkle2",
        help_id: "template-editor-a-ready-made-drawing",
    },
    LnMemberEntry {
        parent: "ln.shapes",
        name: "twinkle3",
        insert: "twinkle3",
        help_id: "template-editor-a-ready-made-drawing",
    },
    LnMemberEntry {
        parent: "ln.shapes",
        name: "snowflake",
        insert: "snowflake",
        help_id: "template-editor-a-ready-made-drawing",
    },
    LnMemberEntry {
        parent: "ln.shapes",
        name: "stolengleam",
        insert: "stolengleam",
        help_id: "template-editor-a-ready-made-drawing",
    },
    LnMemberEntry {
        parent: "ln.debug",
        name: "prog",
        insert: "prog(0.5)",
        help_id: "template-editor-sets-the-progress-bar-0",
    },
];

const LN_SHORTHANDS: &[FunctionEntry] = &[
    FunctionEntry {
        name: "st",
        insert: "st(0.5)",
        help_id: "template-editor-the-unit-s-start-plus",
    },
    FunctionEntry {
        name: "sd",
        insert: "sd(0.5)",
        help_id: "template-editor-this-share-of-the-unit",
    },
    FunctionEntry {
        name: "gc",
        insert: "gc(1)",
        help_id: "template-editor-the-karaoke-line-s-colour",
    },
    FunctionEntry {
        name: "ga",
        insert: "ga(1)",
        help_id: "template-editor-the-karaoke-line-s-alpha",
    },
    FunctionEntry {
        name: "rgb",
        insert: "rgb(255, 255, 255)",
        help_id: "template-editor-a-colour-from-red-green",
    },
    FunctionEntry {
        name: "hsl",
        insert: "hsl(0, 255, 128)",
        help_id: "template-editor-a-colour-from-hue-saturation-4d6a7e23",
    },
    FunctionEntry {
        name: "hsy",
        insert: "hsy(0, 255, 128)",
        help_id: "template-editor-a-colour-from-hue-saturation-35e601dd",
    },
    FunctionEntry {
        name: "rnd",
        insert: "rnd(0, 1)",
        help_id: "template-editor-a-random-number-to-4",
    },
    FunctionEntry {
        name: "set",
        insert: "set(\"name\", 0)",
        help_id: "template-editor-sets-a-template-variable",
    },
    FunctionEntry {
        name: "rset",
        insert: "rset(\"name\", 0, 10)",
        help_id: "template-editor-sets-a-template-variable-to",
    },
    FunctionEntry {
        name: "clamp",
        insert: "clamp(n, 0, 1)",
        help_id: "template-editor-n-kept-between-min-and",
    },
    FunctionEntry {
        name: "fl",
        insert: "fl(n)",
        help_id: "template-editor-n-rounded-down",
    },
];

const LN_ROOT: FunctionEntry = FunctionEntry {
    name: "ln",
    insert: "ln.",
    help_id: "template-editor-karaok-s-ln-kara-library",
};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LnUse {
    pub loaded: bool,
    pub initialised: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TemplateCompletion {
    pub name: String,
    pub insert: String,
    pub from: usize,
    pub help: String,
    pub value: String,
}

fn is_ident_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn qualifier_before(chars: &[char], from: usize) -> String {
    let mut at = from;
    while at > 0 && chars[at - 1] == '.' {
        let mut start = at - 1;
        while start > 0 && is_ident_char(chars[start - 1]) {
            start -= 1;
        }
        if start == at - 1 {
            break;
        }
        at = start;
    }
    if at == from {
        String::new()
    } else {
        chars[at..from - 1].iter().collect()
    }
}

pub fn compute_completions(
    i18n: &I18n,
    text: &str,
    cursor_chars: usize,
    current_is_code: bool,
    ln_use: LnUse,
    values: &BTreeMap<String, String>,
) -> Vec<TemplateCompletion> {
    let chars: Vec<char> = text.chars().collect();
    let cursor = cursor_chars.min(chars.len());
    let mut from = cursor;
    while from > 0 && is_ident_char(chars[from - 1]) {
        from -= 1;
    }
    let prefix: String = chars[from..cursor].iter().collect();
    let mut out = Vec::new();

    if from > 0 && chars[from - 1] == '$' {
        let prefix_lower = prefix.to_ascii_lowercase();
        for var in TEMPLATE_VARIABLES {
            if !var.name.to_ascii_lowercase().starts_with(&prefix_lower) {
                continue;
            }
            out.push(TemplateCompletion {
                name: format!("${}", var.name),
                insert: format!("${}", var.name),
                from: from - 1,
                help: i18n.get(var.help_id).into_owned(),
                value: values.get(var.name).cloned().unwrap_or_default(),
            });
        }
        return out;
    }

    if !current_is_code {
        let bangs = chars[..from].iter().filter(|&&c| c == '!').count();
        if bangs % 2 == 0 {
            return out;
        }
    }

    let mut add = |name: &str, insert: &str, help_id: &str| {
        if !name.starts_with(&prefix) {
            return;
        }
        out.push(TemplateCompletion {
            name: name.to_owned(),
            insert: insert.to_owned(),
            from,
            help: i18n.get(help_id).into_owned(),
            value: String::new(),
        });
    };

    let qualifier = qualifier_before(&chars, from);
    if qualifier == "ln" || qualifier.starts_with("ln.") {
        for member in LN_MEMBERS {
            if qualifier == member.parent {
                add(member.name, member.insert, member.help_id);
            }
        }
        return out;
    }

    if current_is_code {
        return out;
    }

    for func in TEMPLATE_FUNCTIONS {
        add(func.name, func.insert, func.help_id);
    }
    if ln_use.loaded {
        add(LN_ROOT.name, LN_ROOT.insert, LN_ROOT.help_id);
    }
    if ln_use.initialised {
        for func in LN_SHORTHANDS {
            add(func.name, func.insert, func.help_id);
        }
    }
    out
}

const TEMPLATE_CLASSES: &[&str] = &["pre-line", "line", "syl", "char", "furi"];
const CODE_CLASSES: &[&str] = &["once", "line", "syl", "furi"];
const MODIFIER_WORDS: &[&str] = &[
    "all", "repeat", "loop", "notext", "keeptags", "noblank", "multi", "fx", "fxgroup",
];

fn takes_argument(word: &str) -> bool {
    matches!(
        word.to_ascii_lowercase().as_str(),
        "loop" | "repeat" | "fx" | "fxgroup"
    )
}

fn same_modifier(a: &str, b: &str) -> bool {
    let norm = |w: &str| {
        if w.eq_ignore_ascii_case("repeat") {
            "loop".to_owned()
        } else {
            w.to_ascii_lowercase()
        }
    };
    norm(a) == norm(b)
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct EffectWords {
    kind: String,
    class_words: Vec<String>,
    other_classes: Vec<String>,
    modifiers: Vec<String>,
}

fn split_effect(effect: &str) -> EffectWords {
    let mut out = EffectWords::default();
    let words: Vec<&str> = effect.split_whitespace().collect();
    if words.is_empty() {
        return out;
    }
    out.kind = words[0].to_owned();
    let kind_lower = out.kind.to_ascii_lowercase();
    let classes = if kind_lower == "code" {
        CODE_CLASSES
    } else {
        TEMPLATE_CLASSES
    };
    let mut i = 1;
    while i < words.len() {
        let word = words[i].to_ascii_lowercase();
        if !out.class_words.is_empty() && classes.contains(&word.as_str()) {
            out.other_classes.push(words[i].to_owned());
        } else if out.class_words.is_empty() && classes.contains(&word.as_str()) {
            out.class_words.push(words[i].to_owned());
            let line_class = word == "line" || word == "pre-line";
            if kind_lower == "template"
                && line_class
                && i + 1 < words.len()
                && !MODIFIER_WORDS.contains(&words[i + 1].to_ascii_lowercase().as_str())
                && !TEMPLATE_CLASSES.contains(&words[i + 1].to_ascii_lowercase().as_str())
            {
                i += 1;
                out.class_words.push(words[i].to_owned());
            }
        } else {
            out.modifiers.push(words[i].to_owned());
            if takes_argument(&word) && i + 1 < words.len() {
                i += 1;
                out.modifiers.push(words[i].to_owned());
            }
        }
        i += 1;
    }
    out
}

fn join_effect(w: &EffectWords) -> String {
    let mut all = Vec::new();
    if !w.kind.is_empty() {
        all.push(w.kind.as_str());
    }
    for s in &w.class_words {
        all.push(s.as_str());
    }
    for s in &w.other_classes {
        all.push(s.as_str());
    }
    for s in &w.modifiers {
        all.push(s.as_str());
    }
    all.join(" ")
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EffectParts {
    pub kind: String,
    pub class_name: String,
    pub name: String,
    pub modifiers: Vec<String>,
}

pub fn effect_in_mode(stock_effect_text: &str, mode: Mode) -> String {
    match mode {
        Mode::KaraOK => karaok_effect(stock_effect_text),
        Mode::Stock => stock_effect_text.to_owned(),
    }
}

pub fn stock_effect_of(effect: &str, mode: Mode) -> String {
    match mode {
        Mode::KaraOK => stock_effect(effect),
        Mode::Stock => effect.to_owned(),
    }
}

pub fn effect_parts(effect: &str, mode: Mode) -> EffectParts {
    let stock = stock_effect_of(effect, mode);
    let w = split_effect(&stock);
    EffectParts {
        kind: w.kind.to_ascii_lowercase(),
        class_name: w
            .class_words
            .first()
            .map(|s| s.to_ascii_lowercase())
            .unwrap_or_default(),
        name: w.class_words.get(1).cloned().unwrap_or_default(),
        modifiers: w.modifiers,
    }
}

pub fn effect_with_class(effect: &str, class_name: &str, mode: Mode) -> String {
    let stock = stock_effect_of(effect, mode);
    let mut w = split_effect(&stock);
    if w.kind.is_empty() {
        w.kind = "template".to_owned();
    }
    let name = w.class_words.get(1).cloned().unwrap_or_default();
    w.class_words.clear();
    w.other_classes.clear();
    if !class_name.is_empty() {
        w.class_words.push(class_name.to_owned());
    }
    if !name.is_empty() && (class_name == "line" || class_name == "pre-line") {
        w.class_words.push(name);
    }
    effect_in_mode(&join_effect(&w), mode)
}

pub fn effect_with_modifier(effect: &str, word: &str, on: bool, mode: Mode) -> String {
    let stock = stock_effect_of(effect, mode);
    let mut w = split_effect(&stock);
    let given: Vec<&str> = word.split(' ').filter(|s| !s.is_empty()).collect();
    if given.is_empty() {
        return effect.to_owned();
    }
    let mut kept = Vec::new();
    let mut k = 0;
    while k < w.modifiers.len() {
        let argument = takes_argument(&w.modifiers[k]) && k + 1 < w.modifiers.len();
        if same_modifier(&w.modifiers[k], given[0]) {
            k += 1 + usize::from(argument);
            continue;
        }
        kept.push(w.modifiers[k].clone());
        if argument {
            k += 1;
            kept.push(w.modifiers[k].clone());
        }
        k += 1;
    }
    w.modifiers = kept;
    if on {
        for part in given {
            w.modifiers.push(part.to_owned());
        }
    }
    effect_in_mode(&join_effect(&w), mode)
}

pub fn has_modifier(effect: &str, word: &str) -> bool {
    let given: Vec<&str> = word.split(' ').filter(|s| !s.is_empty()).collect();
    if given.is_empty() {
        return false;
    }
    let modifiers = split_effect(effect).modifiers;
    let mut k = 0;
    while k < modifiers.len() {
        if same_modifier(&modifiers[k], given[0]) {
            return true;
        }
        if takes_argument(&modifiers[k]) {
            k += 1;
        }
        k += 1;
    }
    false
}

/// Strips Lua chunk prefixes like `[string "…"]:3: ` and trailing full stop from a Lua error line.
pub fn lua_message(message: &str) -> (usize, String) {
    let mut first = message.lines().next().unwrap_or("").trim().to_owned();
    let mut line = 0usize;
    while let Some(pos) = first.find("[string \"") {
        let rest = &first[pos + 9..];
        let Some(end_quote) = rest.find("\"]:") else {
            break;
        };
        let after_quote = &rest[end_quote + 3..];
        let digits_len = after_quote
            .bytes()
            .take_while(|b| b.is_ascii_digit())
            .count();
        if digits_len == 0 || !after_quote[digits_len..].starts_with(": ") {
            break;
        }
        if let Ok(parsed) = after_quote[..digits_len].parse::<usize>() {
            line = parsed;
        }
        first = after_quote[digits_len + 2..].trim().to_owned();
    }
    if first.ends_with('.') || first.ends_with('\u{3002}') {
        first.pop();
    }
    (line, first)
}

/// Converts a 1-based UTF-8 byte range into character offsets `[start, end]`.
pub fn char_range(text: &str, byte_start_1based: usize, byte_len: usize) -> Option<(usize, usize)> {
    if byte_start_1based == 0 {
        return None;
    }
    let start_byte = byte_start_1based - 1;
    let end_byte = start_byte.checked_add(byte_len)?;
    if end_byte > text.len()
        || !text.is_char_boundary(start_byte)
        || !text.is_char_boundary(end_byte)
    {
        return None;
    }
    let start_chars = text[..start_byte].chars().count();
    let len_chars = text[start_byte..end_byte].chars().count();
    Some((start_chars, start_chars + len_chars))
}

pub fn strip_ass_tags_plain(text: &[u8]) -> String {
    let s = String::from_utf8_lossy(text);
    let mut out = String::with_capacity(s.len());
    let mut rest = &*s;
    while let Some((shown, block)) = rest.split_once('{') {
        let Some((_, after)) = block.split_once('}') else {
            break;
        };
        out.push_str(shown);
        rest = after;
    }
    out.push_str(rest);
    ["\\N", "\\n", "\\h"]
        .iter()
        .fold(out, |text, escape| text.replace(escape, " "))
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_presets_parse_and_plugin_loader_rejects_oversized_or_symlink() {
        assert_eq!(BUILTIN_PRESETS.len(), 20);
        for index in 0..BUILTIN_PRESETS.len() {
            let preset = load_preset_at(index, &[]).expect("bundled preset parses");
            assert!(!preset.title.is_empty());
            assert!(!preset.lines.is_empty());
        }

        let dir = std::env::temp_dir().join(format!(
            "hikari-template-preset-guard-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp dir");

        let oversized = dir.join("oversized.ass");
        let mut padded = [BUILTIN_PRESETS[0].bytes, b"\n;"].concat();
        padded.resize(MAX_PRESET_FILE_BYTES as usize + 64, b' ');
        assert!(read_karaoke_preset(&padded).is_some());
        fs::write(&oversized, padded).unwrap();
        let plugins = vec![PluginKaraokePreset {
            plugin_name: "p".into(),
            file: oversized,
            bytes: None,
        }];
        assert!(load_preset_at(BUILTIN_PRESETS.len(), &plugins).is_none());

        #[cfg(unix)]
        {
            let real = dir.join("real.ass");
            fs::write(&real, BUILTIN_PRESETS[0].bytes).unwrap();
            let link = dir.join("link.ass");
            std::os::unix::fs::symlink(&real, &link).unwrap();
            let link_plugins = vec![PluginKaraokePreset {
                plugin_name: "p".into(),
                file: link,
                bytes: None,
            }];
            assert!(load_preset_at(BUILTIN_PRESETS.len(), &link_plugins).is_none());
        }

        let _ = fs::remove_dir_all(&dir);
    }
}
