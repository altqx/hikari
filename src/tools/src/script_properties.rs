use std::collections::BTreeSet;

use hikari_document::{Command, CommandRefusal, DocumentSession, SubtitleDocument};
use hikari_settings::{Settings, SettingsStorage};
use hikari_subtitle::SubtitleFormat;

use crate::reading_limits::{ReadingLimits, ScriptInfoWrite, reading_limits_info};

const MATRIX_NAMES: [&[u8]; 9] = [
    b"None", b"TV.601", b"PC.601", b"TV.709", b"PC.709", b"TV.FCC", b"PC.FCC", b"TV.240M",
    b"PC.240M",
];

/// Script Info properties shown and edited in the Script Properties dialog.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScriptProperties {
    pub title: Vec<u8>,
    pub original_script: Vec<u8>,
    pub original_translation: Vec<u8>,
    pub original_editing: Vec<u8>,
    pub original_timing: Vec<u8>,
    pub synch_point: Vec<u8>,
    pub updated_by: Vec<u8>,
    pub update_details: Vec<u8>,
    pub play_res_x: i32,
    pub play_res_y: i32,
    pub layout_res_x: i32,
    pub layout_res_y: i32,
    pub matrix: i32,
    pub wrap_style: i32,
    pub reverse_collisions: bool,
    pub scaled_border_and_shadow: bool,
    pub reading_limits: Option<ReadingLimits>,
}

impl Default for ScriptProperties {
    fn default() -> Self {
        Self {
            title: Vec::new(),
            original_script: Vec::new(),
            original_translation: Vec::new(),
            original_editing: Vec::new(),
            original_timing: Vec::new(),
            synch_point: Vec::new(),
            updated_by: Vec::new(),
            update_details: Vec::new(),
            play_res_x: 0,
            play_res_y: 0,
            layout_res_x: 0,
            layout_res_y: 0,
            matrix: 0,
            wrap_style: 0,
            reverse_collisions: false,
            scaled_border_and_shadow: true,
            reading_limits: None,
        }
    }
}

/// Which fields the user edited in the Script Properties dialog.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ScriptPropertiesEdits {
    pub title: bool,
    pub original_script: bool,
    pub original_translation: bool,
    pub original_editing: bool,
    pub original_timing: bool,
    pub synch_point: bool,
    pub updated_by: bool,
    pub update_details: bool,
    pub play_res_x: bool,
    pub play_res_y: bool,
    pub layout_res_x: bool,
    pub layout_res_y: bool,
    pub reading_limits: bool,
}

/// One Script Info credit field change suggested on save.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScriptInfoChange {
    pub key: Vec<u8>,
    pub from: Vec<u8>,
    pub to: Vec<u8>,
}

fn to_int(value: Option<&[u8]>) -> i32 {
    let Some(bytes) = value else {
        return 0;
    };
    let mut i = 0;
    while i < bytes.len() && bytes[i].is_ascii_whitespace() {
        i += 1;
    }
    let neg = if bytes.get(i) == Some(&b'-') {
        i += 1;
        true
    } else {
        if bytes.get(i) == Some(&b'+') {
            i += 1;
        }
        false
    };
    let mut acc: i64 = 0;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        acc = acc
            .saturating_mul(10)
            .saturating_add((bytes[i] - b'0') as i64);
        i += 1;
    }
    if neg { (-acc) as i32 } else { acc as i32 }
}

fn from_int(value: i32) -> Vec<u8> {
    value.to_string().into_bytes()
}

fn ass_res(document: &SubtitleDocument) -> (i32, i32) {
    let x = to_int(document.script_info(b"PlayResX"));
    let y = to_int(document.script_info(b"PlayResY"));
    if x < 1 && y < 1 {
        (1280, 720)
    } else if x < 1 {
        ((y as f32 as f64 * (16.0 / 9.0)) as i32, y)
    } else if y < 1 {
        (x, (x as f32 as f64 * (9.0 / 16.0)) as i32)
    } else {
        (x, y)
    }
}

/// Whether a value that the file leaves out stays out. A `.hss` holds only what somebody chose.
fn keeps_gaps(document: &SubtitleDocument) -> bool {
    document.parts().native.is_some()
}

/// The YCbCr matrix choices offered by Script Properties (`None` through `PC.240M`).
pub fn matrix_names() -> &'static [&'static [u8]] {
    &MATRIX_NAMES
}

