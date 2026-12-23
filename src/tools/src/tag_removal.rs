use hikari_document::{Command, CommandRefusal, DocumentSession, Selection, SubtitleDocument};
use hikari_override_tags::{
    TagName, TokenKind, parse_transform_bytes, tokenize_block_bytes_into, tokenize_bytes,
};
use hikari_subtitle::{DocumentTime, Line, LineId, LineVisibility, SharedLine};
use std::collections::BTreeSet;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum TagFamily {
    Colour = 0,
    Alpha = 1,
    Border = 2,
    Shadow = 3,
    Blur = 4,
    Font = 5,
    Scale = 6,
    Spacing = 7,
    Rotation = 8,
    Shear = 9,
    FontStyle = 10,
    Position = 11,
    Origin = 12,
    Alignment = 13,
    Clip = 14,
    Fade = 15,
    Transform = 16,
    Karaoke = 17,
    Reset = 18,
    WrapStyle = 19,
    Drawing = 20,
    Other = 21,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TagFamilies(u32);

impl TagFamilies {
    pub const fn empty() -> Self {
        Self(0)
    }

    pub const fn with(self, family: TagFamily) -> Self {
        Self(self.0 | (1u32 << (family as u8)))
    }

    pub fn set(&mut self, family: TagFamily) {
        self.0 |= 1u32 << (family as u8);
    }

    pub const fn contains(self, family: TagFamily) -> bool {
        (self.0 & (1u32 << (family as u8))) != 0
    }

    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum BlockScope {
    Start,
    Inline,
    #[default]
    All,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TagCleanupOptions {
    pub families: TagFamilies,
    pub scope: BlockScope,
    pub delete_empty_lines: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TagRemovalLines {
    Selected,
    File,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TagRemovalChange {
    pub id: LineId,
    pub row: i32,
    pub before: Vec<u8>,
    pub after: Vec<u8>,
    pub deleted: bool,
}

pub fn family_of(tag: TagName) -> TagFamily {
    match tag {
        TagName::C | TagName::C1 | TagName::C2 | TagName::C3 | TagName::C4 => TagFamily::Colour,
        TagName::Alpha | TagName::A1 | TagName::A2 | TagName::A3 | TagName::A4 => TagFamily::Alpha,
        TagName::Bord | TagName::Xbord | TagName::Ybord => TagFamily::Border,
        TagName::Shad | TagName::Xshad | TagName::Yshad => TagFamily::Shadow,
        TagName::Blur | TagName::Be => TagFamily::Blur,
        TagName::Fn | TagName::Fs | TagName::Fe => TagFamily::Font,
        TagName::Fscx | TagName::Fscy => TagFamily::Scale,
        TagName::Fsp => TagFamily::Spacing,
        TagName::Frz | TagName::Fr | TagName::Frx | TagName::Fry => TagFamily::Rotation,
        TagName::Fax | TagName::Fay => TagFamily::Shear,
        TagName::B | TagName::I | TagName::U | TagName::S => TagFamily::FontStyle,
        TagName::Pos | TagName::Move => TagFamily::Position,
        TagName::Org => TagFamily::Origin,
        TagName::An | TagName::A => TagFamily::Alignment,
        TagName::Clip | TagName::Iclip => TagFamily::Clip,
        TagName::Fad | TagName::Fade => TagFamily::Fade,
        TagName::T => TagFamily::Transform,
        TagName::K | TagName::CapitalK | TagName::Kf | TagName::Ko | TagName::Kt => {
            TagFamily::Karaoke
        }
        TagName::R => TagFamily::Reset,
        TagName::Q => TagFamily::WrapStyle,
        TagName::P | TagName::Pbo => TagFamily::Drawing,
        TagName::Unknown => TagFamily::Other,
    }
}

/// Removes tags belonging to `families` in blocks matching `scope` (including inside `\t`), dropping emptied `\t` and blocks.
pub fn remove_tag_families(text: &[u8], families: TagFamilies, scope: BlockScope) -> Vec<u8> {
    if families.is_empty() || memchr::memchr(b'{', text).is_none() {
        return text.to_vec();
    }
    let tokens = tokenize_bytes(text);
    let mut out = Vec::with_capacity(text.len());
    let mut inner_tokens = Vec::new();
    let mut i = 0;
    while i < tokens.len() {
        if tokens[i].kind != TokenKind::BlockOpen {
            out.extend_from_slice(tokens[i].span.as_bytes(text));
            i += 1;
            continue;
        }
        let open_idx = i;
        let is_start_block = tokens[open_idx].span.start == 0;
        let in_scope = match scope {
            BlockScope::All => true,
            BlockScope::Start => is_start_block,
            BlockScope::Inline => !is_start_block,
        };
        let mut close_idx = open_idx + 1;
        while close_idx < tokens.len() && tokens[close_idx].kind != TokenKind::BlockClose {
            close_idx += 1;
        }
        if !in_scope {
            for tok in &tokens[open_idx..=close_idx.min(tokens.len() - 1)] {
                out.extend_from_slice(tok.span.as_bytes(text));
            }
            i = close_idx + 1;
            continue;
        }
        let mut block_buf = Vec::new();
        let mut removed_any = false;
        for tok in &tokens[open_idx + 1..close_idx] {
            match tok.kind {
                TokenKind::Tag {
                    name, value_span, ..
                } => {
                    if families.contains(family_of(name)) {
                        removed_any = true;
                        continue;
                    }
                    if name == TagName::T
                        && let Some(parts) = parse_transform_bytes(value_span.as_bytes(text))
                    {
                        let raw_val = value_span.as_bytes(text);
                        let inner_bytes = parts.tags.as_bytes(raw_val);
                        tokenize_block_bytes_into(inner_bytes, &mut inner_tokens);
                        let mut kept_inner = Vec::new();
                        let mut inner_removed = false;
                        let mut any_inner_tag = false;
                        for it in &inner_tokens {
                            match it.kind {
                                TokenKind::Tag { name: iname, .. } => {
                                    if families.contains(family_of(iname)) {
                                        inner_removed = true;
                                    } else {
                                        any_inner_tag = true;
                                        kept_inner.extend_from_slice(it.span.as_bytes(inner_bytes));
                                    }
                                }
                                _ => kept_inner.extend_from_slice(it.span.as_bytes(inner_bytes)),
                            }
                        }
                        if inner_removed {
                            removed_any = true;
                            if any_inner_tag {
                                block_buf.extend_from_slice(b"\\t");
                                block_buf.extend_from_slice(parts.head.as_bytes(raw_val));
                                block_buf.extend_from_slice(&kept_inner);
                                block_buf.extend_from_slice(parts.tail.as_bytes(raw_val));
                            }
                            continue;
                        }
                    }
                    block_buf.extend_from_slice(tok.span.as_bytes(text));
                }
                _ => block_buf.extend_from_slice(tok.span.as_bytes(text)),
            }
        }
        if !removed_any || !block_buf.is_empty() {
            out.push(b'{');
            out.extend_from_slice(&block_buf);
            if close_idx < tokens.len() {
                out.push(b'}');
            }
        }
        i = close_idx + 1;
    }
    out
}

/// Computes preview changes using a custom cleaner callback.
pub fn tag_removal_changes_with(
    session: &DocumentSession,
    lines: TagRemovalLines,
    delete_empty_lines: bool,
    visible: Option<&dyn Fn(LineId) -> bool>,
    mut clean: impl FnMut(&[u8]) -> Vec<u8>,
) -> Vec<TagRemovalChange> {
    let mut changes = Vec::new();
    for (idx, line) in session.document().lines().enumerate() {
        let in_scope = match lines {
            TagRemovalLines::File => !line.comment,
            TagRemovalLines::Selected => {
                session.selection().selected.contains(&line.id)
                    && line.visibility != LineVisibility::Hidden
                    && visible.is_none_or(|v| v(line.id))
            }
        };
        if !in_scope {
            continue;
        }
        let after = clean(&line.text);
        let deleted = delete_empty_lines && after.is_empty();
        if after != line.text || deleted {
            changes.push(TagRemovalChange {
                id: line.id,
                row: (idx + 1) as i32,
                before: line.text.clone(),
                after,
                deleted,
            });
        }
    }
    changes
}

/// Applies tag removal with a custom cleaner callback as one `"Remove tags"` undo step.
pub fn remove_tags_with(
    session: &mut DocumentSession,
    lines: TagRemovalLines,
    delete_empty_lines: bool,
    visible: Option<&dyn Fn(LineId) -> bool>,
    clean: impl FnMut(&[u8]) -> Vec<u8>,
) -> Result<usize, CommandRefusal> {
    let changes = tag_removal_changes_with(session, lines, delete_empty_lines, visible, clean);
    if changes.is_empty() {
        return Err(CommandRefusal::Invalid);
    }
    let count = changes.len();
    let mut touched = BTreeSet::new();
    let mut deleted = BTreeSet::new();
    for c in &changes {
        touched.insert(c.id);
        if c.deleted {
            deleted.insert(c.id);
        }
    }
    let before = session.selection().clone();
    let active_row = before
        .active
        .and_then(|a| session.document().lines().position(|l| l.id == a))
        .unwrap_or(0);
    let revision = session.revision();
    let change_version = session.next_change_version();
    session.run_on_unlocked_keeping_marks(Command {
        name: b"Remove tags".to_vec(),
        expected_revision: revision,
        touches: touched,
        keep_groups: true,
        apply: move |d: &mut SubtitleDocument| {
            for c in changes {
                if c.deleted {
                    if !d.remove_line(c.id) {
                        return false;
                    }
                } else {
                    let Some(existing) = d.line(c.id) else {
                        return false;
                    };
                    let mut next = (**existing).clone();
                    next.text = c.after;
                    next.edited = true;
                    next.change_version = change_version;
                    if !d.replace_line(SharedLine::new(next)) {
                        return false;
                    }
                }
            }
            if d.lines().next().is_none() {
                let line = Line {
                    style: b"Default".to_vec(),
                    end: hikari_subtitle::TimeField {
                        value: DocumentTime::from_microseconds(5_000_000),
                        lexeme: Vec::new(),
                    },
                    ..Line::default()
                };
                return d.append_line(&SharedLine::new(line)).is_some();
            }
            true
        },
    })?;
    if !deleted.is_empty() {
        let now: Vec<LineId> = session.document().lines().map(|l| l.id).collect();
        let mut selection = Selection::default();
        for id in &before.selected {
            if !deleted.contains(id) {
                selection.selected.insert(*id);
            }
        }
        if let Some(a) = before.active
            && !deleted.contains(&a)
        {
            selection.active = Some(a);
        } else if !now.is_empty() {
            selection.active = Some(now[active_row.min(now.len() - 1)]);
        }
        if let Some(a) = selection.active {
            selection.selected.insert(a);
        }
        session.set_selection(selection);
    }
    Ok(count)
}

/// Computes preview changes for removing `options.families` across `lines`.
pub fn tag_removal_changes(
    session: &DocumentSession,
    options: TagCleanupOptions,
    lines: TagRemovalLines,
    visible: Option<&dyn Fn(LineId) -> bool>,
) -> Vec<TagRemovalChange> {
    tag_removal_changes_with(
        session,
        lines,
        options.delete_empty_lines,
        visible,
        |text| remove_tag_families(text, options.families, options.scope),
    )
}

/// Removes `options.families` across `lines` as one `"Remove tags"` undo step.
pub fn remove_tags(
    session: &mut DocumentSession,
    options: TagCleanupOptions,
    lines: TagRemovalLines,
    visible: Option<&dyn Fn(LineId) -> bool>,
) -> Result<usize, CommandRefusal> {
    remove_tags_with(
        session,
        lines,
        options.delete_empty_lines,
        visible,
        |text| remove_tag_families(text, options.families, options.scope),
    )
}
