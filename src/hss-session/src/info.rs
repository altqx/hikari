use crate::binding::UnsupportedEdit;
use crate::draft::Draft;
use crate::reconcile::text;
use hikari_hss::{
    AssBlock, BlockMeta, Collisions, HssBlock, HssHeader, SOURCE_STAMP_KEY, is_view_state_key,
    parse_hss_number,
};
use std::collections::BTreeMap;

pub(crate) type InfoPair = (Vec<u8>, Vec<u8>);

fn flag(value: &str) -> bool {
    !value.eq_ignore_ascii_case("no")
}

#[derive(Default)]
struct Pairs {
    playres: [Option<u32>; 2],
    layoutres: [Option<u32>; 2],
    cps: [Option<u32>; 2],
}

impl Pairs {
    fn slot(&mut self, key: &str) -> Option<&mut Option<u32>> {
        match key {
            "PlayResX" => Some(&mut self.playres[0]),
            "PlayResY" => Some(&mut self.playres[1]),
            "LayoutResX" => Some(&mut self.layoutres[0]),
            "LayoutResY" => Some(&mut self.layoutres[1]),
            "Hikari CPS Warning" => Some(&mut self.cps[0]),
            "Hikari CPS Error" => Some(&mut self.cps[1]),
            _ => None,
        }
    }
}

const PAIRED: [(&str, &str); 3] = [
    ("PlayResX", "PlayResY"),
    ("LayoutResX", "LayoutResY"),
    ("Hikari CPS Warning", "Hikari CPS Error"),
];

fn set<T>(slot: &mut T, value: Option<T>) -> bool {
    match value {
        Some(value) => {
            *slot = value;
            true
        }
        None => false,
    }
}

/// Writes a `[Script Info]` value into its header field; false when no field can hold it.
fn apply_info(header: &mut HssHeader, key: &str, value: &str) -> bool {
    let owned = || Some(value.to_owned());
    match key {
        "Title" => header.title = owned(),
        "Original Script" => header.original_script = owned(),
        "Original Translation" => header.original_translation = owned(),
        "Original Editing" => header.original_editing = owned(),
        "Original Timing" => header.original_timing = owned(),
        "Synch Point" => header.synch_point = owned(),
        "Script Updated By" => header.updated_by = owned(),
        "Update Details" => header.update_details = owned(),
        "YCbCr Matrix" => header.ycbcr = owned(),
        "Honya Project" => header.honya = owned(),
        "ScaledBorderAndShadow" => header.scaled_border = flag(value),
        "Kerning" => header.kerning = Some(value.eq_ignore_ascii_case("yes")),
        "WrapStyle" => {
            return set(&mut header.wrap, value.parse().ok().filter(|w| *w <= 3));
        }
        "Collisions" => {
            let collisions = if value.eq_ignore_ascii_case("reverse") {
                Some(Collisions::Reverse)
            } else {
                value
                    .eq_ignore_ascii_case("normal")
                    .then_some(Collisions::Normal)
            };
            return set(&mut header.collisions, collisions);
        }
        "Timer" => return set(&mut header.timer, parse_hss_number(value).map(Some)),
        "Hikari Line Length" => return set(&mut header.line_length, value.parse().ok().map(Some)),
        "Hikari Max Lines" => return set(&mut header.max_lines, value.parse().ok().map(Some)),
        "ScriptType" => {}
        _ => return false,
    }
    true
}

pub(crate) fn reconcile_info(hss: &mut Draft, document: &[InfoPair]) {
    let defaults = HssHeader::with_defaults();
    let mut header = HssHeader {
        title: None,
        original_script: None,
        original_translation: None,
        original_editing: None,
        original_timing: None,
        synch_point: None,
        updated_by: None,
        update_details: None,
        wrap: defaults.wrap,
        scaled_border: defaults.scaled_border,
        ycbcr: None,
        collisions: defaults.collisions,
        kerning: None,
        timer: None,
        line_length: None,
        max_lines: None,
        honya: None,
        ..hss.header.clone()
    };

    let mut pairs = Pairs::default();
    for (key, value) in document {
        if let Some(slot) = pairs.slot(&text(key)) {
            *slot = text(value).trim().parse().ok();
        }
    }
    let [playres, layoutres, cps] =
        [pairs.playres, pairs.layoutres, pairs.cps].map(|[a, b]| a.zip(b));
    header.playres = playres;
    header.layoutres = layoutres;
    header.cps = cps;
    let paired = |key: &str| {
        PAIRED
            .iter()
            .zip([playres, layoutres, cps])
            .any(|((a, b), held)| held.is_some() && (key == *a || key == *b))
    };

    let mut info = Vec::new();
    for (key, value) in document {
        let (key, value) = (text(key), text(value));
        if is_unheld_key(&key) || paired(&key) || apply_info(&mut header, &key, value.trim()) {
            continue;
        }
        info.push(format!("{key}: {value}"));
    }
    if header != hss.header {
        header.meta.edited = true;
        hss.header = header;
    }

    let held = hss
        .blocks
        .iter()
        .enumerate()
        .find_map(|(at, b)| match &**b {
            HssBlock::Ass(ass) => Some((at, ass)),
            _ => None,
        });
    match held {
        Some((at, ass)) if ass.info != info => {
            let mut ass = ass.clone();
            ass.info = info;
            ass.meta.edited = true;
            hss.blocks[at] = HssBlock::Ass(ass).into();
        }
        Some(_) => {}
        None if !info.is_empty() => hss.blocks.push(
            HssBlock::Ass(AssBlock {
                info,
                meta: BlockMeta::edited_default(),
                ..AssBlock::default()
            })
            .into(),
        ),
        None => {}
    }
}

/// View state, and the stamp of the `.hss` that an `.ass` was made from.
fn is_unheld_key(key: &str) -> bool {
    is_view_state_key(key) || key.eq_ignore_ascii_case(SOURCE_STAMP_KEY)
}

/// Every value by key, spelled one way, without view state and without values that are the default.
fn facts(pairs: &[InfoPair]) -> BTreeMap<String, Vec<String>> {
    let mut out: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (key, value) in pairs {
        let (key, value) = (text(key), text(value).trim().to_owned());
        let value = match key.as_str() {
            "ScaledBorderAndShadow" => if flag(&value) { "yes" } else { "no" }.to_owned(),
            "Kerning" | "Collisions" => value.to_lowercase(),
            "Timer" | "PlayResX" | "PlayResY" | "LayoutResX" | "LayoutResY" => {
                parse_hss_number(&value).map_or(value, |n| n.to_string())
            }
            _ => value,
        };
        let default = matches!(
            (key.as_str(), value.as_str()),
            ("ScriptType", _)
                | (_, "")
                | ("WrapStyle", "0")
                | ("ScaledBorderAndShadow", "yes")
                | ("Collisions", "normal")
        );
        if !default && !is_unheld_key(&key) {
            out.entry(key).or_default().push(value);
        }
    }
    out
}

pub(crate) fn lost_info(document: &[InfoPair], read_back: &[InfoPair]) -> Vec<UnsupportedEdit> {
    let (wanted, held) = (facts(document), facts(read_back));
    wanted
        .keys()
        .chain(held.keys().filter(|key| !wanted.contains_key(*key)))
        .filter(|key| wanted.get(*key) != held.get(*key))
        .map(|key| UnsupportedEdit::ScriptInfoNotKept { key: key.clone() })
        .collect()
}