/// Reads the current `[Script Info]` values shown when Script Properties opens.
pub fn script_properties(document: &SubtitleDocument) -> ScriptProperties {
    let text = |key: &[u8]| document.script_info(key).map(Vec::from).unwrap_or_default();
    let (play_res_x, play_res_y) = if keeps_gaps(document) {
        let size = |key: &[u8]| to_int(document.script_info(key));
        (size(b"PlayResX"), size(b"PlayResY"))
    } else {
        ass_res(document)
    };
    let matrix_val = text(b"YCbCr Matrix");
    let matrix = MATRIX_NAMES
        .iter()
        .position(|&name| name == matrix_val.as_slice())
        .map_or(0, |i| i as i32);
    ScriptProperties {
        title: text(b"Title"),
        original_script: text(b"Original Script"),
        original_translation: text(b"Original Translation"),
        original_editing: text(b"Original Editing"),
        original_timing: text(b"Original Timing"),
        synch_point: text(b"Synch Point"),
        updated_by: text(b"Script Updated By"),
        update_details: text(b"Update Details"),
        play_res_x,
        play_res_y,
        layout_res_x: to_int(document.script_info(b"LayoutResX")),
        layout_res_y: to_int(document.script_info(b"LayoutResY")),
        matrix,
        wrap_style: to_int(document.script_info(b"WrapStyle")),
        reverse_collisions: text(b"Collisions") == b"Reverse",
        scaled_border_and_shadow: text(b"ScaledBorderAndShadow") != b"no",
        reading_limits: None,
    }
}

/// Applies edited Script Properties in a single undo step, or none when nothing changes.
pub fn apply_script_properties(
    session: &mut DocumentSession,
    edited: &ScriptProperties,
    edits: ScriptPropertiesEdits,
    link_resolutions: bool,
) -> Result<(), CommandRefusal> {
    let doc = session.document();
    let keeps_gaps = keeps_gaps(doc);
    let mut writes: Vec<ScriptInfoWrite> = Vec::new();
    let mut put = |key: &[u8], value: Vec<u8>| {
        writes.push(ScriptInfoWrite {
            key: key.to_vec(),
            value: Some(value),
        });
    };
    if !keeps_gaps {
        let x = to_int(doc.script_info(b"PlayResX"));
        let y = to_int(doc.script_info(b"PlayResY"));
        let (fx, fy) = ass_res(doc);
        if x < 1 && y < 1 {
            put(b"PlayResX", b"1280".to_vec());
            put(b"PlayResY", b"720".to_vec());
        } else if x < 1 {
            put(b"PlayResX", from_int(fx));
        } else if y < 1 {
            put(b"PlayResY", from_int(fy));
        }
    }
    let mut newx = edited.play_res_x;
    let mut newy = edited.play_res_y;
    let mut newlx = edited.layout_res_x;
    let mut newly = edited.layout_res_y;
    if newx < 1 && newy < 1 {
        newx = 1280;
        newy = 720;
    } else if newx < 1 {
        newx = (newy as f32 as f64 * (16.0 / 9.0)) as i32;
    } else if newy < 1 {
        newy = (newx as f32 as f64 * (9.0 / 16.0)) as i32;
    }
    if newlx < 1 && newly < 1 {
        newlx = 1280;
        newly = 720;
    } else if newlx < 1 {
        // MUST KILL: newlx scales from itself, not from newly
        newlx = (newlx as f32 as f64 * (16.0 / 9.0)) as i32;
    } else if newly < 1 {
        newly = (newlx as f32 as f64 * (9.0 / 16.0)) as i32;
    }
    if !edited.title.is_empty() {
        if edits.title {
            put(b"Title", edited.title.clone());
        }
    } else if !keeps_gaps {
        put(b"Title", b"HikariSub Ass File".to_vec());
    }
    if edits.original_script {
        put(b"Original Script", edited.original_script.clone());
    }
    if edits.original_translation {
        put(b"Original Translation", edited.original_translation.clone());
    }
    if edits.original_editing {
        put(b"Original Editing", edited.original_editing.clone());
    }
    if edits.original_timing {
        put(b"Original Timing", edited.original_timing.clone());
    }
    if edits.synch_point {
        put(b"Synch Point", edited.synch_point.clone());
    }
    if edits.updated_by {
        put(b"Script Updated By", edited.updated_by.clone());
    }
    if edits.update_details {
        put(b"Update Details", edited.update_details.clone());
    }
    let needs_both = keeps_gaps && (edits.play_res_x || edits.play_res_y);
    if edits.play_res_x || needs_both {
        put(b"PlayResX", from_int(newx));
    }
    if edits.play_res_y || needs_both {
        put(b"PlayResY", from_int(newy));
    }
    let link_and_layout_exists =
        link_resolutions && !doc.script_info(b"LayoutResX").unwrap_or(&[]).is_empty();
    if edits.layout_res_x || link_and_layout_exists {
        put(
            b"LayoutResX",
            from_int(if link_resolutions { newx } else { newlx }),
        );
    }
    if edits.layout_res_y || link_and_layout_exists {
        put(
            b"LayoutResY",
            from_int(if link_resolutions { newy } else { newly }),
        );
    }
    let opened = script_properties(doc);
    if edited.matrix != opened.matrix
        && let Ok(idx) = usize::try_from(edited.matrix)
        && let Some(&name) = MATRIX_NAMES.get(idx)
    {
        put(b"YCbCr Matrix", name.to_vec());
    }
    if edited.wrap_style != opened.wrap_style {
        put(b"WrapStyle", from_int(edited.wrap_style));
    }
    let collisions: &[u8] = if edited.reverse_collisions {
        b"Reverse"
    } else {
        b"Normal"
    };
    let shown = |key: &[u8], default: &'static [u8]| {
        let missing: &[u8] = if keeps_gaps { default } else { &[] };
        doc.script_info(key).unwrap_or(missing).to_vec()
    };
    if shown(b"Collisions", b"Normal") != collisions {
        put(b"Collisions", collisions.to_vec());
    }
    let border: &[u8] = if edited.scaled_border_and_shadow {
        b"yes"
    } else {
        b"no"
    };
    if shown(b"ScaledBorderAndShadow", b"yes") != border {
        put(b"ScaledBorderAndShadow", border.to_vec());
    }
    if keeps_gaps && edits.title && edited.title.is_empty() {
        writes.push(ScriptInfoWrite {
            key: b"Title".to_vec(),
            value: None,
        });
    }
    if edits.reading_limits {
        writes.extend(reading_limits_info(edited.reading_limits));
    }
    writes.retain(|w| doc.script_info(&w.key) != w.value.as_deref());
    if writes.is_empty() {
        return Ok(());
    }
    let expected_revision = session.revision();
    session.run(Command {
        name: b"Changing the subtitle header".to_vec(),
        expected_revision,
        touches: BTreeSet::new(),
        keep_groups: false,
        apply: move |d: &mut SubtitleDocument| {
            for w in &writes {
                let ok = match &w.value {
                    Some(v) => d.set_script_info(&w.key, v.clone()),
                    None => d.remove_script_info(&w.key),
                };
                if !ok {
                    return false;
                }
            }
            true
        },
    })?;
    Ok(())
}

