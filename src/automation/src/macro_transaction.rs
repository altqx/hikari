use hikari_ass::{KARA_FROM_KEY, KARA_SOURCE_KEY, ass_line_text, extradata_value};
use hikari_document::{Command, CommandRefusal, DocumentSession, Selection, SubtitleDocument};
use hikari_lua_protocol::{
    MacroDialogueLine, MacroInfoLine, MacroResult, MacroSnapshot, MacroStyleLine,
};
use hikari_subtitle::{
    Arranged, Extradata, IntField, Line, LineFields, LineId, PropertySlot, Record, SectionKind,
    SharedLine, StyleSlot, TimeField,
};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

const BASE32: &[u8] = b"abcdefghijklmnopqrstuvwxyz234567";

fn lossy(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

fn time_of(ms: i64) -> TimeField {
    TimeField::canonical(ms.max(0))
}

fn int_of(value: i64) -> IntField {
    IntField::canonical(value)
}

pub fn extradata_by_key(extra: &[Extradata]) -> Vec<Extradata> {
    let mut by_key: BTreeMap<&[u8], &[u8]> = BTreeMap::new();
    for entry in extra {
        by_key.insert(entry.key.as_slice(), entry.value.as_slice());
    }
    by_key
        .into_iter()
        .map(|(k, v)| Extradata {
            key: k.to_vec(),
            value: v.to_vec(),
        })
        .collect()
}

fn without_extradata(mut extra: Vec<Extradata>, key: &[u8]) -> Vec<Extradata> {
    extra.retain(|e| e.key != key);
    extra
}

fn with_extradata(mut extra: Vec<Extradata>, key: &[u8], value: Vec<u8>) -> Vec<Extradata> {
    if extra.iter().filter(|e| e.key == key).count() == 1
        && extradata_value(&extra, key) == Some(value.as_slice())
    {
        return extra;
    }
    extra = without_extradata(extra, key);
    extra.push(Extradata {
        key: key.to_vec(),
        value,
    });
    extra
}

fn kara_token(extra: &[Extradata], key: &[u8]) -> Option<Vec<u8>> {
    let value = extradata_value(extra, key)?;
    if value.len() != 10 || !value.starts_with(b"1;") {
        return None;
    }
    let token = &value[2..];
    if token.iter().all(|b| BASE32.contains(b)) {
        Some(token.to_vec())
    } else {
        None
    }
}

pub fn random_kara_token() -> Vec<u8> {
    let mut raw = [0u8; 8];
    getrandom::fill(&mut raw).expect("OS CSPRNG unavailable");
    raw.into_iter()
        .map(|b| BASE32[(b as usize) % BASE32.len()])
        .collect()
}

pub fn mark_generated_lines(document: &mut SubtitleDocument) {
    mark_generated_lines_with(document, random_kara_token);
}

pub fn mark_generated_lines_with(
    document: &mut SubtitleDocument,
    mut new_token: impl FnMut() -> Vec<u8>,
) {
    let mut by_id: HashMap<LineId, Vec<Extradata>> = HashMap::new();
    let mut held: HashSet<Vec<u8>> = HashSet::new();
    let mut first_holder: HashMap<Vec<u8>, LineId> = HashMap::new();
    let mut generated_refs: Vec<LineId> = Vec::new();

    for line in document.lines() {
        by_id.insert(line.id, line.extra().to_vec());
        if let Some(token) = kara_token(line.extra(), KARA_FROM_KEY) {
            held.insert(token);
        }
        if let Some(token) = kara_token(line.extra(), KARA_SOURCE_KEY) {
            held.insert(token.clone());
            first_holder.entry(token).or_insert(line.id);
        }
        if line.generated_from().0 != 0 {
            generated_refs.push(line.generated_from());
        }
    }

    if generated_refs.is_empty() {
        return;
    }

    let mut tokens: HashMap<LineId, Vec<u8>> = HashMap::new();
    for source_id in generated_refs {
        if tokens.contains_key(&source_id) {
            continue;
        }
        let Some(source_extra) = by_id.get(&source_id) else {
            continue;
        };
        let existing = kara_token(source_extra, KARA_SOURCE_KEY);
        let token = match existing {
            Some(tok) if first_holder.get(&tok) == Some(&source_id) => tok,
            _ => {
                let mut candidate = new_token();
                while held.contains(&candidate) {
                    candidate = new_token();
                }
                held.insert(candidate.clone());
                candidate
            }
        };
        tokens.insert(source_id, token);
    }

    if tokens.is_empty() {
        return;
    }

    document.update_lines(|line| {
        let mut extra = line.extra().to_vec();
        if let Some(own) = tokens.get(&line.id) {
            let mut tagged = Vec::with_capacity(2 + own.len());
            tagged.extend_from_slice(b"1;");
            tagged.extend_from_slice(own);
            extra = with_extradata(extra, KARA_SOURCE_KEY, tagged);
        }
        if line.generated_from().0 != 0
            && let Some(from) = tokens.get(&line.generated_from())
        {
            let mut tagged = Vec::with_capacity(2 + from.len());
            tagged.extend_from_slice(b"1;");
            tagged.extend_from_slice(from);
            extra = with_extradata(
                without_extradata(extra, KARA_SOURCE_KEY),
                KARA_FROM_KEY,
                tagged,
            );
        }
        if extra.as_slice() == line.extra() {
            return None;
        }
        let mut updated = (**line).clone();
        updated.set_extra(extra);
        updated.edited = true;
        Some(SharedLine::new(updated))
    });
}

pub fn macro_line_of(line: &Line) -> MacroDialogueLine {
    let mut raw_bytes = Vec::new();
    let view = line.view();
    ass_line_text(line, &view, b"", &mut raw_bytes);
    let (text, translation) = if !line.translation().is_empty() {
        (lossy(line.translation()), lossy(&line.text))
    } else {
        (lossy(&line.text), String::new())
    };
    let extra = extradata_by_key(line.extra())
        .into_iter()
        .map(|e| (lossy(&e.key), lossy(&e.value)))
        .collect();
    MacroDialogueLine {
        id: line.id.0,
        generated_from: line.generated_from().0,
        comment: line.comment,
        layer: line.layer.value as i32,
        start_ms: line.start.value.microseconds() / 1000,
        end_ms: line.end.value.microseconds() / 1000,
        style: lossy(&line.style),
        actor: lossy(&line.actor),
        margin_l: line.margin_left.value as i32,
        margin_r: line.margin_right.value as i32,
        margin_v: line.margin_vertical.value as i32,
        effect: lossy(&line.effect),
        text,
        translation,
        raw: lossy(&raw_bytes),
        extra,
        made_at: None,
    }
}

fn assign_line(line: &mut Line, d: &MacroDialogueLine) {
    line.comment = d.comment;
    line.layer = int_of(i64::from(d.layer));
    line.start = time_of(d.start_ms);
    line.end = time_of(d.end_ms);
    line.style = d.style.as_bytes().into();
    line.actor = d.actor.as_bytes().to_vec();
    line.margin_left = int_of(i64::from(d.margin_l));
    line.margin_right = int_of(i64::from(d.margin_r));
    line.margin_vertical = int_of(i64::from(d.margin_v));
    line.effect = d.effect.as_bytes().to_vec();
    line.set_generated_from(LineId(d.generated_from));
    if d.translation.is_empty() {
        line.text = d.text.as_bytes().to_vec();
        line.clear_translation();
    } else {
        line.set_translation(d.text.as_bytes().to_vec());
        line.text = d.translation.as_bytes().to_vec();
    }
    let extra: Vec<Extradata> = d
        .extra
        .iter()
        .map(|(k, v)| Extradata {
            key: k.as_bytes().to_vec(),
            value: v.as_bytes().to_vec(),
        })
        .collect();
    if extradata_by_key(line.extra()) != extra {
        line.set_extra(extra);
    }
    line.unparsed = false;
    line.edited = true;
}

pub fn line_of_macro(d: &MacroDialogueLine) -> Line {
    let mut line = Line::default();
    assign_line(&mut line, d);
    line
}

pub fn snapshot_for_macro(session: &mut DocumentSession) -> Result<MacroSnapshot, CommandRefusal> {
    if session.draft_line().is_some() && !session.commit_draft() {
        return Err(CommandRefusal::InvalidDraft);
    }
    let mut snapshot = macro_snapshot_of(session.document(), session.selection());
    snapshot.revision = session.revision();
    Ok(snapshot)
}

pub fn macro_snapshot_of(doc: &SubtitleDocument, selection: &Selection) -> MacroSnapshot {
    let mut snapshot = MacroSnapshot::default();
    for section in &doc.parts().sections {
        match section.kind {
            SectionKind::ScriptInfo => {
                for record in section.records.iter() {
                    if let Record::Property(prop) = record {
                        snapshot.info.push(MacroInfoLine {
                            key: lossy(&prop.key),
                            value: lossy(&prop.value),
                        });
                    }
                }
            }
            SectionKind::Styles => {
                for record in section.records.iter() {
                    if let Record::Style(style) = record {
                        let mut fields: Vec<String> =
                            style.fields.iter().map(|f| lossy(f)).collect();
                        if let Some(first) = fields.first_mut() {
                            *first = lossy(&style.name);
                        }
                        snapshot.styles.push(MacroStyleLine { fields });
                    }
                }
            }
            _ => {}
        }
    }
    for line in doc.lines() {
        snapshot.dialogues.push(macro_line_of(line));
    }
    let offset = (snapshot.info.len() + snapshot.styles.len()) as i32 + 1;
    for (i, dialogue) in snapshot.dialogues.iter().enumerate() {
        let id = LineId(dialogue.id);
        let script_index = offset + i as i32;
        if selection.selected.contains(&id) {
            snapshot.selected.push(script_index);
        }
        if selection.active == Some(id) {
            snapshot.active = script_index;
        }
    }
    snapshot
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MacroApplyError {
    Refused,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MacroApplyFailure {
    pub error: MacroApplyError,
    pub refusal: Option<CommandRefusal>,
}

fn match_in_order<T: PartialEq>(before: &[T], after: &[T]) -> Vec<Option<usize>> {
    let mut from = Vec::with_capacity(after.len());
    let mut next = 0;
    for entry in after {
        let mut found = None;
        for (k, prev) in before.iter().enumerate().skip(next) {
            if prev == entry {
                found = Some(k);
                break;
            }
        }
        if let Some(k) = found {
            next = k + 1;
        }
        from.push(found);
    }
    from
}

fn apply_info_and_styles(
    doc: &mut SubtitleDocument,
    snapshot: &MacroSnapshot,
    info: &[MacroInfoLine],
    styles: &[MacroStyleLine],
) -> bool {
    if info != snapshot.info {
        let from = match_in_order(&snapshot.info, info);
        let mut slots = Vec::with_capacity(info.len());
        for (i, entry) in info.iter().enumerate() {
            slots.push(PropertySlot {
                from: from[i],
                property: from[i].is_none().then(|| {
                    (
                        entry.key.as_bytes().to_vec(),
                        entry.value.as_bytes().to_vec(),
                    )
                }),
            });
        }
        if !doc.rearrange_script_info(&slots) {
            return false;
        }
    }
    if styles != snapshot.styles {
        let from = match_in_order(&snapshot.styles, styles);
        let mut slots = Vec::with_capacity(styles.len());
        for (i, style) in styles.iter().enumerate() {
            let fields = if from[i].is_none() {
                if style.fields.is_empty() {
                    return false;
                }
                Some(style.fields.iter().map(|f| f.as_bytes().to_vec()).collect())
            } else {
                None
            };
            slots.push(StyleSlot {
                from: from[i],
                fields,
            });
        }
        if !doc.rearrange_styles(&slots) {
            return false;
        }
    }
    true
}

fn same_fields(a: &MacroDialogueLine, b: &MacroDialogueLine) -> bool {
    a.comment == b.comment
        && a.layer == b.layer
        && a.start_ms == b.start_ms
        && a.end_ms == b.end_ms
        && a.style == b.style
        && a.actor == b.actor
        && a.margin_l == b.margin_l
        && a.margin_r == b.margin_r
        && a.margin_v == b.margin_v
        && a.effect == b.effect
        && a.text == b.text
        && a.translation == b.translation
        && a.extra == b.extra
}

fn on_one_line(text: &str, instead: &str) -> String {
    text.replace("\r\n", "\n").replace(['\r', '\n'], instead)
}

fn event_text(text: &str) -> String {
    on_one_line(text, "\\N")
}

fn column_text(text: &str) -> String {
    on_one_line(text, " ").replace(',', ";")
}

fn storable_info(info: &[MacroInfoLine]) -> Vec<MacroInfoLine> {
    info.iter()
        .map(|entry| MacroInfoLine {
            key: on_one_line(&entry.key, " "),
            value: on_one_line(&entry.value, " "),
        })
        .collect()
}

fn storable_styles(styles: &[MacroStyleLine], held: &[MacroStyleLine]) -> Vec<MacroStyleLine> {
    styles
        .iter()
        .map(|style| {
            if held.contains(style) {
                return style.clone();
            }
            MacroStyleLine {
                fields: style.fields.iter().map(|f| column_text(f)).collect(),
            }
        })
        .collect()
}

fn storable_dialogues(
    dialogues: &[MacroDialogueLine],
    held: &[MacroDialogueLine],
) -> Vec<MacroDialogueLine> {
    let held: HashMap<u64, &MacroDialogueLine> = held.iter().map(|d| (d.id, d)).collect();
    let mut lines = dialogues.to_vec();
    for line in &mut lines {
        let was = held.get(&line.id);
        let store = |field: &mut String, before: Option<&String>, storable: fn(&str) -> String| {
            if before != Some(&*field) {
                *field = storable(field);
            }
        };
        store(&mut line.style, was.map(|d| &d.style), column_text);
        store(&mut line.actor, was.map(|d| &d.actor), column_text);
        store(&mut line.effect, was.map(|d| &d.effect), column_text);
        store(&mut line.text, was.map(|d| &d.text), event_text);
        store(
            &mut line.translation,
            was.map(|d| &d.translation),
            event_text,
        );
    }
    lines
}

fn with_ids_of_lines_added_earlier(
    mut lines: Vec<MacroDialogueLine>,
    added_earlier: &[MacroDialogueLine],
) -> Vec<MacroDialogueLine> {
    let mut next = 0;
    for line in &mut lines {
        if line.id != 0 {
            continue;
        }
        for (k, earlier) in added_earlier.iter().enumerate().skip(next) {
            if same_fields(line, earlier) {
                line.id = earlier.id;
                next = k + 1;
                break;
            }
        }
    }
    lines
}

fn apply_lists_as_a_step(
    session: &mut DocumentSession,
    snapshot: &MacroSnapshot,
    info: &[MacroInfoLine],
    styles: &[MacroStyleLine],
    dialogues: &[MacroDialogueLine],
    command_name: String,
) -> Result<bool, MacroApplyFailure> {
    let before: HashMap<u64, &MacroDialogueLine> =
        snapshot.dialogues.iter().map(|d| (d.id, d)).collect();
    let header_changed = info != snapshot.info || styles != snapshot.styles;
    let mut changed = header_changed || dialogues.len() != snapshot.dialogues.len();
    let mut kept: HashSet<u64> = HashSet::with_capacity(dialogues.len());
    for (i, d) in dialogues.iter().enumerate() {
        if d.id == 0 || !before.contains_key(&d.id) || kept.contains(&d.id) {
            changed = true;
            continue;
        }
        kept.insert(d.id);
        let prev = before[&d.id];
        if !same_fields(d, prev)
            || i >= snapshot.dialogues.len()
            || snapshot.dialogues[i].id != d.id
        {
            changed = true;
        }
    }

    if !changed {
        if session.revision() != snapshot.revision {
            return Err(MacroApplyFailure {
                error: MacroApplyError::Refused,
                refusal: Some(CommandRefusal::StaleRevision),
            });
        }
        return Ok(false);
    }

    let touches: BTreeSet<LineId> = snapshot.dialogues.iter().map(|d| LineId(d.id)).collect();
    let expected_revision = snapshot.revision;
    let run_result = session.run(Command::new(
        command_name.into_bytes(),
        expected_revision,
        touches,
        false,
        |doc| {
            if header_changed && !apply_info_and_styles(doc, snapshot, info, styles) {
                return false;
            }
            doc.remove_lines_if(|line| {
                before.contains_key(&line.id.0) && !kept.contains(&line.id.0)
            });
            let mut edits: HashMap<u64, &MacroDialogueLine> = HashMap::new();
            let mut order: Vec<Arranged<SharedLine>> = Vec::with_capacity(dialogues.len());
            let mut placed: HashSet<u64> = HashSet::with_capacity(kept.len());
            for d in dialogues {
                if kept.contains(&d.id) && placed.insert(d.id) {
                    if !same_fields(d, before[&d.id]) {
                        edits.insert(d.id, d);
                    }
                    order.push(Arranged::Keep(LineId(d.id)));
                } else {
                    order.push(Arranged::New(SharedLine::new(line_of_macro(d))));
                }
            }
            if !edits.is_empty() {
                doc.update_lines(|line| {
                    let edit = edits.get(&line.id.0)?;
                    let mut updated = (**line).clone();
                    assign_line(&mut updated, edit);
                    Some(SharedLine::new(updated))
                });
            }
            if !doc.arrange_lines(order) {
                return false;
            }
            mark_generated_lines(doc);
            true
        },
    ));

    match run_result {
        Ok(()) => Ok(true),
        Err(refusal) => Err(MacroApplyFailure {
            error: MacroApplyError::Refused,
            refusal: Some(refusal),
        }),
    }
}

pub fn apply_macro_result(
    session: &mut DocumentSession,
    snapshot: &MacroSnapshot,
    result: &MacroResult,
    name: &str,
    caller: &str,
) -> Result<(), MacroApplyFailure> {
    if !result.valid {
        return Err(MacroApplyFailure {
            error: MacroApplyError::Refused,
            refusal: Some(CommandRefusal::Invalid),
        });
    }

    let mut from = snapshot.clone();
    let mut added_earlier: Vec<MacroDialogueLine> = Vec::new();
    let mut steps = 0usize;

    let mut apply_step = |info: &[MacroInfoLine],
                          styles: &[MacroStyleLine],
                          dialogues: &[MacroDialogueLine],
                          description: &str|
     -> Result<(), MacroApplyFailure> {
        let info = storable_info(info);
        let styles = storable_styles(styles, &from.styles);
        let lines = storable_dialogues(dialogues, &from.dialogues);
        let lines = with_ids_of_lines_added_earlier(lines, &added_earlier);
        let step_name = format!("Automation: {caller}{description}");
        let added_step =
            match apply_lists_as_a_step(session, &from, &info, &styles, &lines, step_name) {
                Ok(added) => added,
                Err(err) => {
                    for _ in 0..steps {
                        session.undo();
                    }
                    return Err(err);
                }
            };
        if !added_step {
            return Ok(());
        }
        steps += 1;
        from = macro_snapshot_of(session.document(), session.selection());
        from.revision = session.revision();
        added_earlier.clear();
        for (i, d) in dialogues.iter().enumerate() {
            if d.id == 0
                && let Some(fresh) = from.dialogues.get(i)
            {
                added_earlier.push(fresh.clone());
            }
        }
        Ok(())
    };

    for step in &result.undo_steps {
        apply_step(&step.info, &step.styles, &step.dialogues, &step.description)?;
    }
    let last_description = if result.undo_description.is_empty() {
        name
    } else {
        result.undo_description.as_str()
    };
    apply_step(
        &result.info,
        &result.styles,
        &result.dialogues,
        last_description,
    )?;

    if result.selected.is_some() || result.active.is_some() {
        let offset = (result.info.len() + result.styles.len()) as i32 + 1;
        let line_ids: Vec<LineId> = session.document().lines().map(|l| l.id).collect();
        let line_at = |script_index: i32| -> Option<LineId> {
            let idx = script_index - offset;
            if idx < 0 {
                return None;
            }
            line_ids.get(idx as usize).copied()
        };
        let mut selection = session.selection().clone();
        let mut active: Option<LineId> = None;
        if let Some(active_idx) = result.active
            && let Some(id) = line_at(active_idx)
        {
            active = Some(id);
            selection.selected.clear();
        }
        if let Some(selected_rows) = &result.selected {
            selection.selected.clear();
            for &row in selected_rows {
                let Some(id) = line_at(row) else {
                    break;
                };
                if active.is_none() {
                    active = Some(id);
                }
                selection.selected.insert(id);
            }
        }
        if active.is_some() {
            selection.active = active;
        }
        session.set_selection(selection);
    }

    Ok(())
}