/// Lists enabled `scriptProperties.*` credit fields whose value differs from `[Script Info]` (ASS only).
pub fn script_info_on_save<S: SettingsStorage>(
    document: &SubtitleDocument,
    settings: &Settings<S>,
) -> Vec<ScriptInfoChange> {
    script_info_changes(document, |id| settings.boolean(id), |id| settings.text(id))
}

/// [`script_info_on_save`] over any settings source, read by setting id.
pub fn script_info_changes(
    document: &SubtitleDocument,
    boolean: impl Fn(&str) -> bool,
    text: impl Fn(&str) -> String,
) -> Vec<ScriptInfoChange> {
    const FIELDS: [(&[u8], &str, &str); 6] = [
        (
            b"Title",
            "scriptProperties.title",
            "scriptProperties.titleOn",
        ),
        (
            b"Original Script",
            "scriptProperties.script",
            "scriptProperties.scriptOn",
        ),
        (
            b"Original Translation",
            "scriptProperties.translation",
            "scriptProperties.translationOn",
        ),
        (
            b"Original Editing",
            "scriptProperties.editing",
            "scriptProperties.editingOn",
        ),
        (
            b"Original Timing",
            "scriptProperties.timing",
            "scriptProperties.timingOn",
        ),
        (
            b"Script Updated By",
            "scriptProperties.update",
            "scriptProperties.updateOn",
        ),
    ];
    let mut changes = Vec::new();
    if document.parts().format != SubtitleFormat::Ass {
        return changes;
    }
    for (key, value_id, on_id) in FIELDS {
        if !boolean(on_id) {
            continue;
        }
        let to = text(value_id).into_bytes();
        let from = document.script_info(key).map(Vec::from).unwrap_or_default();
        if from != to {
            changes.push(ScriptInfoChange {
                key: key.to_vec(),
                from,
                to,
            });
        }
    }
    changes
}

/// Applies `changes` to `[Script Info]` in one undo step, or none when `changes` is empty.
pub fn apply_script_info(
    session: &mut DocumentSession,
    changes: &[ScriptInfoChange],
) -> Result<(), CommandRefusal> {
    if changes.is_empty() {
        return Ok(());
    }
    let expected_revision = session.revision();
    let changes = changes.to_vec();
    session.run(Command {
        name: b"Changing the subtitle header".to_vec(),
        expected_revision,
        touches: BTreeSet::new(),
        keep_groups: false,
        apply: move |d: &mut SubtitleDocument| {
            for c in &changes {
                if !d.set_script_info(&c.key, c.to.clone()) {
                    return false;
                }
            }
            true
        },
    })?;
    Ok(())
}
